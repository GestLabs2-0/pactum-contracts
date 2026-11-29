# Pactum Disputes — Pending Tasks

## Refactorings

- [ ] **Shrink `leaf_index` from `u32` to `u16`**
  - **Why:** Each `JuryPool` has `POOL_CAPACITY = 512`, so `u16` (`0..=65_535`) is sufficient and saves 2–10 bytes across accounts (`Judge`, `VoteRecord`, `JuryPool`, `JuryBoard`).
  - **Affected locations:**
    - `pactum-core`: `Judge.leaf_index` (`programs/pactum-core/src/state/roles.rs`), `cpi_update_judge_stake` signature
    - `pactum-treasury`: `stake_judge` / `unstake_judge` / `cpi_slash_stake` forwarding `leaf_index`
    - `pactum-disputes`: `JuryPool.next_leaf` / `vacant_count` (`state/jury_pool.rs`), `JuryBoard.selected_leaves` (`state/jury_board.rs`), `VoteRecord.leaf_index` (`state/vote_record.rs`), and PDA seeds for `PoolLeaf` (`[POOL_LEAF_SEED, marketplace, pool_id, leaf_index]`) and `VoteRecord` (`[VOTE_RECORD_SEED, dispute, round, leaf_index]`)
    - **Post-change:** update LiteSVM tests and regenerate `@GestLabs2-0/pactum-*` Codama SDKs

## Completed Instructions (`pactum-disputes`)

- [x] `sync_pool_leaf` — initialize `PoolLeaf` and propagate stake weight delta to `JuryPool` and `PoolRegistry` Fenwick trees
- [x] `request_jury_vrf` — accept `caller_seed: [u8; 32]` and invoke Ephemeral VRF request
- [x] `fulfill_jury_vrf` — select `pool_id` from `PoolRegistry` and persist `random_vrf` in `JuryBoard`
- [x] `select_jurors` — derive 5 unique `selected_leaves` from `JuryPool` using `JuryBoard.random_vrf`
- [x] `lock_selected_jurors` — freeze selected `Judge` stakes via CPI and transition dispute to `Voting`
- [x] `commit_vote` & `reveal_vote` — commit-reveal voting within `vote_window_secs` / `reveal_window_secs`
