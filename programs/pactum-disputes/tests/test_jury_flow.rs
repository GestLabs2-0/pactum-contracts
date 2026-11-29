mod common;

use {
    anchor_lang::{
        prelude::{system_program, AccountMeta, Pubkey},
        solana_program::instruction::Instruction,
        InstructionData, ToAccountMetas,
    },
    common::{
        deserialize_account, dispute_pda, jury_board_pda, pool_leaf_pda, seed_agreement_with_vault,
        seed_client, seed_judge, seed_marketplace, seed_offer, seed_provider, send_ix, send_ixs,
        serialize_account, set_cu_limit_ix, setup_svm, vote_record_pda, warp_to_ts,
    },
    pactum_core::state::{DisputeMode as MarketDisputeMode, DisputeParty, Judge},
    pactum_disputes::{
        constants::{
            CPI_AUTHORITY_SEED, DISPUTE_SEED, JURY_BOARD_SEED, JURY_PANEL_SIZE, JURY_POOL_SEED,
            POOL_REGISTRY_SEED, ROUND_INITIAL,
        },
        state::{
            Dispute, DisputeMode, DisputeStatus, JuryBoard, JuryPool, PoolLeaf, PoolRegistry,
            VoteChoice, VoteRecord,
        },
        utils::compute_vote_commit_hash,
    },
    solana_account::Account,
    solana_keypair::Keypair,
    solana_signer::Signer,
};

fn read_zero_copy<T: bytemuck::Pod>(data: &[u8]) -> T {
    *bytemuck::from_bytes::<T>(&data[8..8 + core::mem::size_of::<T>()])
}

