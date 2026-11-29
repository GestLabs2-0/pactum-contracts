mod common;

use {
    anchor_lang::{
        prelude::{AccountMeta, Pubkey},
        solana_program::instruction::Instruction,
        InstructionData, ToAccountMetas,
    },
    common::{
        deserialize_account, judge_vault_pda, seed_judge, seed_marketplace, seed_treasury_vault,
        send_ixs, serialize_account, set_cu_limit_ix, setup_svm, token_account_amount,
        vote_record_pda,
    },
    pactum_core::state::{DisputeMode as MarketDisputeMode, DisputeParty, Judge},
    pactum_disputes::{
        constants::{
            CPI_AUTHORITY_SEED, DISPUTE_SEED, JURY_BOARD_SEED, ROUND_INITIAL, VOTE_RECORD_SEED,
        },
        state::{
            Dispute, DisputeMode, DisputeOutcome, DisputeStatus, JuryBoard, VoteChoice, VoteRecord,
        },
    },
    pactum_treasury::constants::{CPI_AUTHORITY_SEED as TREASURY_CPI_SEED, JUDGE_VAULT_SEED},
    solana_account::Account,
    solana_keypair::Keypair,
    solana_signer::Signer,
};

#[test]
fn settle_jury_board_unfreezes_consensus_and_slashes_outlier() {
    let mut env = setup_svm(true);
    let j1_kp = Keypair::new();
    let j2_kp = Keypair::new();
    let j3_kp = Keypair::new();

    let market = seed_marketplace(&mut env.svm, 1, MarketDisputeMode::DecentralizedJury);
    let j1 = seed_judge(&mut env.svm, &market, &j1_kp.pubkey(), 10_000_000, 0, 1);
    let j2 = seed_judge(&mut env.svm, &market, &j2_kp.pubkey(), 10_000_000, 0, 2);
    let j3 = seed_judge(&mut env.svm, &market, &j3_kp.pubkey(), 10_000_000, 0, 3);

    // Pre-freeze 500_000 on each judge as would happen when the panel is locked.
    for j in [j1, j2, j3] {
        let mut judge: Judge = deserialize_account(&env.svm, &j);
        judge.freezed_stake = 500_000;
        env.svm
            .set_account(
                j,
                Account {
                    lamports: 1_000_000_000,
                    data: serialize_account(&judge),
                    owner: pactum_core::id(),
                    executable: false,
                    rent_epoch: 0,
                },
            )
            .unwrap();
    }

    seed_treasury_vault(
        &mut env.svm,
        JUDGE_VAULT_SEED,
        &market,
        &env.usdc_mint,
        30_000_000,
    );

    let agreement = Pubkey::new_unique();
    let (dispute, bump) = Pubkey::find_program_address(
        &[DISPUTE_SEED.as_bytes(), agreement.as_ref()],
        &pactum_disputes::id(),
    );
    let d = Dispute {
        agreement,
        marketplace: market,
        client: Pubkey::new_unique(),
        provider: Pubkey::new_unique(),
        opened_by: DisputeParty::Client,
        mode: DisputeMode::DecentralizedJury,
        client_evidence: None,
        provider_evidence: None,
        status: DisputeStatus::Resolved,
        outcome: Some(DisputeOutcome::ClientWins),
        is_reservation: false,
        created_at: 100,
        phase_started_at: 100,
        rent_payer: env.authority.pubkey(),
        bump,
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

    let (cpi_authority, _) =
        Pubkey::find_program_address(&[CPI_AUTHORITY_SEED.as_bytes()], &pactum_disputes::id());
    let fee_vault =
        common::create_token_account(&mut env.svm, &env.usdc_mint, &cpi_authority, 2_000_000);

    let (jury_board, jb_bump) = Pubkey::find_program_address(
        &[JURY_BOARD_SEED.as_bytes(), dispute.as_ref()],
        &pactum_disputes::id(),
    );
    let jb = JuryBoard {
        dispute,
        pool_id: 0,
        selected_leaves: [1, 2, 3, 0, 0],
        frozen_stakes: [500_000, 500_000, 500_000, 0, 0],
        panel_size: 3,
        round: ROUND_INITIAL,
        runoff_choices: None,
        random_vrf: None,
        fee_pool: 2_000_000,
        fee_vault,
        consensus_count: 2,
        fee_claimed_mask: 0,
        settled_mask: 0,
        rent_payer: env.authority.pubkey(),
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

    let seed_vr = |svm: &mut litesvm::LiteSVM, leaf: u32, choice: VoteChoice| {
        let pda = vote_record_pda(&dispute, 1, leaf);
        let vr_bump = Pubkey::find_program_address(
            &[
                VOTE_RECORD_SEED.as_bytes(),
                dispute.as_ref(),
                &[1],
                &leaf.to_le_bytes(),
            ],
            &pactum_disputes::id(),
        )
        .1;
        let vr = VoteRecord {
            dispute,
            round: 1,
            leaf_index: leaf,
            commit_hash: [1u8; 32],
            revealed_choice: Some(choice),
            has_revealed: true,
            rent_payer: env.authority.pubkey(),
            bump: vr_bump,
        };
        svm.set_account(
            pda,
            Account {
                lamports: 1_000_000_000,
                data: serialize_account(&vr),
                owner: pactum_disputes::id(),
                executable: false,
                rent_epoch: 0,
            },
        )
        .unwrap();
        pda
    };

    let vr1 = seed_vr(&mut env.svm, 1, VoteChoice::ClientWins);
    let vr2 = seed_vr(&mut env.svm, 2, VoteChoice::ClientWins);
    let vr3 = seed_vr(&mut env.svm, 3, VoteChoice::ProviderWins);

    let (treasury_cpi_authority, _) =
        Pubkey::find_program_address(&[TREASURY_CPI_SEED.as_bytes()], &pactum_treasury::id());

    let mut metas = pactum_disputes::accounts::SettleJuryBoard {
        dispute,
        jury_board,
        marketplace: market,
        judge_stake_vault: judge_vault_pda(&market),
        fee_vault,
        usdc_mint: env.usdc_mint,
        treasury_config: env.treasury_config,
        global_config: env.global_config,
        cpi_authority,
        treasury_cpi_authority,
        treasury_program: pactum_treasury::id(),
        core_program: pactum_core::id(),
        token_program: common::TOKEN_PROGRAM_ID,
    }
    .to_account_metas(None);

    for (j, vr) in [(j1, vr1), (j2, vr2), (j3, vr3)] {
        metas.push(AccountMeta::new(j, false));
        metas.push(AccountMeta::new_readonly(vr, false));
    }

    let ix = Instruction::new_with_bytes(
        pactum_disputes::id(),
        &pactum_disputes::instruction::SettleJuryBoard {
            juror_indices: vec![0, 1, 2],
        }
        .data(),
        metas.clone(),
    );
    send_ixs(
        &mut env.svm,
        &[set_cu_limit_ix(600_000), ix],
        &env.authority,
        &[&env.authority],
    )
    .unwrap();

    assert_eq!(token_account_amount(&env.svm, &fee_vault), 2_500_000);

    let judge1: Judge = deserialize_account(&env.svm, &j1);
    let judge3: Judge = deserialize_account(&env.svm, &j3);
    assert_eq!(judge1.cases_voted, 1);
    assert_eq!(judge1.cases_in_consensus, 1);
    assert_eq!(judge1.active_disputes, 0);
    assert_eq!(judge1.freezed_stake, 0);

    assert_eq!(judge3.cases_voted, 1);
    assert_eq!(judge3.cases_in_consensus, 0);
    assert_eq!(judge3.active_disputes, 0);
    assert_eq!(judge3.staked_amount, 9_500_000);
    assert_eq!(judge3.freezed_stake, 0);

    let jb_after: JuryBoard = deserialize_account(&env.svm, &jury_board);
    assert_eq!(jb_after.settled_mask, 0b111);
    assert_eq!(jb_after.fee_pool, 2_500_000);

    // Double settlement is rejected.
    let dup_ix = Instruction::new_with_bytes(
        pactum_disputes::id(),
        &pactum_disputes::instruction::SettleJuryBoard {
            juror_indices: vec![0],
        }
        .data(),
        metas[..metas.len() - 4].to_vec(),
    );
    assert!(send_ixs(
        &mut env.svm,
        &[set_cu_limit_ix(400_000), dup_ix],
        &env.authority,
        &[&env.authority]
    )
    .is_err());
}
