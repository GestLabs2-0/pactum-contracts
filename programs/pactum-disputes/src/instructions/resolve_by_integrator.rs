use anchor_lang::prelude::*;
use pactum_config::{GlobalConfig, GLOBAL_CONFIG_SEED};
use pactum_core::{
    constants::{CLIENT_SEED, INTEGRATOR_SEED, MARKETPLACE_SEED, PROVIDER_SEED},
    program::PactumCore,
    state::{Client, DisputeMode as MarketDisputeMode, IntegratorProfile, Marketplace, Provider},
};
use pactum_escrow::{
    program::PactumEscrow,
    state::{Agreement, DateRangeAgreement},
    SettleDisputedParams,
};

use crate::{
    constants::{CPI_AUTHORITY_SEED, DISPUTE_CONFIG_SEED, DISPUTE_SEED},
    error::PactumDisputesError,
    events::DisputeResolvedByIntegrator,
    state::{Dispute, DisputeConfig, DisputeOutcome, DisputeStatus},
    utils::{
        compute_verdict_payouts, extract_agreement_snapshot, invoke_record_dispute_result,
        invoke_settle_disputed_agreement, outcome_to_winner,
    },
};

#[derive(Accounts)]
pub struct ResolveByIntegrator<'info> {
    #[account(
        mut,
        seeds = [DISPUTE_SEED.as_bytes(), dispute.agreement.as_ref()],
        bump = dispute.bump,
    )]
    pub dispute: Box<Account<'info, Dispute>>,

    #[account(
        seeds = [DISPUTE_CONFIG_SEED.as_bytes()],
        bump = dispute_config.bump,
        constraint = dispute_config.is_initialized @ PactumDisputesError::ConfigNotInitialized,
    )]
    pub dispute_config: Box<Account<'info, DisputeConfig>>,

    #[account(
        seeds = [MARKETPLACE_SEED.as_bytes(), marketplace.market_id.to_le_bytes().as_ref()],
        bump = marketplace.bump,
        seeds::program = pactum_core::ID,
        constraint = marketplace.key() == dispute.marketplace @ PactumDisputesError::InvalidPartyAccount,
    )]
    pub marketplace: Box<Account<'info, Marketplace>>,

    #[account(
        seeds = [INTEGRATOR_SEED.as_bytes(), dispute.marketplace.as_ref(), integrator_authority.key().as_ref()],
        bump = integrator_profile.bump,
        seeds::program = pactum_core::ID,
        constraint = integrator_profile.is_active && !integrator_profile.is_banned @ PactumDisputesError::InvalidIntegrator,
    )]
    pub integrator_profile: Box<Account<'info, IntegratorProfile>>,

    pub integrator_authority: Signer<'info>,

    #[account(
        mut,
        seeds = [CLIENT_SEED.as_bytes(), dispute.marketplace.as_ref(), client.authority.as_ref()],
        bump = client.bump,
        seeds::program = pactum_core::ID,
        constraint = client.key() == dispute.client @ PactumDisputesError::InvalidPartyAccount,
    )]
    pub client: Box<Account<'info, Client>>,

    #[account(
        mut,
        seeds = [PROVIDER_SEED.as_bytes(), dispute.marketplace.as_ref(), provider.authority.as_ref()],
        bump = provider.bump,
        seeds::program = pactum_core::ID,
        constraint = provider.key() == dispute.provider @ PactumDisputesError::InvalidPartyAccount,
    )]
    pub provider: Box<Account<'info, Provider>>,

    #[account(mut)]
    pub agreement: Option<Box<Account<'info, Agreement>>>,

    #[account(mut)]
    pub reservation: Option<Box<Account<'info, DateRangeAgreement>>>,

    /// CHECK: Verified by `pactum-escrow` `cpi_settle_disputed_agreement`.
    #[account(mut)]
    pub escrow_vault: UncheckedAccount<'info>,

    /// CHECK: Verified by `pactum-escrow` `cpi_settle_disputed_agreement`.
    #[account(mut)]
    pub client_token_account: UncheckedAccount<'info>,

    /// CHECK: Verified by `pactum-escrow` `cpi_settle_disputed_agreement`.
    #[account(mut)]
    pub provider_token_account: UncheckedAccount<'info>,

    /// CHECK: Verified by `pactum-escrow`.
    #[account(mut)]
    pub platform_vault: UncheckedAccount<'info>,

    /// CHECK: Verified by `pactum-escrow`.
    pub usdc_mint: UncheckedAccount<'info>,

    /// CHECK: Verified in `pactum-escrow` against `agreement.rent_payer`.
    #[account(mut)]
    pub rent_payer: UncheckedAccount<'info>,

    /// CHECK: Verified by `pactum-escrow`.
    pub escrow_config: UncheckedAccount<'info>,

    #[account(
        seeds = [GLOBAL_CONFIG_SEED.as_bytes()],
        bump = global_config.bump,
        seeds::program = pactum_config::ID,
    )]
    pub global_config: Box<Account<'info, GlobalConfig>>,

    /// CHECK: Disputes CPI authority PDA.
    #[account(seeds = [CPI_AUTHORITY_SEED.as_bytes()], bump)]
    pub cpi_authority: UncheckedAccount<'info>,

    /// CHECK: Escrow CPI authority PDA forwarded to `pactum-escrow`.
    pub escrow_cpi_authority: UncheckedAccount<'info>,

    pub escrow_program: Program<'info, PactumEscrow>,
    pub core_program: Program<'info, PactumCore>,
    /// CHECK: SPL Token program forwarded to `pactum-escrow`.
    pub token_program: UncheckedAccount<'info>,
}

