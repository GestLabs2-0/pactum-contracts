use anchor_lang::prelude::*;
use anchor_spl::token::TokenAccount;
use pactum_config::{GlobalConfig, GLOBAL_CONFIG_SEED};
use pactum_core::{
    constants::MARKETPLACE_SEED,
    cpi::accounts::{CpiRecordJudgeVote, CpiUpdateActiveDisputes, CpiUpdateJudgeStake},
    cpi::{cpi_record_judge_vote, cpi_update_active_disputes, cpi_update_freeze_stake},
    program::PactumCore,
    state::{Judge, Marketplace, ParticipantRole},
};
use pactum_treasury::{
    cpi::accounts::CpiSlashStake, cpi::cpi_slash_stake, program::PactumTreasury,
};

use crate::{
    constants::{
        BPS_DENOMINATOR, CPI_AUTHORITY_SEED, DEFAULT_JURY_SLASH_BPS, DISPUTE_SEED, JURY_BOARD_SEED,
        VOTE_RECORD_SEED,
    },
    error::PactumDisputesError,
    events::JuryBoardSettled,
    state::{
        Dispute, DisputeMode, DisputeOutcome, DisputeStatus, JuryBoard, VoteChoice, VoteRecord,
    },
};

#[derive(Accounts)]
pub struct SettleJuryBoard<'info> {
    #[account(
        seeds = [DISPUTE_SEED.as_bytes(), dispute.agreement.as_ref()],
        bump = dispute.bump,
        constraint = (
            dispute.status == DisputeStatus::Resolved
                || dispute.status == DisputeStatus::VrfPending
        ) @ PactumDisputesError::InvalidDisputeStatus,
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
        seeds = [MARKETPLACE_SEED.as_bytes(), marketplace.market_id.to_le_bytes().as_ref()],
        bump = marketplace.bump,
        seeds::program = pactum_core::ID,
        constraint = marketplace.key() == dispute.marketplace @ PactumDisputesError::InvalidPartyAccount,
    )]
    pub marketplace: Box<Account<'info, Marketplace>>,

    /// CHECK: Verified by `pactum-treasury` `cpi_slash_stake`.
    #[account(mut)]
    pub judge_stake_vault: UncheckedAccount<'info>,

    /// Jury fee vault token account owned by `cpi_authority` that receives outlier slashes.
    #[account(
        mut,
        constraint = fee_vault.key() == jury_board.fee_vault @ PactumDisputesError::InvalidTokenAccount,
        token::mint = global_config.usdc_mint,
        token::authority = cpi_authority,
    )]
    pub fee_vault: Box<Account<'info, TokenAccount>>,

    /// CHECK: Verified by `pactum-treasury`.
    pub usdc_mint: UncheckedAccount<'info>,

    /// CHECK: Verified by `pactum-treasury`.
    pub treasury_config: UncheckedAccount<'info>,

    #[account(
        seeds = [GLOBAL_CONFIG_SEED.as_bytes()],
        bump = global_config.bump,
        seeds::program = pactum_config::ID,
    )]
    pub global_config: Box<Account<'info, GlobalConfig>>,

    /// CHECK: Disputes CPI authority PDA.
    #[account(seeds = [CPI_AUTHORITY_SEED.as_bytes()], bump)]
    pub cpi_authority: UncheckedAccount<'info>,

    /// CHECK: Treasury CPI authority PDA forwarded to `pactum-treasury`.
    pub treasury_cpi_authority: UncheckedAccount<'info>,

    pub treasury_program: Program<'info, PactumTreasury>,
    pub core_program: Program<'info, PactumCore>,
    /// CHECK: SPL Token program forwarded to `pactum-treasury`.
    pub token_program: UncheckedAccount<'info>,
}

