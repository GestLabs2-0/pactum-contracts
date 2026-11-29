#![allow(clippy::diverging_sub_expression)]
pub mod constants;
pub mod error;
pub mod events;
pub mod instructions;
pub mod state;
pub mod utils;

use anchor_lang::prelude::*;

pub use constants::*;
pub use error::*;
pub use events::*;
pub use instructions::*;
pub use state::*;

// Must match Anchor.toml [programs.devnet] and pactum_config::DISPUTES_PROGRAM_ID.
declare_id!("4W4YXjnDxL3XThzPSimX629hrp2BLDpGH2DcFqRhrfne");

#[program]
pub mod pactum_disputes {
    use super::*;

    pub fn initialize_dispute_config(
        ctx: Context<InitializeDisputeConfig>,
        params: InitializeDisputeConfigParams,
    ) -> Result<()> {
        handler_initialize_dispute_config(ctx, params)
    }

    pub fn update_dispute_config(
        ctx: Context<UpdateDisputeConfig>,
        params: UpdateDisputeConfigParams,
    ) -> Result<()> {
        handler_update_dispute_config(ctx, params)
    }

    pub fn open_dispute(ctx: Context<OpenDispute>) -> Result<()> {
        handler_open_dispute(ctx)
    }

    pub fn link_evidence(ctx: Context<LinkEvidence>, evidence_hash: [u8; 32]) -> Result<()> {
        handler_link_evidence(ctx, evidence_hash)
    }

    pub fn solve_p2p_agreement(
        ctx: Context<SolveP2pAgreement>,
        params: SolveP2pParams,
    ) -> Result<()> {
        handler_solve_p2p_agreement(ctx, params)
    }

    pub fn escalate_dispute(ctx: Context<EscalateDispute>) -> Result<()> {
        handler_escalate_dispute(ctx)
    }

    pub fn resolve_by_integrator(
        ctx: Context<ResolveByIntegrator>,
        outcome: DisputeOutcome,
    ) -> Result<()> {
        handler_resolve_by_integrator(ctx, outcome)
    }

    pub fn tally_or_trigger_runoff<'info>(
        ctx: Context<'info, TallyOrTriggerRunoff<'info>>,
    ) -> Result<()> {
        handler_tally_or_trigger_runoff(ctx)
    }

    pub fn settle_jury_board<'info>(
        ctx: Context<'info, SettleJuryBoard<'info>>,
        juror_indices: Vec<u8>,
    ) -> Result<()> {
        handler_settle_jury_board(ctx, juror_indices)
    }

    pub fn claim_jury_fee(ctx: Context<ClaimJuryFee>, juror_index: u8) -> Result<()> {
        handler_claim_jury_fee(ctx, juror_index)
    }

    pub fn close_dispute(ctx: Context<CloseDispute>) -> Result<()> {
        handler_close_dispute(ctx)
    }

    pub fn init_pool_registry(ctx: Context<InitPoolRegistry>) -> Result<()> {
        handler_init_pool_registry(ctx)
    }

    pub fn register_jury_pool(ctx: Context<RegisterJuryPool>, pool_id: u16) -> Result<()> {
        handler_register_jury_pool(ctx, pool_id)
    }

    pub fn sync_pool_leaf(ctx: Context<SyncPoolLeaf>, pool_id: u16, leaf_index: u32) -> Result<()> {
        handler_sync_pool_leaf(ctx, pool_id, leaf_index)
    }

    pub fn request_jury_vrf(ctx: Context<RequestJuryVrf>, caller_seed: [u8; 32]) -> Result<()> {
        handler_request_jury_vrf(ctx, caller_seed)
    }

    pub fn fulfill_jury_vrf(ctx: Context<FulfillJuryVrf>, randomness: [u8; 32]) -> Result<()> {
        handler_fulfill_jury_vrf(ctx, randomness)
    }

    pub fn select_jurors(ctx: Context<SelectJurors>) -> Result<()> {
        handler_select_jurors(ctx)
    }

    pub fn lock_selected_jurors<'info>(
        ctx: Context<'info, LockSelectedJurors<'info>>,
    ) -> Result<()> {
        handler_lock_selected_jurors(ctx)
    }

    pub fn commit_vote(
        ctx: Context<CommitVote>,
        juror_index: u8,
        commit_hash: [u8; 32],
    ) -> Result<()> {
        handler_commit_vote(ctx, juror_index, commit_hash)
    }

    pub fn reveal_vote(
        ctx: Context<RevealVote>,
        juror_index: u8,
        choice: VoteChoice,
        salt: [u8; 32],
    ) -> Result<()> {
        handler_reveal_vote(ctx, juror_index, choice, salt)
    }
}
