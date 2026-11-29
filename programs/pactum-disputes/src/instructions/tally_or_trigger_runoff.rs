use anchor_lang::prelude::*;
use anchor_spl::token::TokenAccount;
use pactum_config::{GlobalConfig, GLOBAL_CONFIG_SEED};
use pactum_core::{
    constants::{CLIENT_SEED, PROVIDER_SEED},
    program::PactumCore,
    state::{Client, Provider},
};
use pactum_escrow::{
    program::PactumEscrow,
    state::{Agreement, DateRangeAgreement},
    SettleDisputedParams,
};

use crate::{
    constants::{
        CPI_AUTHORITY_SEED, DISPUTE_CONFIG_SEED, DISPUTE_SEED, JURY_BOARD_SEED, JURY_PANEL_SIZE,
        ROUND_INITIAL, ROUND_RUNOFF, VOTE_RECORD_SEED,
    },
    error::PactumDisputesError,
    events::{JuryNoQuorum, JuryRunoffTriggered, JuryTallied},
    state::{
        Dispute, DisputeConfig, DisputeMode, DisputeOutcome, DisputeStatus, JuryBoard, VoteChoice,
        VoteRecord,
    },
    utils::{
        compute_verdict_payouts, extract_agreement_snapshot, invoke_record_dispute_result,
        invoke_settle_disputed_agreement, outcome_to_winner,
    },
};

#[derive(Accounts)]
pub struct TallyOrTriggerRunoff<'info> {
    #[account(
        mut,
        seeds = [DISPUTE_SEED.as_bytes(), dispute.agreement.as_ref()],
        bump = dispute.bump,
        constraint = dispute.status == DisputeStatus::Voting @ PactumDisputesError::InvalidDisputeStatus,
        constraint = dispute.mode == DisputeMode::DecentralizedJury @ PactumDisputesError::InvalidDisputeMode,
    )]
    pub dispute: Box<Account<'info, Dispute>>,

    #[account(
        mut,
        seeds = [JURY_BOARD_SEED.as_bytes(), dispute.key().as_ref()],
        bump = jury_board.bump,
        constraint = jury_board.dispute == dispute.key() @ PactumDisputesError::InvalidJuryAccounts,
    )]
    pub jury_board: Box<Account<'info, JuryBoard>>,

    #[account(
        seeds = [DISPUTE_CONFIG_SEED.as_bytes()],
        bump = dispute_config.bump,
        constraint = dispute_config.is_initialized @ PactumDisputesError::ConfigNotInitialized,
    )]
    pub dispute_config: Box<Account<'info, DisputeConfig>>,

    #[account(
        mut,
        seeds = [CLIENT_SEED.as_bytes(), dispute.marketplace.as_ref(), client.authority.as_ref()],
        bump = client.bump,
        seeds::program = pactum_core::ID,
        constraint = client.key() == dispute.client @ PactumDisputesError::InvalidPartyAccount,
    )]
    pub client: Box<Account<'info, Client>>,

    #[account(
        mut,
        seeds = [PROVIDER_SEED.as_bytes(), dispute.marketplace.as_ref(), provider.authority.as_ref()],
        bump = provider.bump,
        seeds::program = pactum_core::ID,
        constraint = provider.key() == dispute.provider @ PactumDisputesError::InvalidPartyAccount,
    )]
    pub provider: Box<Account<'info, Provider>>,

    #[account(mut)]
    pub agreement: Option<Box<Account<'info, Agreement>>>,

    #[account(mut)]
    pub reservation: Option<Box<Account<'info, DateRangeAgreement>>>,

    /// CHECK: Verified by `pactum-escrow` `cpi_settle_disputed_agreement`.
    #[account(mut)]
    pub escrow_vault: UncheckedAccount<'info>,

    /// CHECK: Verified by `pactum-escrow` `cpi_settle_disputed_agreement`.
    #[account(mut)]
    pub client_token_account: UncheckedAccount<'info>,

    /// CHECK: Verified by `pactum-escrow` `cpi_settle_disputed_agreement`.
    #[account(mut)]
    pub provider_token_account: UncheckedAccount<'info>,

    /// CHECK: Verified by `pactum-escrow`.
    #[account(mut)]
    pub platform_vault: UncheckedAccount<'info>,

    #[account(
        mut,
        token::mint = global_config.usdc_mint,
        token::authority = cpi_authority,
    )]
    pub fee_destination: Account<'info, TokenAccount>,

    /// CHECK: Verified by `pactum-escrow`.
    pub usdc_mint: UncheckedAccount<'info>,

    /// CHECK: Verified in `pactum-escrow` against `agreement.rent_payer`.
    #[account(mut)]
    pub rent_payer: UncheckedAccount<'info>,

    /// CHECK: Verified by `pactum-escrow`.
    pub escrow_config: UncheckedAccount<'info>,

    #[account(
        seeds = [GLOBAL_CONFIG_SEED.as_bytes()],
        bump = global_config.bump,
        seeds::program = pactum_config::ID,
    )]
    pub global_config: Box<Account<'info, GlobalConfig>>,

    /// CHECK: Disputes CPI authority PDA.
    #[account(seeds = [CPI_AUTHORITY_SEED.as_bytes()], bump)]
    pub cpi_authority: UncheckedAccount<'info>,

    /// CHECK: Escrow CPI authority PDA forwarded to `pactum-escrow`.
    pub escrow_cpi_authority: UncheckedAccount<'info>,

    pub escrow_program: Program<'info, PactumEscrow>,
    pub core_program: Program<'info, PactumCore>,
    /// CHECK: SPL Token program forwarded to `pactum-escrow`.
    pub token_program: UncheckedAccount<'info>,
}

