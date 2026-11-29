use anchor_lang::prelude::*;
use ephemeral_rollups_sdk::{anchor::vrf_callback, vrf::rnd::random_u64};
use solana_sha256_hasher::hashv;

use crate::{
    constants::{
        DISPUTE_SEED, JURY_BOARD_SEED, JURY_PANEL_SIZE, JURY_POOL_SEED, POOL_CAPACITY,
        POOL_REGISTRY_CAPACITY, POOL_REGISTRY_SEED, ROUND_INITIAL,
    },
    error::PactumDisputesError,
    events::{JurorsSelected, JuryPoolSelected},
    state::{Dispute, DisputeMode, DisputeStatus, JuryBoard, JuryPool, PoolRegistry},
    utils::fenwick_find,
};

#[vrf_callback]
#[derive(Accounts)]
pub struct FulfillJuryVrf<'info> {
    #[account(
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
        seeds = [POOL_REGISTRY_SEED.as_bytes(), dispute.marketplace.as_ref()],
        bump,
    )]
    pub pool_registry: AccountLoader<'info, PoolRegistry>,
}

pub fn handler_fulfill_jury_vrf(ctx: Context<FulfillJuryVrf>, randomness: [u8; 32]) -> Result<()> {
    let pool_registry = ctx.accounts.pool_registry.load()?;
    require!(
        pool_registry.total_weight > 0,
        PactumDisputesError::InvalidJuryAccounts
    );

    let jury_board = &mut ctx.accounts.jury_board;
    require!(
        jury_board.random_vrf.is_none() && jury_board.panel_size == 0,
        PactumDisputesError::InvalidVrfState
    );

    let target = random_u64(&randomness) % pool_registry.total_weight;
    let pool_id = fenwick_find(&pool_registry.weights, POOL_REGISTRY_CAPACITY, target) as u16;

    jury_board.pool_id = pool_id;
    jury_board.random_vrf = Some(randomness);
    jury_board.round = ROUND_INITIAL;
    jury_board.runoff_choices = None;
    jury_board.settled_mask = 0;
    jury_board.fee_claimed_mask = 0;
    jury_board.consensus_count = 0;

    emit!(JuryPoolSelected {
        dispute: ctx.accounts.dispute.key(),
        pool_id,
    });
    Ok(())
}

#[derive(Accounts)]
pub struct SelectJurors<'info> {
    #[account(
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
        seeds = [JURY_POOL_SEED.as_bytes(), dispute.marketplace.as_ref(), &jury_board.pool_id.to_le_bytes()],
        bump,
    )]
    pub jury_pool: AccountLoader<'info, JuryPool>,
}

pub fn handler_select_jurors(ctx: Context<SelectJurors>) -> Result<()> {
    let jury_board = &mut ctx.accounts.jury_board;
    let randomness = jury_board
        .random_vrf
        .take()
        .ok_or(PactumDisputesError::InvalidVrfState)?;
    require!(
        jury_board.panel_size == 0,
        PactumDisputesError::InvalidVrfState
    );

    let jury_pool = ctx.accounts.jury_pool.load()?;
    require!(
        jury_pool.total_weight > 0,
        PactumDisputesError::InvalidJuryAccounts
    );

    let mut selected = 0usize;
    let mut nonce: u8 = 0;
    while selected < JURY_PANEL_SIZE && nonce < 64 {
        let derived = hashv(&[&randomness[..], &[nonce]]).to_bytes();
        let target = random_u64(&derived) % jury_pool.total_weight;
        let pos = fenwick_find(&jury_pool.nodes, POOL_CAPACITY, target) as u32;
        if !jury_board.selected_leaves[..selected].contains(&pos) {
            jury_board.selected_leaves[selected] = pos;
            selected += 1;
        }
        nonce = nonce.saturating_add(1);
    }

    require!(
        selected == JURY_PANEL_SIZE,
        PactumDisputesError::InvalidJuryAccounts
    );
    jury_board.panel_size = selected as u8;

    emit!(JurorsSelected {
        dispute: ctx.accounts.dispute.key(),
        pool_id: jury_board.pool_id,
        panel_size: jury_board.panel_size,
    });
    Ok(())
}
