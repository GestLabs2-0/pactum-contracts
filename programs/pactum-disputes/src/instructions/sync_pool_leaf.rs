use anchor_lang::prelude::*;
use pactum_core::{
    constants::{JUDGE_SEED, MARKETPLACE_SEED},
    state::{Judge, Marketplace},
};

use crate::{
    constants::{JURY_POOL_SEED, POOL_CAPACITY, POOL_LEAF_SEED, POOL_REGISTRY_SEED},
    error::PactumDisputesError,
    events::PoolLeafSynced,
    state::{JuryPool, PoolLeaf, PoolRegistry},
    utils::fenwick_set,
};

#[derive(Accounts)]
#[instruction(pool_id: u16, leaf_index: u32)]
pub struct SyncPoolLeaf<'info> {
    #[account(
        mut,
        seeds = [POOL_REGISTRY_SEED.as_bytes(), marketplace.key().as_ref()],
        bump,
        constraint = pool_registry.load()?.marketplace == marketplace.key() @ PactumDisputesError::InvalidPartyAccount,
    )]
    pub pool_registry: AccountLoader<'info, PoolRegistry>,

    #[account(
        mut,
        seeds = [JURY_POOL_SEED.as_bytes(), marketplace.key().as_ref(), &pool_id.to_le_bytes()],
        bump,
        constraint = jury_pool.load()?.marketplace == marketplace.key() @ PactumDisputesError::InvalidPartyAccount,
    )]
    pub jury_pool: AccountLoader<'info, JuryPool>,

    #[account(
        init_if_needed,
        payer = authority,
        space = 8 + PoolLeaf::INIT_SPACE,
        seeds = [
            POOL_LEAF_SEED.as_bytes(),
            marketplace.key().as_ref(),
            &pool_id.to_le_bytes(),
            &leaf_index.to_le_bytes(),
        ],
        bump,
    )]
    pub pool_leaf: Account<'info, PoolLeaf>,

    #[account(
        seeds = [MARKETPLACE_SEED.as_bytes(), marketplace.market_id.to_le_bytes().as_ref()],
        bump = marketplace.bump,
        seeds::program = pactum_core::ID,
        constraint = marketplace.is_active @ PactumDisputesError::InvalidPartyAccount,
    )]
    pub marketplace: Box<Account<'info, Marketplace>>,

    #[account(
        seeds = [JUDGE_SEED.as_bytes(), marketplace.key().as_ref(), authority.key().as_ref()],
        bump = judge.bump,
        seeds::program = pactum_core::ID,
        has_one = authority @ PactumDisputesError::InvalidJuryAccounts,
        constraint = judge.pool_id == pool_id @ PactumDisputesError::InvalidJuryAccounts,
        constraint = judge.leaf_index == leaf_index @ PactumDisputesError::InvalidJuryAccounts,
    )]
    pub judge: Box<Account<'info, Judge>>,

    #[account(mut)]
    pub authority: Signer<'info>,
    pub system_program: Program<'info, System>,
}

pub fn handler_sync_pool_leaf(
    ctx: Context<SyncPoolLeaf>,
    pool_id: u16,
    leaf_index: u32,
) -> Result<()> {
    let idx = leaf_index as usize;
    require!(
        idx < POOL_CAPACITY,
        PactumDisputesError::InvalidJuryAccounts
    );

    let mut registry = ctx.accounts.pool_registry.load_mut()?;
    require!(
        pool_id < registry.pool_count,
        PactumDisputesError::InvalidPoolRegistration
    );

    let mut pool = ctx.accounts.jury_pool.load_mut()?;
    let leaf = &mut ctx.accounts.pool_leaf;
    if leaf.judge == Pubkey::default() {
        require!(
            leaf_index <= pool.next_leaf,
            PactumDisputesError::InvalidJuryAccounts
        );
        if leaf_index == pool.next_leaf {
            pool.next_leaf = pool
                .next_leaf
                .checked_add(1)
                .ok_or(PactumDisputesError::MathOverflow)?;
        } else {
            pool.vacant_count = pool.vacant_count.saturating_sub(1);
        }
        leaf.judge = ctx.accounts.judge.key();
        leaf.rent_payer = ctx.accounts.authority.key();
        leaf.bump = ctx.bumps.pool_leaf;
    } else {
        require_keys_eq!(
            leaf.judge,
            ctx.accounts.judge.key(),
            PactumDisputesError::VoteRecordMismatch
        );
    }

    let judge = &ctx.accounts.judge;
    let new_weight = if judge.is_banned || !judge.is_active_in_pool {
        0
    } else {
        judge.staked_amount
    };

    let mut pool_total = pool.total_weight;
    fenwick_set(
        &mut pool.nodes,
        &mut pool_total,
        POOL_CAPACITY,
        idx,
        new_weight,
    )?;
    pool.total_weight = pool_total;

    let mut reg_total = registry.total_weight;
    let reg_cap = registry.weights.len();
    fenwick_set(
        &mut registry.weights,
        &mut reg_total,
        reg_cap,
        pool_id as usize,
        pool_total,
    )?;
    registry.total_weight = reg_total;

    emit!(PoolLeafSynced {
        marketplace: ctx.accounts.marketplace.key(),
        pool_id,
        leaf_index,
        judge: judge.key(),
        weight: new_weight,
    });
    Ok(())
}