pub fn handler_settle_jury_board<'info>(
    ctx: Context<'info, SettleJuryBoard<'info>>,
    juror_indices: Vec<u8>,
) -> Result<()> {
    let winning_choice = match (ctx.accounts.dispute.status, ctx.accounts.dispute.outcome) {
        (DisputeStatus::Resolved, Some(DisputeOutcome::ClientWins)) => Some(VoteChoice::ClientWins),
        (DisputeStatus::Resolved, Some(DisputeOutcome::ProviderWins)) => {
            Some(VoteChoice::ProviderWins)
        }
        (DisputeStatus::Resolved, Some(DisputeOutcome::NoFault)) => Some(VoteChoice::NoFault),
        (DisputeStatus::VrfPending, None) => None,
        _ => return err!(PactumDisputesError::InvalidDisputeStatus),
    };

    let panel_size = ctx.accounts.jury_board.panel_size;
    require!(
        !juror_indices.is_empty() && ctx.remaining_accounts.len() == juror_indices.len() * 2,
        PactumDisputesError::InvalidJuryAccounts
    );

    let dispute_key = ctx.accounts.dispute.key();
    let round = ctx.accounts.jury_board.round;
    let runoff_choices = ctx.accounts.jury_board.runoff_choices;
    let seeds: &[&[u8]] = &[CPI_AUTHORITY_SEED.as_bytes(), &[ctx.bumps.cpi_authority]];
    let signer = &[seeds];

    for (pos, &idx) in juror_indices.iter().enumerate() {
        require!(idx < panel_size, PactumDisputesError::InvalidJuryAccounts);
        let bit = 1u8
            .checked_shl(idx as u32)
            .ok_or(PactumDisputesError::InvalidJuryAccounts)?;
        require!(
            (ctx.accounts.jury_board.settled_mask & bit) == 0,
            PactumDisputesError::InvalidJuryAccounts
        );
        ctx.accounts.jury_board.settled_mask |= bit;

        let judge_info = &ctx.remaining_accounts[pos * 2];
        let vote_info = &ctx.remaining_accounts[pos * 2 + 1];
        let expected_leaf = ctx.accounts.jury_board.selected_leaves[idx as usize];

        require_keys_eq!(
            *judge_info.owner,
            pactum_core::ID,
            PactumDisputesError::InvalidJuryAccounts
        );
        let (staked_amount, freezed_stake) = {
            let judge_data = judge_info.try_borrow_data()?;
            let mut judge_slice: &[u8] = &judge_data;
            let judge = Judge::try_deserialize(&mut judge_slice)?;
            require_keys_eq!(
                judge.marketplace,
                ctx.accounts.dispute.marketplace,
                PactumDisputesError::InvalidJuryAccounts
            );
            require!(
                judge.leaf_index == expected_leaf,
                PactumDisputesError::InvalidJuryAccounts
            );
            (judge.staked_amount, judge.freezed_stake)
        };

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

        let mut in_consensus = false;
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
                if let (Some(choice), Some(wc)) = (vr.revealed_choice, winning_choice) {
                    let allowed = match runoff_choices {
                        Some(pair) => choice == pair[0] || choice == pair[1],
                        None => true,
                    };
                    if allowed && choice == wc {
                        in_consensus = true;
                    }
                }
            }
        }

        let vote_cpi = CpiContext::new_with_signer(
            ctx.accounts.core_program.key(),
            CpiRecordJudgeVote {
                judge: judge_info.clone(),
                global_config: ctx.accounts.global_config.to_account_info(),
                cpi_authority: ctx.accounts.cpi_authority.to_account_info(),
            },
            signer,
        );
        cpi_record_judge_vote(vote_cpi, in_consensus)?;

        let active_cpi = CpiContext::new_with_signer(
            ctx.accounts.core_program.key(),
            CpiUpdateActiveDisputes {
                judge: Some(judge_info.clone()),
                global_config: ctx.accounts.global_config.to_account_info(),
                cpi_authority: ctx.accounts.cpi_authority.to_account_info(),
            },
            signer,
        );
        cpi_update_active_disputes(active_cpi, ParticipantRole::Judge, -1)?;

        let frozen = ctx.accounts.jury_board.frozen_stakes[idx as usize];
        if in_consensus {
            if frozen > 0 && freezed_stake >= frozen {
                let unfreeze_cpi = CpiContext::new_with_signer(
                    ctx.accounts.core_program.key(),
                    CpiUpdateJudgeStake {
                        judge: judge_info.clone(),
                        global_config: ctx.accounts.global_config.to_account_info(),
                        cpi_authority: ctx.accounts.cpi_authority.to_account_info(),
                    },
                    signer,
                );
                cpi_update_freeze_stake(unfreeze_cpi, frozen, false)?;
            }
        } else {
            let slash_amount = if frozen > 0 {
                frozen
            } else {
                u64::try_from(
                    (staked_amount as u128)
                        .checked_mul(DEFAULT_JURY_SLASH_BPS as u128)
                        .ok_or(PactumDisputesError::MathOverflow)?
                        / BPS_DENOMINATOR,
                )
                .map_err(|_| PactumDisputesError::MathOverflow)?
            };
            if slash_amount > 0 {
                let slash_ctx = CpiContext::new_with_signer(
                    ctx.accounts.treasury_program.key(),
                    CpiSlashStake {
                        cpi_authority: ctx.accounts.cpi_authority.to_account_info(),
                        config: ctx.accounts.treasury_config.to_account_info(),
                        global_config: ctx.accounts.global_config.to_account_info(),
                        marketplace: ctx.accounts.marketplace.to_account_info(),
                        judge: Some(judge_info.clone()),
                        stake_vault: ctx.accounts.judge_stake_vault.to_account_info(),
                        recipient_token_account: ctx.accounts.fee_vault.to_account_info(),
                        usdc_mint: ctx.accounts.usdc_mint.to_account_info(),
                        treasury_cpi_authority: ctx
                            .accounts
                            .treasury_cpi_authority
                            .to_account_info(),
                        core_program: ctx.accounts.core_program.to_account_info(),
                        token_program: ctx.accounts.token_program.to_account_info(),
                    },
                    signer,
                );
                cpi_slash_stake(slash_ctx, ParticipantRole::Judge, slash_amount)?;
                ctx.accounts.jury_board.fee_pool = ctx
                    .accounts
                    .jury_board
                    .fee_pool
                    .checked_add(slash_amount)
                    .ok_or(PactumDisputesError::MathOverflow)?;
            }
        }
    }

    emit!(JuryBoardSettled {
        dispute: dispute_key,
        settled_mask: ctx.accounts.jury_board.settled_mask,
    });
    Ok(())
}