pub fn handler_tally_or_trigger_runoff<'info>(
    ctx: Context<'info, TallyOrTriggerRunoff<'info>>,
) -> Result<()> {
    let now = Clock::get()?.unix_timestamp;
    let window = ctx
        .accounts
        .dispute_config
        .vote_window_secs
        .checked_add(ctx.accounts.dispute_config.reveal_window_secs)
        .ok_or(PactumDisputesError::MathOverflow)?;
    let deadline = ctx
        .accounts
        .dispute
        .phase_started_at
        .checked_add(window)
        .ok_or(PactumDisputesError::MathOverflow)?;
    require!(now >= deadline, PactumDisputesError::RevealWindowNotElapsed);

    let panel_size = ctx.accounts.jury_board.panel_size as usize;
    require!(
        panel_size > 0 && panel_size <= JURY_PANEL_SIZE,
        PactumDisputesError::InvalidJuryAccounts
    );
    require!(
        ctx.remaining_accounts.len() == panel_size,
        PactumDisputesError::InvalidJuryAccounts
    );

    let mut counts = [0u8; 3];
    let mut revealed_total: u8 = 0;
    let dispute_key = ctx.accounts.dispute.key();
    let round = ctx.accounts.jury_board.round;
    let runoff_choices = ctx.accounts.jury_board.runoff_choices;

    for (i, vote_info) in ctx.remaining_accounts.iter().enumerate().take(panel_size) {
        let expected_leaf = ctx.accounts.jury_board.selected_leaves[i];
        let (expected_vote_pda, _) = Pubkey::find_program_address(
            &[
                VOTE_RECORD_SEED.as_bytes(),
                dispute_key.as_ref(),
                &[round],
                &expected_leaf.to_le_bytes(),
            ],
            &crate::ID,
        );
        require_keys_eq!(
            vote_info.key(),
            expected_vote_pda,
            PactumDisputesError::VoteRecordMismatch
        );

        if *vote_info.owner == crate::ID && vote_info.data_len() >= 8 {
            let vote_data = vote_info.try_borrow_data()?;
            let mut vote_slice: &[u8] = &vote_data;
            let vr = VoteRecord::try_deserialize(&mut vote_slice)?;
            require_keys_eq!(
                vr.dispute,
                dispute_key,
                PactumDisputesError::VoteRecordMismatch
            );
            if vr.has_revealed {
                if let Some(choice) = vr.revealed_choice {
                    let allowed = match runoff_choices {
                        Some(pair) => choice == pair[0] || choice == pair[1],
                        None => true,
                    };
                    if allowed {
                        revealed_total = revealed_total.saturating_add(1);
                        let idx = choice_index(choice);
                        counts[idx] = counts[idx].saturating_add(1);
                    }
                }
            }
        }
    }

    if revealed_total == 0 {
        ctx.accounts.jury_board.fee_vault = ctx.accounts.fee_destination.key();
        ctx.accounts.dispute.status = DisputeStatus::VrfPending;
        ctx.accounts.dispute.phase_started_at = now;
        emit!(JuryNoQuorum {
            dispute: dispute_key,
            round,
        });
        return Ok(());
    }

    let majority = revealed_total / 2;
    let winning_choice = if counts[0] > majority {
        VoteChoice::ClientWins
    } else if counts[1] > majority {
        VoteChoice::ProviderWins
    } else if counts[2] > majority {
        VoteChoice::NoFault
    } else if round == ROUND_INITIAL {
        let pair = top_two_choices(counts);
        ctx.accounts.jury_board.round = ROUND_RUNOFF;
        ctx.accounts.jury_board.runoff_choices = Some(pair);
        ctx.accounts.dispute.phase_started_at = now;
        emit!(JuryRunoffTriggered {
            dispute: dispute_key,
            round: ROUND_RUNOFF,
            choices: pair,
        });
        return Ok(());
    } else {
        VoteChoice::NoFault
    };

    let outcome = match winning_choice {
        VoteChoice::ClientWins => DisputeOutcome::ClientWins,
        VoteChoice::ProviderWins => DisputeOutcome::ProviderWins,
        VoteChoice::NoFault => DisputeOutcome::NoFault,
    };

    let snapshot = extract_agreement_snapshot(
        &ctx.accounts.agreement,
        &ctx.accounts.reservation,
        ctx.accounts.dispute.marketplace,
    )?;
    require_keys_eq!(
        snapshot.key,
        ctx.accounts.dispute.agreement,
        PactumDisputesError::InvalidAgreementTarget
    );

    let (client_payout, provider_payout, fee_payout, mark_completed) = compute_verdict_payouts(
        &snapshot,
        &ctx.accounts.dispute,
        &ctx.accounts.dispute_config,
        outcome,
        snapshot.jury_fee,
    )?;

    invoke_settle_disputed_agreement(
        &ctx.accounts.escrow_program,
        &ctx.accounts.escrow_config.to_account_info(),
        &ctx.accounts.global_config.to_account_info(),
        &ctx.accounts.cpi_authority.to_account_info(),
        ctx.bumps.cpi_authority,
        &ctx.accounts.client.to_account_info(),
        &ctx.accounts.provider.to_account_info(),
        ctx.accounts.agreement.as_ref().map(|a| a.to_account_info()),
        ctx.accounts
            .reservation
            .as_ref()
            .map(|r| r.to_account_info()),
        &ctx.accounts.escrow_vault.to_account_info(),
        &ctx.accounts.client_token_account.to_account_info(),
        &ctx.accounts.provider_token_account.to_account_info(),
        &ctx.accounts.platform_vault.to_account_info(),
        Some(ctx.accounts.fee_destination.to_account_info()),
        &ctx.accounts.usdc_mint.to_account_info(),
        &ctx.accounts.rent_payer.to_account_info(),
        &ctx.accounts.escrow_cpi_authority.to_account_info(),
        &ctx.accounts.core_program.to_account_info(),
        &ctx.accounts.token_program.to_account_info(),
        SettleDisputedParams {
            restore_previous_status: false,
            client_payout,
            provider_payout,
            fee_payout,
            mark_completed,
        },
    )?;

    invoke_record_dispute_result(
        &ctx.accounts.core_program,
        &ctx.accounts.client.to_account_info(),
        &ctx.accounts.provider.to_account_info(),
        &ctx.accounts.global_config.to_account_info(),
        &ctx.accounts.cpi_authority.to_account_info(),
        ctx.bumps.cpi_authority,
        outcome_to_winner(outcome),
    )?;

    ctx.accounts.jury_board.fee_pool = fee_payout;
    ctx.accounts.jury_board.fee_vault = ctx.accounts.fee_destination.key();
    ctx.accounts.jury_board.consensus_count = counts[choice_index(winning_choice)];
    ctx.accounts.jury_board.fee_claimed_mask = 0;
    ctx.accounts.dispute.status = DisputeStatus::Resolved;
    ctx.accounts.dispute.outcome = Some(outcome);

    emit!(JuryTallied {
        dispute: dispute_key,
        round,
        outcome,
        fee_payout,
    });
    Ok(())
}

fn choice_index(choice: VoteChoice) -> usize {
    match choice {
        VoteChoice::ClientWins => 0,
        VoteChoice::ProviderWins => 1,
        VoteChoice::NoFault => 2,
    }
}

fn top_two_choices(counts: [u8; 3]) -> [VoteChoice; 2] {
    let mut items = [
        (counts[0], VoteChoice::ClientWins),
        (counts[1], VoteChoice::ProviderWins),
        (counts[2], VoteChoice::NoFault),
    ];
    items.sort_by(|a, b| b.0.cmp(&a.0));
    [items[0].1, items[1].1]
}
