use anchor_lang::prelude::*;
use anchor_spl::token::{self, Token, TokenAccount, Transfer};
use pactum_config::{GlobalConfig, GLOBAL_CONFIG_SEED};
use pactum_core::{
    constants::{JUDGE_SEED, MARKETPLACE_SEED},
    state::{Judge, Marketplace},
};

use crate::{
    constants::{CPI_AUTHORITY_SEED, DISPUTE_SEED, JURY_BOARD_SEED, VOTE_RECORD_SEED},
    error::PactumDisputesError,
    events::JuryFeeClaimed,
    state::{
        Dispute, DisputeMode, DisputeOutcome, DisputeStatus, JuryBoard, VoteChoice, VoteRecord,
    },
};

#[derive(Accounts)]
#[instruction(juror_index: u8)]
pub struct ClaimJuryFee<'info> {
    #[account(
        seeds = [DISPUTE_SEED.as_bytes(), dispute.agreement.as_ref()],
        bump = dispute.bump,
        constraint = dispute.status == DisputeStatus::Resolved @ PactumDisputesError::InvalidDisputeStatus,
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

    #[account(
        seeds = [JUDGE_SEED.as_bytes(), marketplace.key().as_ref(), authority.key().as_ref()],
        bump = judge.bump,
        seeds::program = pactum_core::ID,
        has_one = authority @ PactumDisputesError::InvalidJuryAccounts,
        constraint = judge.pool_id == jury_board.pool_id @ PactumDisputesError::InvalidJuryAccounts,
    )]
    pub judge: Box<Account<'info, Judge>>,

    #[account(
        seeds = [
            VOTE_RECORD_SEED.as_bytes(),
            dispute.key().as_ref(),
            &[jury_board.round],
            &judge.leaf_index.to_le_bytes(),
        ],
        bump = vote_record.bump,
        constraint = vote_record.dispute == dispute.key() @ PactumDisputesError::VoteRecordMismatch,
    )]
    pub vote_record: Box<Account<'info, VoteRecord>>,

    #[account(
        mut,
        constraint = fee_vault.key() == jury_board.fee_vault @ PactumDisputesError::InvalidTokenAccount,
        token::mint = global_config.usdc_mint,
        token::authority = cpi_authority,
    )]
    pub fee_vault: Account<'info, TokenAccount>,

    #[account(
        mut,
        token::mint = global_config.usdc_mint,
        token::authority = authority,
    )]
    pub judge_token_account: Account<'info, TokenAccount>,

    #[account(
        seeds = [GLOBAL_CONFIG_SEED.as_bytes()],
        bump = global_config.bump,
        seeds::program = pactum_config::ID,
    )]
    pub global_config: Box<Account<'info, GlobalConfig>>,

    /// CHECK: Disputes CPI authority PDA that owns `fee_vault`.
    #[account(seeds = [CPI_AUTHORITY_SEED.as_bytes()], bump)]
    pub cpi_authority: UncheckedAccount<'info>,

    pub authority: Signer<'info>,
    pub token_program: Program<'info, Token>,
}

pub fn handler_claim_jury_fee(ctx: Context<ClaimJuryFee>, juror_index: u8) -> Result<()> {
    let board = &mut ctx.accounts.jury_board;
    require!(
        juror_index < board.panel_size,
        PactumDisputesError::InvalidJuryAccounts
    );
    let full_settled_mask = (1u8
        .checked_shl(board.panel_size as u32)
        .ok_or(PactumDisputesError::InvalidJuryAccounts)?)
    .saturating_sub(1);
    require_eq!(
        board.settled_mask,
        full_settled_mask,
        PactumDisputesError::InvalidDisputeStatus
    );
    require_eq!(
        ctx.accounts.judge.leaf_index,
        board.selected_leaves[juror_index as usize],
        PactumDisputesError::InvalidJuryAccounts
    );

    let bit = 1u8
        .checked_shl(juror_index as u32)
        .ok_or(PactumDisputesError::InvalidJuryAccounts)?;
    require!(
        (board.fee_claimed_mask & bit) == 0,
        PactumDisputesError::JuryFeeAlreadyClaimed
    );

    let winning_choice = match ctx.accounts.dispute.outcome {
        Some(DisputeOutcome::ClientWins) => VoteChoice::ClientWins,
        Some(DisputeOutcome::ProviderWins) => VoteChoice::ProviderWins,
        Some(DisputeOutcome::NoFault) => VoteChoice::NoFault,
        _ => return err!(PactumDisputesError::InvalidDisputeStatus),
    };

    let vr = &ctx.accounts.vote_record;
    let revealed = vr
        .revealed_choice
        .filter(|_| vr.has_revealed)
        .ok_or(PactumDisputesError::NotConsensusJuror)?;
    let in_runoff = match board.runoff_choices {
        Some(pair) => revealed == pair[0] || revealed == pair[1],
        None => true,
    };
    require!(
        in_runoff && revealed == winning_choice,
        PactumDisputesError::NotConsensusJuror
    );
    require!(
        board.consensus_count > 0 && board.fee_pool > 0,
        PactumDisputesError::InvalidConfig
    );

    board.fee_claimed_mask |= bit;
    let claimed_count = board.fee_claimed_mask.count_ones() as u64;
    let consensus_count = board.consensus_count as u64;
    let base_share = board
        .fee_pool
        .checked_div(consensus_count)
        .ok_or(PactumDisputesError::MathOverflow)?;
    // Last consensus juror receives any integer-division remainder so no dust remains locked.
    let payout = if claimed_count == consensus_count {
        let already_allocated = base_share
            .checked_mul(consensus_count.saturating_sub(1))
            .ok_or(PactumDisputesError::MathOverflow)?;
        board
            .fee_pool
            .checked_sub(already_allocated)
            .ok_or(PactumDisputesError::MathOverflow)?
    } else {
        base_share
    };

    let seeds: &[&[u8]] = &[CPI_AUTHORITY_SEED.as_bytes(), &[ctx.bumps.cpi_authority]];
    let signer = &[seeds];
    token::transfer(
        CpiContext::new_with_signer(
            ctx.accounts.token_program.key(),
            Transfer {
                from: ctx.accounts.fee_vault.to_account_info(),
                to: ctx.accounts.judge_token_account.to_account_info(),
                authority: ctx.accounts.cpi_authority.to_account_info(),
            },
            signer,
        ),
        payout,
    )?;

    emit!(JuryFeeClaimed {
        dispute: ctx.accounts.dispute.key(),
        judge: ctx.accounts.judge.key(),
        juror_index,
        amount: payout,
    });
    Ok(())
}
