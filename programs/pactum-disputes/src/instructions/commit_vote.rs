use anchor_lang::prelude::*;
use pactum_core::{constants::JUDGE_SEED, state::Judge};

use crate::{
    constants::{DISPUTE_CONFIG_SEED, DISPUTE_SEED, JURY_BOARD_SEED, VOTE_RECORD_SEED},
    error::PactumDisputesError,
    events::VoteCommitted,
    state::{Dispute, DisputeConfig, DisputeStatus, JuryBoard, VoteRecord},
};

#[derive(Accounts)]
#[instruction(juror_index: u8)]
pub struct CommitVote<'info> {
    #[account(
        seeds = [DISPUTE_SEED.as_bytes(), dispute.agreement.as_ref()],
        bump = dispute.bump,
        constraint = dispute.status == DisputeStatus::Voting @ PactumDisputesError::InvalidDisputeStatus,
    )]
    pub dispute: Box<Account<'info, Dispute>>,

    #[account(
        seeds = [JURY_BOARD_SEED.as_bytes(), dispute.key().as_ref()],
        bump = jury_board.bump,
        constraint = jury_board.dispute == dispute.key() @ PactumDisputesError::InvalidJuryAccounts,
    )]
    pub jury_board: Box<Account<'info, JuryBoard>>,

    #[account(
        seeds = [DISPUTE_CONFIG_SEED.as_bytes()],
        bump = dispute_config.bump,
    )]
    pub dispute_config: Box<Account<'info, DisputeConfig>>,

    #[account(
        seeds = [JUDGE_SEED.as_bytes(), dispute.marketplace.as_ref(), authority.key().as_ref()],
        bump = judge.bump,
        seeds::program = pactum_core::ID,
        has_one = authority @ PactumDisputesError::InvalidJuryAccounts,
        constraint = judge.pool_id == jury_board.pool_id @ PactumDisputesError::InvalidJuryAccounts,
    )]
    pub judge: Box<Account<'info, Judge>>,

    #[account(
        init,
        payer = authority,
        space = 8 + VoteRecord::INIT_SPACE,
        seeds = [
            VOTE_RECORD_SEED.as_bytes(),
            dispute.key().as_ref(),
            &[jury_board.round],
            &judge.leaf_index.to_le_bytes(),
        ],
        bump,
    )]
    pub vote_record: Box<Account<'info, VoteRecord>>,

    #[account(mut)]
    pub authority: Signer<'info>,
    pub system_program: Program<'info, System>,
}

pub fn handler_commit_vote(
    ctx: Context<CommitVote>,
    juror_index: u8,
    commit_hash: [u8; 32],
) -> Result<()> {
    let board = &ctx.accounts.jury_board;
    require!(
        juror_index < board.panel_size,
        PactumDisputesError::InvalidJuryAccounts
    );
    require_eq!(
        ctx.accounts.judge.leaf_index,
        board.selected_leaves[juror_index as usize],
        PactumDisputesError::InvalidJuryAccounts
    );

    let now = Clock::get()?.unix_timestamp;
    let vote_deadline = ctx
        .accounts
        .dispute
        .phase_started_at
        .checked_add(ctx.accounts.dispute_config.vote_window_secs)
        .ok_or(PactumDisputesError::MathOverflow)?;
    require!(
        now <= vote_deadline,
        PactumDisputesError::VotingWindowClosed
    );

    let vr = &mut ctx.accounts.vote_record;
    vr.dispute = ctx.accounts.dispute.key();
    vr.round = board.round;
    vr.leaf_index = ctx.accounts.judge.leaf_index;
    vr.commit_hash = commit_hash;
    vr.revealed_choice = None;
    vr.has_revealed = false;
    vr.rent_payer = ctx.accounts.authority.key();
    vr.bump = ctx.bumps.vote_record;

    emit!(VoteCommitted {
        dispute: ctx.accounts.dispute.key(),
        round: board.round,
        leaf_index: vr.leaf_index,
    });
    Ok(())
}
