use anchor_lang::prelude::*;
use pactum_core::{constants::MARKETPLACE_SEED, state::Marketplace};

use crate::{
    constants::POOL_REGISTRY_SEED, error::PactumDisputesError, events::PoolRegistryInitialized,
    state::PoolRegistry,
};

#[derive(Accounts)]
pub struct InitPoolRegistry<'info> {
    #[account(
        init,
        payer = payer,
        space = PoolRegistry::SPACE,
        seeds = [POOL_REGISTRY_SEED.as_bytes(), marketplace.key().as_ref()],
        bump,
    )]
    pub pool_registry: AccountLoader<'info, PoolRegistry>,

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

pub fn handler_init_pool_registry(ctx: Context<InitPoolRegistry>) -> Result<()> {
    let mut registry = ctx.accounts.pool_registry.load_init()?;
    registry.marketplace = ctx.accounts.marketplace.key();
    registry.total_weight = 0;
    registry.pool_count = 0;

    emit!(PoolRegistryInitialized {
        marketplace: ctx.accounts.marketplace.key(),
        registry: ctx.accounts.pool_registry.key(),
    });
    Ok(())
}
