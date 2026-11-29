use anchor_lang::prelude::*;

use crate::{constants::JURY_PANEL_SIZE, state::VoteChoice};

/// Isolated decentralized-jury state created only when a dispute enters `DecentralizedJury`.
/// Seeds: `[JURY_BOARD_SEED.as_bytes(), dispute.as_ref()]` (`["jury_board", dispute]`).
#[account]
#[derive(InitSpace)]
pub struct JuryBoard {
    pub dispute: Pubkey,
    pub pool_id: u16,
    pub selected_leaves: [u32; JURY_PANEL_SIZE],
    pub frozen_stakes: [u64; JURY_PANEL_SIZE],
    pub panel_size: u8,
    pub round: u8,
    pub runoff_choices: Option<[VoteChoice; 2]>,
    pub random_vrf: Option<[u8; 32]>,
    pub fee_pool: u64,
    pub fee_vault: Pubkey,
    pub consensus_count: u8,
    pub fee_claimed_mask: u8,
    pub settled_mask: u8,
    pub rent_payer: Pubkey,
    pub bump: u8,
}
