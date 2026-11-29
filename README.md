# Pactum Contracts

On-chain escrow, marketplace, and dispute-resolution protocol on Solana built with Anchor. Pactum coordinates five cooperative programs via CPI (Cross-Program Invocation) using USDC for payments, bonds, judge stakes, and fees.

> **Status:** active development. See [docs/README.md](./docs/README.md) for detailed architecture notes and program guides.

## Architecture Overview

| Program | ID (devnet) | Responsibility |
| --- | --- | --- |
| [`pactum-config`](#pactum-config) | `9ESE5Ztpr8zWbLyXCyiB5QqcjxHghotT8zqJxD2S3zaT` | Global configuration, platform fee vault, and CPI allowlist |
| [`pactum-core`](#pactum-core) | `2u1JrVasLvuGR5s3n84p5yaitHU2PGa8VjWZ7P2Eescm` | Marketplaces, offers, participant profiles (`Client`, `Provider`, `Judge`, `Integrator`), SAS identity, and reputation |
| [`pactum-escrow`](#pactum-escrow) | `68ipZiXiUhsaSYSqEM3619vXgKy5CqFmNE6rYzxrXu6a` | Milestone agreements, date-range reservations, USDC escrow, bonds, and settlement |
| [`pactum-disputes`](#pactum-disputes) | `8vgDvWkdqhpGBPAczpmZ3DJahVgNN36soRnyw6MbfMCJ` | P2P negotiation, VRF decentralized jury commit-reveal voting, and integrator fallback resolution |
| [`pactum-treasury`](#pactum-treasury) | `HV16vUTaZ78bJP1CyH5KDWyx8NqS1MYSGdPkRsMcnSuY` | Continuous `Judge` USDC staking and CPI slashing |

## Requirements

| Tool | Version | Notes |
| --- | --- | --- |
| [Rust](https://rustup.rs/) | `1.94.0` | Pinned in `rust-toolchain.toml` (`rustfmt` + `clippy`) |
| [Solana CLI](https://docs.anza.xyz/cli/) | `3.0.2` | Required by Anchor for SBF builds |
| [Anchor](https://www.anchor-lang.com/) | `1.0.2` | |
| [Node.js](https://nodejs.org/) | `24` | Pinned in `.nvmrc` for TypeScript SDKs and CLI tools |
| [pnpm](https://pnpm.io/) | `10.33.0` | Pinned via `packageManager` in `package.json` |

## Quick Start

### 1. Rust & Solana setup

```bash
rustup toolchain install 1.94.0
rustup default 1.94.0
```

### 2. Build programs and IDLs

Build a specific program (or all five `pactum_*` programs):

```bash
NO_DNA=1 anchor build -p pactum_core --ignore-keys
NO_DNA=1 anchor build -p pactum_treasury --ignore-keys
NO_DNA=1 anchor build -p pactum_escrow --ignore-keys
NO_DNA=1 anchor build -p pactum_disputes --ignore-keys
NO_DNA=1 anchor build -p pactum_config --ignore-keys
```

Outputs:
- `target/deploy/*.so` — compiled Solana SBF binaries
- `target/idl/*.json` — Anchor IDLs consumed by the TypeScript SDK generator

### 3. Run tests and checks

All programs are tested with **LiteSVM** integration tests:

```bash
cargo +nightly fmt --all -- --check
cargo deny check advisories
cargo clippy --all-targets --tests -- -Dwarnings
cargo test --all-targets
```

To test a single crate:

```bash
cargo test -p pactum-disputes --all-targets
```

### 4. TypeScript SDKs & initialization CLI

The `packages/` workspace contains five generated Codama TypeScript clients (`@GestLabs2-0/pactum-*`, `v1.0.0`):

```bash
pnpm install
(cd tools/codama && pnpm generate)      # Regenerate packages/ from target/idl/*.json
pnpm --filter "@GestLabs2-0/*" build    # Build ESM, CJS, and .d.ts bundles
pnpm --filter initialize-contracts build
```

See [tools/README.md](./tools/README.md) and [tools/initializeContracts/README.md](./tools/initializeContracts/README.md) for cluster initialization usage.

## Program Summaries

### `pactum-config`

Single source of truth for protocol-wide parameters stored in `GlobalConfig`: `authority`, `fee_bps`, `usdc_mint`, `platform_vault`, and the CPI program allowlist (`core_program`, `escrow_program`, `treasury_program`, `disputes_program`).

### `pactum-core`

Registry, marketplace, and reputation layer:
- **Marketplaces & Offers:** `create_marketplace`, `update_marketplace`, `create_offer`, `update_offer`, `close_offer`. Marketplaces configure `DisputeMode` (`DecentralizedJury`, `IntegratorOnly`, `Hybrid`) and `IntegratorPolicy` (`Permissionless` or `KycedAllowlist`).
- **Roles:** `Client`, `Provider`, `Judge`, and `Integrator` profiles, with SAS (Solana Attestation Service) identity linking/unlinking and local bans.
- **CPI endpoints:** active dispute counters, stake updates, judge vote consensus metrics, agreement outcomes, integrator fallback stats, and counterparty review scores.

### `pactum-escrow`

Holds USDC principal, party bonds, and jury fees across two agreement flows:
- **Milestone agreements:** `create_fixed_agreement`, `propose_agreement`, `provider_accept_agreement`, `fund_agreement`, `submit_milestone`, `approve_milestone`, `claim_milestone`, `cancel_agreement`, `expire_agreement`.
- **Date-range reservations:** `create_reservation` / `create_reservation_cross_year` with per-month occupancy bitmasks (`BookingDays`), `provider_accept_reservation`, `reservation_starts`, `reservation_completes`, `release_reservation_funds`, and cancellation/rejection/expiration handlers.
- **Dispute fees:** `jury_fee` is waived (`0`) in `DisputeMode::IntegratorOnly` marketplaces; integrators are compensated via `integrator_fee_bps` on the agreement price.
- **CPI endpoints:** `cpi_freeze_agreement` and `cpi_settle_disputed_agreement` invoked exclusively by `pactum-disputes`.

### `pactum-disputes`

Manages dispute resolution without an on-chain arbiter role:
- **P2P negotiation:** `open_dispute`, `link_evidence`, and `solve_p2p_agreement` during the P2P window.
- **Routing on escalation (`escalate_dispute`):**
  - `DisputeMode::IntegratorOnly` → `PendingIntegrator`
  - `DisputeMode::DecentralizedJury` → `VrfPending`
  - `DisputeMode::Hybrid` → `VrfPending` (always attempts the decentralized jury first)
- **Jury pools:** `init_pool_registry`, `register_jury_pool`, and `sync_pool_leaf` maintain two-level Fenwick trees (`PoolRegistry` + `JuryPool`) for O(log N) stake-weighted sortition.
- **Decentralized jury flow:** `request_jury_vrf` → `fulfill_jury_vrf` (pool selection) → `select_jurors` (5 unique leaves) → `lock_selected_jurors` (stake freeze) → `commit_vote` / `reveal_vote` → `tally_or_trigger_runoff` (with Round 2 tie-breaker or `JuryNoQuorum` reset to `VrfPending`) → `settle_jury_board` (slashes outliers into `fee_vault` + `fee_pool`) → `claim_jury_fee` → `close_dispute`. See [docs/pactum-disputes.guide.md](./docs/pactum-disputes.guide.md).
- **Integrator resolution (`resolve_by_integrator`):** settles `PendingIntegrator` disputes and serves as fallback for `VrfPending` disputes in `Hybrid` marketplaces if a jury cannot form, settling with `fee_payout = 0` so any deposited `jury_fee` is refunded to the parties.

### `pactum-treasury`

Manages continuous USDC `Judge` staking vaults per marketplace (`stake_judge`, `unstake_judge`) and executes `cpi_slash_stake` for outlier jurors via `pactum-disputes`.