#[test]
fn sync_pool_leaf_select_jurors_lock_commit_and_reveal_flow() {
    let mut env = setup_svm(true);
    let client_kp = Keypair::new();
    let provider_kp = Keypair::new();
    let judges_kp: Vec<Keypair> = (0..5).map(|_| Keypair::new()).collect();
    env.svm.airdrop(&client_kp.pubkey(), 2_000_000_000).unwrap();
    for kp in &judges_kp {
        env.svm.airdrop(&kp.pubkey(), 1_000_000_000).unwrap();
    }

    let market = seed_marketplace(&mut env.svm, 1, MarketDisputeMode::DecentralizedJury);
    let client = seed_client(&mut env.svm, &market, &client_kp.pubkey());
    let provider = seed_provider(&mut env.svm, &market, &provider_kp.pubkey());
    let offer = seed_offer(&mut env.svm, &provider, 1);
    let (agreement, _) = seed_agreement_with_vault(
        &mut env.svm,
        &env.usdc_mint,
        &offer,
        &client,
        &provider,
        None,
        1,
        10_000_000,
        1_000_000,
        2_000_000,
        &client_kp.pubkey(),
    );

    let (registry_pda, _) = Pubkey::find_program_address(
        &[POOL_REGISTRY_SEED.as_bytes(), market.as_ref()],
        &pactum_disputes::id(),
    );
    let (pool0_pda, _) = Pubkey::find_program_address(
        &[
            JURY_POOL_SEED.as_bytes(),
            market.as_ref(),
            &0u16.to_le_bytes(),
        ],
        &pactum_disputes::id(),
    );

    send_ix(
        &mut env.svm,
        Instruction::new_with_bytes(
            pactum_disputes::id(),
            &pactum_disputes::instruction::InitPoolRegistry {}.data(),
            pactum_disputes::accounts::InitPoolRegistry {
                pool_registry: registry_pda,
                marketplace: market,
                payer: client_kp.pubkey(),
                system_program: system_program::id(),
            }
            .to_account_metas(None),
        ),
        &client_kp,
        &[&client_kp],
    )
    .unwrap();

    send_ix(
        &mut env.svm,
        Instruction::new_with_bytes(
            pactum_disputes::id(),
            &pactum_disputes::instruction::RegisterJuryPool { pool_id: 0 }.data(),
            pactum_disputes::accounts::RegisterJuryPool {
                pool_registry: registry_pda,
                jury_pool: pool0_pda,
                prev_jury_pool: None,
                marketplace: market,
                payer: client_kp.pubkey(),
                system_program: system_program::id(),
            }
            .to_account_metas(None),
        ),
        &client_kp,
        &[&client_kp],
    )
    .unwrap();

    // Seed and sync 5 judges with active_disputes = 0.
    let mut judge_pdas = Vec::new();
    let mut leaf_pdas = Vec::new();
    for (idx, kp) in judges_kp.iter().enumerate() {
        let j_pda = seed_judge(
            &mut env.svm,
            &market,
            &kp.pubkey(),
            2_000_000,
            0,
            idx as u32,
        );
        let mut j_acc: Judge = deserialize_account(&env.svm, &j_pda);
        j_acc.active_disputes = 0;
        env.svm
            .set_account(
                j_pda,
                Account {
                    lamports: 1_000_000_000,
                    data: serialize_account(&j_acc),
                    owner: pactum_core::id(),
                    executable: false,
                    rent_epoch: 0,
                },
            )
            .unwrap();
        let l_pda = pool_leaf_pda(&market, 0, idx as u32);
        send_ix(
            &mut env.svm,
            Instruction::new_with_bytes(
                pactum_disputes::id(),
                &pactum_disputes::instruction::SyncPoolLeaf {
                    pool_id: 0,
                    leaf_index: idx as u32,
                }
                .data(),
                pactum_disputes::accounts::SyncPoolLeaf {
                    pool_registry: registry_pda,
                    jury_pool: pool0_pda,
                    pool_leaf: l_pda,
                    marketplace: market,
                    judge: j_pda,
                    authority: kp.pubkey(),
                    system_program: system_program::id(),
                }
                .to_account_metas(None),
            ),
            kp,
            &[kp],
        )
        .unwrap();
        judge_pdas.push(j_pda);
        leaf_pdas.push(l_pda);
    }

    let pool_state: JuryPool = read_zero_copy(&env.svm.get_account(&pool0_pda).unwrap().data);
    assert_eq!(pool_state.total_weight, 10_000_000);
    assert_eq!(pool_state.next_leaf, 5);
    let reg_state: PoolRegistry = read_zero_copy(&env.svm.get_account(&registry_pda).unwrap().data);
    assert_eq!(reg_state.total_weight, 10_000_000);

    // Seed VrfPending dispute + JuryBoard populated as if `fulfill_jury_vrf` ran.
    let dispute = dispute_pda(&agreement);
    let (_, d_bump) = Pubkey::find_program_address(
        &[DISPUTE_SEED.as_bytes(), agreement.as_ref()],
        &pactum_disputes::id(),
    );
    let d = Dispute {
        agreement,
        marketplace: market,
        client,
        provider,
        opened_by: DisputeParty::Client,
        mode: DisputeMode::DecentralizedJury,
        client_evidence: None,
        provider_evidence: None,
        status: DisputeStatus::VrfPending,
        outcome: None,
        is_reservation: false,
        created_at: 1_000,
        phase_started_at: 1_000,
        rent_payer: client_kp.pubkey(),
        bump: d_bump,
    };
    env.svm
        .set_account(
            dispute,
            Account {
                lamports: 1_000_000_000,
                data: serialize_account(&d),
                owner: pactum_disputes::id(),
                executable: false,
                rent_epoch: 0,
            },
        )
        .unwrap();

    let jury_board = jury_board_pda(&dispute);
    let (_, jb_bump) = Pubkey::find_program_address(
        &[JURY_BOARD_SEED.as_bytes(), dispute.as_ref()],
        &pactum_disputes::id(),
    );
    let jb = JuryBoard {
        dispute,
        pool_id: 0,
        selected_leaves: [0; JURY_PANEL_SIZE],
        frozen_stakes: [0; JURY_PANEL_SIZE],
        panel_size: 0,
        round: ROUND_INITIAL,
        runoff_choices: None,
        random_vrf: Some([42u8; 32]),
        fee_pool: 0,
        fee_vault: Pubkey::default(),
        consensus_count: 0,
        fee_claimed_mask: 0,
        settled_mask: 0,
        rent_payer: client_kp.pubkey(),
        bump: jb_bump,
    };
    env.svm
        .set_account(
            jury_board,
            Account {
                lamports: 1_000_000_000,
                data: serialize_account(&jb),
                owner: pactum_disputes::id(),
                executable: false,
                rent_epoch: 0,
            },
        )
        .unwrap();

    // 1. Select 5 unique jurors from JuryPool.
    send_ix(
        &mut env.svm,
        Instruction::new_with_bytes(
            pactum_disputes::id(),
            &pactum_disputes::instruction::SelectJurors {}.data(),
            pactum_disputes::accounts::SelectJurors {
                dispute,
                jury_board,
                jury_pool: pool0_pda,
            }
            .to_account_metas(None),
        ),
        &client_kp,
        &[&client_kp],
    )
    .unwrap();

    let jb_selected: JuryBoard = deserialize_account(&env.svm, &jury_board);
    assert_eq!(jb_selected.panel_size, 5);
    assert!(jb_selected.random_vrf.is_none());

    // 2. Lock selected jurors.
    let (cpi_authority, _) =
        Pubkey::find_program_address(&[CPI_AUTHORITY_SEED.as_bytes()], &pactum_disputes::id());
    let mut lock_metas = pactum_disputes::accounts::LockSelectedJurors {
        dispute,
        jury_board,
        global_config: env.global_config,
        cpi_authority,
        core_program: pactum_core::id(),
    }
    .to_account_metas(None);
    for &leaf_idx in &jb_selected.selected_leaves {
        let leaf_pda = leaf_pdas[leaf_idx as usize];
        let leaf_acc: PoolLeaf = deserialize_account(&env.svm, &leaf_pda);
        lock_metas.push(AccountMeta::new_readonly(leaf_pda, false));
        lock_metas.push(AccountMeta::new(leaf_acc.judge, false));
    }
    send_ixs(
        &mut env.svm,
        &[
            set_cu_limit_ix(600_000),
            Instruction::new_with_bytes(
                pactum_disputes::id(),
                &pactum_disputes::instruction::LockSelectedJurors {}.data(),
                lock_metas,
            ),
        ],
        &client_kp,
        &[&client_kp],
    )
    .unwrap();

    let d_voting: Dispute = deserialize_account(&env.svm, &dispute);
    assert_eq!(d_voting.status, DisputeStatus::Voting);

    let first_leaf = jb_selected.selected_leaves[0] as usize;
    let first_judge: Judge = deserialize_account(&env.svm, &judge_pdas[first_leaf]);
    assert_eq!(first_judge.active_disputes, 1);
    assert_eq!(first_judge.freezed_stake, 100_000); // 5% of 2_000_000

    // 3. Juror 0 commits vote within vote_window.
    let salt = [7u8; 32];
    let commit_hash = compute_vote_commit_hash(VoteChoice::ClientWins, &salt);
    let vr_pda = vote_record_pda(&dispute, ROUND_INITIAL, first_leaf as u32);
    let kp0 = &judges_kp[first_leaf];
    send_ix(
        &mut env.svm,
        Instruction::new_with_bytes(
            pactum_disputes::id(),
            &pactum_disputes::instruction::CommitVote {
                juror_index: 0,
                commit_hash,
            }
            .data(),
            pactum_disputes::accounts::CommitVote {
                dispute,
                jury_board,
                dispute_config: env.dispute_config,
                judge: judge_pdas[first_leaf],
                vote_record: vr_pda,
                authority: kp0.pubkey(),
                system_program: system_program::id(),
            }
            .to_account_metas(None),
        ),
        kp0,
        &[kp0],
    )
    .unwrap();

    // 4. Advance past vote_window into reveal_window; wrong salt rejected, valid reveal succeeds.
    warp_to_ts(&mut env.svm, d_voting.phase_started_at + 172_800);

    let bad_reveal = Instruction::new_with_bytes(
        pactum_disputes::id(),
        &pactum_disputes::instruction::RevealVote {
            juror_index: 0,
            choice: VoteChoice::ClientWins,
            salt: [9u8; 32],
        }
        .data(),
        pactum_disputes::accounts::RevealVote {
            dispute,
            jury_board,
            dispute_config: env.dispute_config,
            judge: judge_pdas[first_leaf],
            vote_record: vr_pda,
            authority: kp0.pubkey(),
        }
        .to_account_metas(None),
    );
    assert!(send_ix(&mut env.svm, bad_reveal, kp0, &[kp0]).is_err());

    send_ix(
        &mut env.svm,
        Instruction::new_with_bytes(
            pactum_disputes::id(),
            &pactum_disputes::instruction::RevealVote {
                juror_index: 0,
                choice: VoteChoice::ClientWins,
                salt,
            }
            .data(),
            pactum_disputes::accounts::RevealVote {
                dispute,
                jury_board,
                dispute_config: env.dispute_config,
                judge: judge_pdas[first_leaf],
                vote_record: vr_pda,
                authority: kp0.pubkey(),
            }
            .to_account_metas(None),
        ),
        kp0,
        &[kp0],
    )
    .unwrap();

    let vr_after: VoteRecord = deserialize_account(&env.svm, &vr_pda);
    assert!(vr_after.has_revealed);
    assert_eq!(vr_after.revealed_choice, Some(VoteChoice::ClientWins));
}
