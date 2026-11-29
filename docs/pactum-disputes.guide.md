# Pactum Disputes — End-to-End Flow Guide

`pactum-disputes` (`4W4YXjnDxL3XThzPSimX629hrp2BLDpGH2DcFqRhrfne`) handles dispute negotiation, two-level weighted jury sortition (`PoolRegistry` + `JuryPool` Fenwick trees), Ephemeral VRF selection, commit-reveal voting, fee/slash settlement, and integrator resolution/fallback.

## End-to-End Flow

```mermaid
flowchart TD
    A["open_dispute (P2PNegotiation)"] --> B["link_evidence"]
    A --> C["solve_p2p_agreement (Resolved)"]
    A --> D["escalate_dispute"]
    D -->|IntegratorOnly| E["PendingIntegrator"]
    D -->|DecentralizedJury or Hybrid| F["VrfPending"]
    E --> G["resolve_by_integrator (fee_payout = 0)"]
    F -->|Hybrid fallback| G
    F --> H["request_jury_vrf (VRF CPI)"]
    H --> I["fulfill_jury_vrf (selects pool_id, stores random_vrf)"]
    I --> J["select_jurors (5 unique leaves from JuryPool)"]
    J --> K["lock_selected_jurors (freeze 5% stake + active_disputes += 1 -> Voting)"]
    K --> L["commit_vote (within vote_window_secs)"]
    L --> M["reveal_vote (within reveal_window_secs)"]
    M --> N["tally_or_trigger_runoff"]
    N -->|Tie in Round 1| K2["Round 2 Runoff (Voting)"]
    K2 --> L
    N -->|0 reveals| F
    N -->|Verdict reached| O["Resolved (escrow settled, fee_pool funded)"]
    O --> P["settle_jury_board (unfreeze consensus, slash outliers to fee_vault)"]
    F -->|After JuryNoQuorum| P
    P -->|All panel settled| Q["claim_jury_fee (consensus jurors split fee_pool)"]
    Q --> R["close_dispute"]
```

## 1. Jury Pool Setup (Two-Level Fenwick Tree)

| Instruction | Accounts / Seeds | Behavior |
| --- | --- | --- |
| `init_pool_registry` | `pool_registry` (`["pool_registry", marketplace]`), `marketplace` | Creates the master `zero_copy` Fenwick tree (`POOL_REGISTRY_CAPACITY = 1024` pools, ~8.2 KB). |
| `register_jury_pool(pool_id)` | `pool_registry`, `jury_pool` (`["jury_pool", marketplace, pool_id]`), `prev_jury_pool` | Registers pool `pool_id` sequentially (`POOL_CAPACITY = 512` leaves, ~4.1 KB). Requires `prev_jury_pool` to be full when `pool_id > 0`. |
| `sync_pool_leaf(pool_id, leaf_index)` | `pool_registry`, `jury_pool`, `pool_leaf` (`["pool_leaf", marketplace, pool_id, leaf_index]`), `judge` | Anchors `PoolLeaf` and propagates the judge's active stake (`0` if banned/inactive) into both `JuryPool` and `PoolRegistry`. |

## 2. Dispute Lifecycle & Routing

1. **Open & P2P:** `open_dispute` freezes the `Agreement` or `DateRangeAgreement` via `pactum-escrow` CPI (`DisputeStatus::P2PNegotiation`). Either party can call `link_evidence` or settle mutually via `solve_p2p_agreement` (refunds bonds and any `jury_fee`).
2. **Escalation (`escalate_dispute`):**
   - Requires the counterparty's acceptance or elapsed `p2p_window_secs`.
   - `IntegratorOnly` → `PendingIntegrator` (`jury_fee` is `0` at escrow creation; integrators are paid via `integrator_fee_bps`).
   - `DecentralizedJury` or `Hybrid` → `VrfPending` (always routes to the decentralized jury first).
3. **Integrator Resolution (`resolve_by_integrator`):**
   - Settles `PendingIntegrator` disputes and `VrfPending` disputes in `Hybrid` marketplaces when the jury cannot form.
   - Always passes `fee_payout = 0` so any deposited `jury_fee` in `Hybrid` is refunded to `client` and `provider`.

## 3. Decentralized Jury Selection & Voting

1. **`request_jury_vrf(caller_seed)`:** Initializes `JuryBoard` (`["jury_board", dispute]`) if needed and calls `ephemeral-vrf-sdk` (`create_request_randomness_ix_const` + `invoke_signed_vrf`) targeting `fulfill_jury_vrf`.
2. **`fulfill_jury_vrf(randomness)`:** `#[vrf_callback]` picks `pool_id` proportionally from `PoolRegistry` and stores `random_vrf` on `JuryBoard`.
3. **`select_jurors`:** Permissionless; reads `JuryBoard.random_vrf`, derives 5 unique `selected_leaves` from `JuryPool` via `sha256(randomness || nonce)`, and consumes `random_vrf` (`None`).
4. **`lock_selected_jurors`:** Permissionless; verifies `PoolLeaf` + `Judge` pairs in `remaining_accounts`, freezes `5%` (`DEFAULT_JURY_SLASH_BPS = 500`) of each judge's stake and increments `active_disputes` via `pactum-core` CPI, then transitions `Dispute` to `Voting`.
5. **`commit_vote(juror_index, commit_hash)`:** Within `vote_window_secs`, creates `VoteRecord` (`["vote_record", dispute, round, leaf_index]`) with `sha256([choice] || salt)`.
6. **`reveal_vote(juror_index, choice, salt)`:** Within `[vote_end, vote_end + reveal_window_secs]`, verifies the commitment hash and sets `has_revealed = true`.

## 4. Tally, Slashing, Fee Claims & Closing

1. **`tally_or_trigger_runoff`:**
   - **Zero reveals (`revealed_total == 0`):** Emits `JuryNoQuorum`, leaves escrow untouched, sets `jury_board.fee_vault`, and returns `Dispute` to `VrfPending` (allowing panel slashing + re-selection or `Hybrid` integrator fallback).
   - **Round 1 tie:** Advances `jury_board.round = 2` and restricts `runoff_choices` to the top 2 options.
   - **Verdict reached:** Settles `pactum-escrow` via CPI, transfers `fee_payout` to `fee_destination` (owned by `cpi_authority`), stores `fee_pool`, `fee_vault`, and `consensus_count` on `JuryBoard`, records outcome in `pactum-core`, and marks `DisputeStatus::Resolved`.
2. **`settle_jury_board(juror_indices)`:** Accepts `Resolved` or `VrfPending` (after `JuryNoQuorum`). Updates `cases_voted` / `cases_in_consensus`, unfreezes consensus jurors, and slashes outliers (or absent jurors) via `pactum-treasury` `cpi_slash_stake` into `fee_vault`, adding slashed USDC to `jury_board.fee_pool`.
3. **`claim_jury_fee(juror_index)`:** Requires all panel jurors settled (`settled_mask == (1 << panel_size) - 1`). Pays `fee_pool / consensus_count` (plus integer remainder to the last claimer) from `fee_vault` to the consensus `Judge`, guarded by `fee_claimed_mask`.
4. **`close_dispute`:** Closes `Dispute`, `JuryBoard`, and `VoteRecord` accounts to their respective `rent_payer` addresses.