pub fn handler_resolve_by_integrator(
    ctx: Context<ResolveByIntegrator>,
    outcome: DisputeOutcome,
) -> Result<()> {
    require!(
        outcome != DisputeOutcome::P2PAgreement,
        PactumDisputesError::InvalidDisputeStatus
    );

    let can_resolve = match ctx.accounts.dispute.status {
        DisputeStatus::PendingIntegrator => true,
        DisputeStatus::VrfPending => {
            ctx.accounts.marketplace.dispute_mode == MarketDisputeMode::Hybrid
        }
        _ => false,
    };
    require!(can_resolve, PactumDisputesError::InvalidDisputeStatus);

    let snapshot = extract_agreement_snapshot(
        &ctx.accounts.agreement,
        &ctx.accounts.reservation,
        ctx.accounts.dispute.marketplace,
    )?;
    require_keys_eq!(
        snapshot.key,
        ctx.accounts.dispute.agreement,
        PactumDisputesError::InvalidAgreementTarget
    );

    let expected_integrator = snapshot
        .integrator
        .ok_or(PactumDisputesError::InvalidIntegrator)?;
    require!(
        ctx.accounts.integrator_profile.key() == expected_integrator
            || ctx.accounts.integrator_authority.key() == expected_integrator,
        PactumDisputesError::InvalidIntegrator
    );

    let (client_payout, provider_payout, fee_payout, mark_completed) = compute_verdict_payouts(
        &snapshot,
        &ctx.accounts.dispute,
        &ctx.accounts.dispute_config,
        outcome,
        0,
    )?;

    invoke_settle_disputed_agreement(
        &ctx.accounts.escrow_program,
        &ctx.accounts.escrow_config.to_account_info(),
        &ctx.accounts.global_config.to_account_info(),
        &ctx.accounts.cpi_authority.to_account_info(),
        ctx.bumps.cpi_authority,
        &ctx.accounts.client.to_account_info(),
        &ctx.accounts.provider.to_account_info(),
        ctx.accounts.agreement.as_ref().map(|a| a.to_account_info()),
        ctx.accounts
            .reservation
            .as_ref()
            .map(|r| r.to_account_info()),
        &ctx.accounts.escrow_vault.to_account_info(),
        &ctx.accounts.client_token_account.to_account_info(),
        &ctx.accounts.provider_token_account.to_account_info(),
        &ctx.accounts.platform_vault.to_account_info(),
        None,
        &ctx.accounts.usdc_mint.to_account_info(),
        &ctx.accounts.rent_payer.to_account_info(),
        &ctx.accounts.escrow_cpi_authority.to_account_info(),
        &ctx.accounts.core_program.to_account_info(),
        &ctx.accounts.token_program.to_account_info(),
        SettleDisputedParams {
            restore_previous_status: false,
            client_payout,
            provider_payout,
            fee_payout,
            mark_completed,
        },
    )?;

    invoke_record_dispute_result(
        &ctx.accounts.core_program,
        &ctx.accounts.client.to_account_info(),
        &ctx.accounts.provider.to_account_info(),
        &ctx.accounts.global_config.to_account_info(),
        &ctx.accounts.cpi_authority.to_account_info(),
        ctx.bumps.cpi_authority,
        outcome_to_winner(outcome),
    )?;

    let dispute = &mut ctx.accounts.dispute;
    dispute.status = DisputeStatus::Resolved;
    dispute.outcome = Some(outcome);

    emit!(DisputeResolvedByIntegrator {
        dispute: dispute.key(),
        agreement: dispute.agreement,
        integrator: ctx.accounts.integrator_authority.key(),
        outcome,
    });
    Ok(())
}
