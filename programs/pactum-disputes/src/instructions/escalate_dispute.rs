use anchor_lang::prelude::*;
use pactum_core::{
    constants::{CLIENT_SEED, PROVIDER_SEED},
    state::{Client, Provider},
};

use crate::{
    constants::{DISPUTE_CONFIG_SEED, DISPUTE_SEED},
    error::PactumDisputesError,
    events::DisputeEscalated,
    state::{Dispute, DisputeConfig, DisputeMode, DisputeStatus},
};

#[derive(Accounts)]
pub struct EscalateDispute<'info> {
    #[account(
        mut,
        seeds = [DISPUTE_SEED.as_bytes(), dispute.agreement.as_ref()],
        bump = dispute.bump,
        constraint = dispute.status == DisputeStatus::OpenP2P @ PactumDisputesError::InvalidDisputeStatus,
    )]
    pub dispute: Box<Account<'info, Dispute>>,

    #[account(
        seeds = [DISPUTE_CONFIG_SEED.as_bytes()],
        bump = dispute_config.bump,
        constraint = dispute_config.is_initialized @ PactumDisputesError::ConfigNotInitialized,
    )]
    pub dispute_config: Box<Account<'info, DisputeConfig>>,

    #[account(
        seeds = [CLIENT_SEED.as_bytes(), dispute.marketplace.as_ref(), client.authority.as_ref()],
        bump = client.bump,
        seeds::program = pactum_core::ID,
        constraint = client.key() == dispute.client @ PactumDisputesError::InvalidPartyAccount,
    )]
    pub client: Box<Account<'info, Client>>,

    #[account(
        seeds = [PROVIDER_SEED.as_bytes(), dispute.marketplace.as_ref(), provider.authority.as_ref()],
        bump = provider.bump,
        seeds::program = pactum_core::ID,
        constraint = provider.key() == dispute.provider @ PactumDisputesError::InvalidPartyAccount,
    )]
    pub provider: Box<Account<'info, Provider>>,

    pub signer: Signer<'info>,
    pub counterparty_signer: Option<Signer<'info>>,
}

pub fn handler_escalate_dispute(ctx: Context<EscalateDispute>) -> Result<()> {
    let dispute = &mut ctx.accounts.dispute;
    let signer_key = ctx.accounts.signer.key();
    let client_auth = ctx.accounts.client.authority;
    let provider_auth = ctx.accounts.provider.authority;

    let is_bilateral = if signer_key == client_auth {
        ctx.accounts
            .counterparty_signer
            .as_ref()
            .is_some_and(|s| s.key() == provider_auth)
    } else if signer_key == provider_auth {
        ctx.accounts
            .counterparty_signer
            .as_ref()
            .is_some_and(|s| s.key() == client_auth)
    } else {
        return err!(PactumDisputesError::Unauthorized);
    };

    let now = Clock::get()?.unix_timestamp;
    if !is_bilateral {
        let min_escalate_ts = dispute
            .phase_started_at
            .checked_add(ctx.accounts.dispute_config.p2p_window_secs)
            .ok_or(PactumDisputesError::MathOverflow)?;
        require!(
            now >= min_escalate_ts,
            PactumDisputesError::P2pWindowNotElapsed
        );
    }

    dispute.status = match dispute.mode {
        DisputeMode::Integrator => DisputeStatus::PendingIntegrator,
        DisputeMode::DecentralizedJury => DisputeStatus::VrfPending,
    };
    dispute.phase_started_at = now;

    emit!(DisputeEscalated {
        dispute: dispute.key(),
        agreement: dispute.agreement,
        mode: dispute.mode,
    });
    Ok(())
}
