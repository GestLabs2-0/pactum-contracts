use anchor_lang::prelude::*;
use pactum_core::{constants::JUDGE_SEED, state::Judge};

use crate::{
    constants::{DISPUTE_CONFIG_SEED, DISPUTE_SEED, JURY_BOARD_SEED, VOTE_RECORD_SEED},
    error::PactumDisputesError,
    events::VoteRevealed,
    state::{Dispute, DisputeConfig, DisputeStatus, JuryBoard, VoteChoice, VoteRecord},
    utils::compute_vote_commit_hash,
};

#[derive(Accounts)]
#[instruction(juror_index: u8)]
pub struct RevealVote<'info> {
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
        mut,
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

    pub authority: Signer<'info>,
}

pub fn handler_reveal_vote(
    ctx: Context<RevealVote>,
    juror_index: u8,
    choice: VoteChoice,
    salt: [u8; 32],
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

    if let Some(pair) = board.runoff_choices {
        require!(
            choice == pair[0] || choice == pair[1],
            PactumDisputesError::InvalidVoteCommit
        );
    }

    let now = Clock::get()?.unix_timestamp;
    let vote_end = ctx
        .accounts
        .dispute
        .phase_started_at
        .checked_add(ctx.accounts.dispute_config.vote_window_secs)
        .ok_or(PactumDisputesError::MathOverflow)?;
    let reveal_end = vote_end
        .checked_add(ctx.accounts.dispute_config.reveal_window_secs)
        .ok_or(PactumDisputesError::MathOverflow)?;
    require!(
        now >= vote_end && now <= reveal_end,
        PactumDisputesError::OutsideRevealWindow
    );

    let vr = &mut ctx.accounts.vote_record;
    require!(!vr.has_revealed, PactumDisputesError::VoteAlreadyRevealed);
    let expected_hash = compute_vote_commit_hash(choice, &salt);
    require!(
        expected_hash == vr.commit_hash,
        PactumDisputesError::InvalidVoteCommit
    );

    vr.revealed_choice = Some(choice);
    vr.has_revealed = true;

    emit!(VoteRevealed {
        dispute: ctx.accounts.dispute.key(),
        round: board.round,
        leaf_index: vr.leaf_index,
        choice,
    });
    Ok(())
}
