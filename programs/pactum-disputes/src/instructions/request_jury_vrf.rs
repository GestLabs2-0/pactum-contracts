use anchor_lang::prelude::*;
use ephemeral_rollups_sdk::{
    anchor::vrf,
    vrf::{
        consts::program_identity_pubkey,
        instructions::{create_request_randomness_ix_const, RequestRandomnessParams},
        types::SerializableAccountMeta,
    },
};

use crate::{
    constants::{DISPUTE_SEED, JURY_BOARD_SEED, POOL_REGISTRY_SEED, ROUND_INITIAL},
    error::PactumDisputesError,
    events::JuryVrfRequested,
    state::{Dispute, DisputeMode, DisputeStatus, JuryBoard, PoolRegistry},
};

#[vrf]
#[derive(Accounts)]
pub struct RequestJuryVrf<'info> {
    #[account(
        mut,
        seeds = [DISPUTE_SEED.as_bytes(), dispute.agreement.as_ref()],
        bump = dispute.bump,
        constraint = dispute.status == DisputeStatus::VrfPending @ PactumDisputesError::InvalidDisputeStatus,
        constraint = dispute.mode == DisputeMode::DecentralizedJury @ PactumDisputesError::InvalidDisputeMode,
    )]
    pub dispute: Box<Account<'info, Dispute>>,

    #[account(
        init_if_needed,
        payer = payer,
        space = 8 + JuryBoard::INIT_SPACE,
        seeds = [JURY_BOARD_SEED.as_bytes(), dispute.key().as_ref()],
        bump,
    )]
    pub jury_board: Box<Account<'info, JuryBoard>>,

    #[account(
        seeds = [POOL_REGISTRY_SEED.as_bytes(), dispute.marketplace.as_ref()],
        bump,
        constraint = pool_registry.load()?.total_weight > 0 @ PactumDisputesError::InvalidJuryAccounts,
    )]
    pub pool_registry: AccountLoader<'info, PoolRegistry>,

    /// CHECK: Oracle queue for `ephemeral-vrf-sdk`.
    #[account(mut)]
    pub oracle_queue: UncheckedAccount<'info>,

    #[account(mut)]
    pub payer: Signer<'info>,
    pub system_program: Program<'info, System>,
}

pub fn handler_request_jury_vrf(ctx: Context<RequestJuryVrf>, caller_seed: [u8; 32]) -> Result<()> {
    let board = &mut ctx.accounts.jury_board;
    require!(
        board.random_vrf.is_none() && board.panel_size == 0,
        PactumDisputesError::InvalidVrfState
    );

    if board.dispute == Pubkey::default() {
        board.dispute = ctx.accounts.dispute.key();
        board.rent_payer = ctx.accounts.payer.key();
        board.bump = ctx.bumps.jury_board;
    } else {
        require_keys_eq!(
            board.dispute,
            ctx.accounts.dispute.key(),
            PactumDisputesError::InvalidJuryAccounts
        );
    }
    board.round = ROUND_INITIAL;
    board.runoff_choices = None;
    board.settled_mask = 0;
    board.fee_claimed_mask = 0;
    board.consensus_count = 0;

    let ix = create_request_randomness_ix_const(
        RequestRandomnessParams {
            payer: ctx.accounts.payer.key(),
            oracle_queue: ctx.accounts.oracle_queue.key(),
            callback_program_id: crate::ID,
            callback_discriminator: crate::instruction::FulfillJuryVrf::DISCRIMINATOR.to_vec(),
            caller_seed,
            accounts_metas: Some(vec![
                SerializableAccountMeta {
                    pubkey: ctx.accounts.dispute.key(),
                    is_signer: false,
                    is_writable: false,
                },
                SerializableAccountMeta {
                    pubkey: ctx.accounts.jury_board.key(),
                    is_signer: false,
                    is_writable: true,
                },
                SerializableAccountMeta {
                    pubkey: ctx.accounts.pool_registry.key(),
                    is_signer: false,
                    is_writable: false,
                },
            ]),
            ..Default::default()
        },
        program_identity_pubkey(&crate::ID),
    );
    ctx.accounts
        .invoke_signed_vrf(&ctx.accounts.payer.to_account_info(), &ix)?;

    emit!(JuryVrfRequested {
        dispute: ctx.accounts.dispute.key(),
        jury_board: ctx.accounts.jury_board.key(),
    });
    Ok(())
}
