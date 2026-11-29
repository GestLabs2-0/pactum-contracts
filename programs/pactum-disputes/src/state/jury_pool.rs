use anchor_lang::prelude::*;

use crate::constants::{POOL_CAPACITY, POOL_REGISTRY_CAPACITY};

/// Master Fenwick-tree index of all `JuryPool` accounts for a marketplace.
/// Seeds: `[POOL_REGISTRY_SEED.as_bytes(), marketplace.as_ref()]`
/// (`["pool_registry", marketplace]`).
#[account(zero_copy)]
pub struct PoolRegistry {
    pub marketplace: Pubkey,
    pub total_weight: u64,
    pub weights: [u64; POOL_REGISTRY_CAPACITY],
    pub pool_count: u16,
    pub _padding: [u8; 6],
}

impl PoolRegistry {
    pub const SPACE: usize = 8 + core::mem::size_of::<Self>();
}

/// Partitioned jury sortition pool backed by a 1-indexed Fenwick tree (`nodes`).
/// Seeds: `[JURY_POOL_SEED.as_bytes(), marketplace.as_ref(), &pool_id.to_le_bytes()]`
/// (`["jury_pool", marketplace, pool_id]`).
#[account(zero_copy)]
pub struct JuryPool {
    pub marketplace: Pubkey,
    pub total_weight: u64,
    pub nodes: [u64; POOL_CAPACITY],
    pub next_leaf: u32,
    pub vacant_count: u32,
    pub pool_id: u16,
    pub _padding: [u8; 6],
}

impl JuryPool {
    pub const SPACE: usize = 8 + core::mem::size_of::<Self>();
}

/// Maps a `(pool_id, leaf_index)` slot to a `Judge` profile PDA.
/// Seeds: `[POOL_LEAF_SEED.as_bytes(), marketplace.as_ref(), &pool_id.to_le_bytes(), &leaf_index.to_le_bytes()]`
/// (`["pool_leaf", marketplace, pool_id, leaf_index]`).
#[account]
#[derive(InitSpace)]
pub struct PoolLeaf {
    pub judge: Pubkey,
    pub rent_payer: Pubkey,
    pub bump: u8,
}
