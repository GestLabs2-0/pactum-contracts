use anchor_lang::prelude::*;
use pactum_core::{constants::MARKETPLACE_SEED, state::Marketplace};

use crate::{
    constants::{JURY_POOL_SEED, POOL_CAPACITY, POOL_REGISTRY_CAPACITY, POOL_REGISTRY_SEED},
    error::PactumDisputesError,
    events::JuryPoolRegistered,
    state::{JuryPool, PoolRegistry},
};

#[derive(Accounts)]
#[instruction(pool_id: u16)]
pub struct RegisterJuryPool<'info> {
    #[account(
        mut,
        seeds = [POOL_REGISTRY_SEED.as_bytes(), marketplace.key().as_ref()],
        bump,
        constraint = pool_registry.load()?.marketplace == marketplace.key() @ PactumDisputesError::InvalidPartyAccount,
    )]
    pub pool_registry: AccountLoader<'info, PoolRegistry>,

    #[account(
        init,
        payer = payer,
        space = JuryPool::SPACE,
        seeds = [JURY_POOL_SEED.as_bytes(), marketplace.key().as_ref(), &pool_id.to_le_bytes()],
        bump,
    )]
    pub jury_pool: AccountLoader<'info, JuryPool>,

    /// Required when `pool_id > 0` to verify the previous pool is already full.
    pub prev_jury_pool: Option<AccountLoader<'info, JuryPool>>,

    #[account(
        seeds = [MARKETPLACE_SEED.as_bytes(), marketplace.market_id.to_le_bytes().as_ref()],
        bump = marketplace.bump,
        seeds::program = pactum_core::ID,
        constraint = marketplace.is_active @ PactumDisputesError::InvalidPartyAccount,
    )]
    pub marketplace: Box<Account<'info, Marketplace>>,

    #[account(mut)]
    pub payer: Signer<'info>,

    pub system_program: Program<'info, System>,
}

pub fn handler_register_jury_pool(ctx: Context<RegisterJuryPool>, pool_id: u16) -> Result<()> {
    let mut registry = ctx.accounts.pool_registry.load_mut()?;
    require!(
        (registry.pool_count as usize) < POOL_REGISTRY_CAPACITY,
        PactumDisputesError::InvalidPoolRegistration
    );
    require_eq!(
        pool_id,
        registry.pool_count,
        PactumDisputesError::InvalidPoolRegistration
    );

    if let Some(prev_id) = pool_id.checked_sub(1) {
        let prev_loader = ctx
            .accounts
            .prev_jury_pool
            .as_ref()
            .ok_or(PactumDisputesError::InvalidPoolRegistration)?;
        let (expected_prev, _) = Pubkey::find_program_address(
            &[
                JURY_POOL_SEED.as_bytes(),
                ctx.accounts.marketplace.key().as_ref(),
                &prev_id.to_le_bytes(),
            ],
            ctx.program_id,
        );
        require_keys_eq!(
            prev_loader.key(),
            expected_prev,
            PactumDisputesError::InvalidPoolRegistration
        );
        let prev_pool = prev_loader.load()?;
        require!(
            prev_pool.next_leaf as usize == POOL_CAPACITY && prev_pool.vacant_count == 0,
            PactumDisputesError::InvalidPoolRegistration
        );
    }

    let mut pool = ctx.accounts.jury_pool.load_init()?;
    pool.marketplace = ctx.accounts.marketplace.key();
    pool.total_weight = 0;
    pool.next_leaf = 0;
    pool.vacant_count = 0;
    pool.pool_id = pool_id;

    registry.pool_count = registry
        .pool_count
        .checked_add(1)
        .ok_or(PactumDisputesError::MathOverflow)?;

    emit!(JuryPoolRegistered {
        marketplace: ctx.accounts.marketplace.key(),
        registry: ctx.accounts.pool_registry.key(),
        jury_pool: ctx.accounts.jury_pool.key(),
        pool_id,
    });
    Ok(())
}
