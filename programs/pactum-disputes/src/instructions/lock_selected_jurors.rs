use anchor_lang::prelude::*;
use pactum_config::{GlobalConfig, GLOBAL_CONFIG_SEED};
use pactum_core::{
    cpi::accounts::{CpiUpdateActiveDisputes, CpiUpdateJudgeStake},
    cpi::{cpi_update_active_disputes, cpi_update_freeze_stake},
    program::PactumCore,
    state::{Judge, ParticipantRole},
};

use crate::{
    constants::{
        BPS_DENOMINATOR, CPI_AUTHORITY_SEED, DEFAULT_JURY_SLASH_BPS, DISPUTE_SEED, JURY_BOARD_SEED,
        POOL_LEAF_SEED,
    },
    error::PactumDisputesError,
    events::JurorsLocked,
    state::{Dispute, DisputeMode, DisputeStatus, JuryBoard, PoolLeaf},
};

#[derive(Accounts)]
pub struct LockSelectedJurors<'info> {
    #[account(
        mut,
        seeds = [DISPUTE_SEED.as_bytes(), dispute.agreement.as_ref()],
        bump = dispute.bump,
        constraint = dispute.status == DisputeStatus::VrfPending @ PactumDisputesError::InvalidDisputeStatus,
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
        seeds = [GLOBAL_CONFIG_SEED.as_bytes()],
        bump = global_config.bump,
        seeds::program = pactum_config::ID,
    )]
    pub global_config: Box<Account<'info, GlobalConfig>>,

    /// CHECK: Disputes CPI authority PDA.
    #[account(seeds = [CPI_AUTHORITY_SEED.as_bytes()], bump)]
    pub cpi_authority: UncheckedAccount<'info>,

    pub core_program: Program<'info, PactumCore>,
}

pub fn handler_lock_selected_jurors<'info>(
    ctx: Context<'info, LockSelectedJurors<'info>>,
) -> Result<()> {
    let board = &mut ctx.accounts.jury_board;
    require!(
        board.panel_size > 0 && board.random_vrf.is_none(),
        PactumDisputesError::InvalidVrfState
    );
    let panel_size = board.panel_size as usize;
    require!(
        ctx.remaining_accounts.len() == panel_size * 2,
        PactumDisputesError::InvalidJuryAccounts
    );

    let marketplace_key = ctx.accounts.dispute.marketplace;
    let pool_id = board.pool_id;
    let seeds: &[&[u8]] = &[CPI_AUTHORITY_SEED.as_bytes(), &[ctx.bumps.cpi_authority]];
    let signer = &[seeds];

    for i in 0..panel_size {
        let leaf_info = &ctx.remaining_accounts[i * 2];
        let judge_info = &ctx.remaining_accounts[i * 2 + 1];
        let leaf_index = board.selected_leaves[i];

        let (expected_leaf_pda, _) = Pubkey::find_program_address(
            &[
                POOL_LEAF_SEED.as_bytes(),
                marketplace_key.as_ref(),
                &pool_id.to_le_bytes(),
                &leaf_index.to_le_bytes(),
            ],
            ctx.program_id,
        );
        require_keys_eq!(
            leaf_info.key(),
            expected_leaf_pda,
            PactumDisputesError::VoteRecordMismatch
        );
        require_keys_eq!(
            *leaf_info.owner,
            *ctx.program_id,
            PactumDisputesError::VoteRecordMismatch
        );
        let leaf_judge = {
            let data = leaf_info.try_borrow_data()?;
            let mut slice: &[u8] = &data;
            PoolLeaf::try_deserialize(&mut slice)?.judge
        };
        require_keys_eq!(
            judge_info.key(),
            leaf_judge,
            PactumDisputesError::InvalidJuryAccounts
        );
        require_keys_eq!(
            *judge_info.owner,
            pactum_core::ID,
            PactumDisputesError::InvalidJuryAccounts
        );

        let (staked_amount, freezed_stake) = {
            let data = judge_info.try_borrow_data()?;
            let mut slice: &[u8] = &data;
            let judge = Judge::try_deserialize(&mut slice)?;
            require_keys_eq!(
                judge.marketplace,
                marketplace_key,
                PactumDisputesError::InvalidJuryAccounts
            );
            require!(
                judge.pool_id == pool_id && judge.leaf_index == leaf_index,
                PactumDisputesError::InvalidJuryAccounts
            );
            require!(
                !judge.is_banned && judge.is_active_in_pool,
                PactumDisputesError::InvalidJuryAccounts
            );
            (judge.staked_amount, judge.freezed_stake)
        };

        let target_freeze = u64::try_from(
            (staked_amount as u128)
                .checked_mul(DEFAULT_JURY_SLASH_BPS as u128)
                .ok_or(PactumDisputesError::MathOverflow)?
                / BPS_DENOMINATOR,
        )
        .map_err(|_| PactumDisputesError::MathOverflow)?;
        let available = staked_amount.saturating_sub(freezed_stake);
        let freeze_amount = target_freeze.min(available);
        board.frozen_stakes[i] = freeze_amount;

        if freeze_amount > 0 {
            let freeze_cpi = CpiContext::new_with_signer(
                ctx.accounts.core_program.key(),
                CpiUpdateJudgeStake {
                    judge: judge_info.clone(),
                    global_config: ctx.accounts.global_config.to_account_info(),
                    cpi_authority: ctx.accounts.cpi_authority.to_account_info(),
                },
                signer,
            );
            cpi_update_freeze_stake(freeze_cpi, freeze_amount, true)?;
        }

        let active_cpi = CpiContext::new_with_signer(
            ctx.accounts.core_program.key(),
            CpiUpdateActiveDisputes {
                judge: Some(judge_info.clone()),
                global_config: ctx.accounts.global_config.to_account_info(),
                cpi_authority: ctx.accounts.cpi_authority.to_account_info(),
            },
            signer,
        );
        cpi_update_active_disputes(active_cpi, ParticipantRole::Judge, 1)?;
    }

    let now = Clock::get()?.unix_timestamp;
    ctx.accounts.dispute.status = DisputeStatus::Voting;
    ctx.accounts.dispute.phase_started_at = now;

    emit!(JurorsLocked {
        dispute: ctx.accounts.dispute.key(),
        pool_id,
        panel_size: board.panel_size,
    });
    Ok(())
}
