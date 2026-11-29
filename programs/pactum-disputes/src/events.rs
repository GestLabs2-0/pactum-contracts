use anchor_lang::prelude::*;
use pactum_core::state::DisputeParty;

use crate::state::{DisputeMode, DisputeOutcome, VoteChoice};

#[event]
pub struct DisputeConfigInitialized {
    pub authority: Pubkey,
    pub global_config: Pubkey,
    pub p2p_window_secs: i64,
    pub vote_window_secs: i64,
    pub reveal_window_secs: i64,
    pub no_fault_fee_bps: u16,
}

#[event]
pub struct DisputeConfigUpdated {
    pub authority: Pubkey,
    pub p2p_window_secs: i64,
    pub vote_window_secs: i64,
    pub reveal_window_secs: i64,
    pub no_fault_fee_bps: u16,
}

#[event]
pub struct DisputeOpened {
    pub dispute: Pubkey,
    pub agreement: Pubkey,
    pub marketplace: Pubkey,
    pub opened_by: DisputeParty,
    pub mode: DisputeMode,
}

#[event]
pub struct EvidenceLinked {
    pub dispute: Pubkey,
    pub party: DisputeParty,
    pub evidence_hash: [u8; 32],
}

#[event]
pub struct P2pAgreementSolved {
    pub dispute: Pubkey,
    pub agreement: Pubkey,
    pub restore_previous_status: bool,
    pub client_payout: u64,
    pub provider_payout: u64,
}

#[event]
pub struct DisputeEscalated {
    pub dispute: Pubkey,
    pub agreement: Pubkey,
    pub mode: DisputeMode,
}

#[event]
pub struct DisputeResolvedByIntegrator {
    pub dispute: Pubkey,
    pub agreement: Pubkey,
    pub integrator: Pubkey,
    pub outcome: DisputeOutcome,
}

#[event]
pub struct JuryRunoffTriggered {
    pub dispute: Pubkey,
    pub round: u8,
    pub choices: [VoteChoice; 2],
}

#[event]
pub struct JuryNoQuorum {
    pub dispute: Pubkey,
    pub round: u8,
}

#[event]
pub struct JuryTallied {
    pub dispute: Pubkey,
    pub round: u8,
    pub outcome: DisputeOutcome,
    pub fee_payout: u64,
}

#[event]
pub struct JuryBoardSettled {
    pub dispute: Pubkey,
    pub settled_mask: u8,
}

#[event]
pub struct JuryFeeClaimed {
    pub dispute: Pubkey,
    pub judge: Pubkey,
    pub juror_index: u8,
    pub amount: u64,
}

#[event]
pub struct PoolRegistryInitialized {
    pub marketplace: Pubkey,
    pub registry: Pubkey,
}

#[event]
pub struct JuryPoolRegistered {
    pub marketplace: Pubkey,
    pub registry: Pubkey,
    pub jury_pool: Pubkey,
    pub pool_id: u16,
}

#[event]
pub struct DisputeClosed {
    pub dispute: Pubkey,
    pub agreement: Pubkey,
    pub rent_payer: Pubkey,
}

#[event]
pub struct PoolLeafSynced {
    pub marketplace: Pubkey,
    pub pool_id: u16,
    pub leaf_index: u32,
    pub judge: Pubkey,
    pub weight: u64,
}

#[event]
pub struct JuryVrfRequested {
    pub dispute: Pubkey,
    pub jury_board: Pubkey,
}

#[event]
pub struct JuryPoolSelected {
    pub dispute: Pubkey,
    pub pool_id: u16,
}

#[event]
pub struct JurorsSelected {
    pub dispute: Pubkey,
    pub pool_id: u16,
    pub panel_size: u8,
}

#[event]
pub struct JurorsLocked {
    pub dispute: Pubkey,
    pub pool_id: u16,
    pub panel_size: u8,
}

#[event]
pub struct VoteCommitted {
    pub dispute: Pubkey,
    pub round: u8,
    pub leaf_index: u32,
}

#[event]
pub struct VoteRevealed {
    pub dispute: Pubkey,
    pub round: u8,
    pub leaf_index: u32,
    pub choice: crate::state::VoteChoice,
}
