mod common;

use {
    anchor_lang::{
        prelude::Pubkey, solana_program::instruction::Instruction, InstructionData, ToAccountMetas,
    },
    common::{
        create_token_account, deserialize_account, dispute_pda, jury_board_pda,
        seed_agreement_with_vault, seed_client, seed_judge, seed_marketplace, seed_offer,
        seed_provider, send_ix, serialize_account, setup_svm, token_account_amount,
        vote_record_pda,
    },
    pactum_core::state::{DisputeMode as MarketDisputeMode, DisputeParty},
    pactum_disputes::{
        constants::{CPI_AUTHORITY_SEED, ROUND_INITIAL},
        state::{
            Dispute, DisputeMode, DisputeOutcome, DisputeStatus, JuryBoard, VoteChoice, VoteRecord,
        },
    },
    solana_account::Account,
    solana_keypair::Keypair,
    solana_signer::Signer,
};

#[allow(clippy::too_many_arguments)]
fn seed_resolved_jury(
    env: &mut common::TestEnv,
    agreement: Pubkey,
    market: Pubkey,
    client: Pubkey,
    provider: Pubkey,
    rent_payer: Pubkey,
    fee_pool: u64,
    consensus_count: u8,
    leaves: [u32; 5],
    panel_size: u8,
) -> (Pubkey, Pubkey, Pubkey) {
    let (cpi_authority, _) =
        Pubkey::find_program_address(&[CPI_AUTHORITY_SEED.as_bytes()], &pactum_disputes::id());
    let fee_vault = create_token_account(&mut env.svm, &env.usdc_mint, &cpi_authority, fee_pool);

    let dispute = dispute_pda(&agreement);
    let (_, d_bump) = Pubkey::find_program_address(
        &[
            pactum_disputes::constants::DISPUTE_SEED.as_bytes(),
            agreement.as_ref(),
        ],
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
        status: DisputeStatus::Resolved,
        outcome: Some(DisputeOutcome::ClientWins),
        is_reservation: false,
        created_at: 100,
        phase_started_at: 100,
        rent_payer,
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
        &[
            pactum_disputes::constants::JURY_BOARD_SEED.as_bytes(),
            dispute.as_ref(),
        ],
        &pactum_disputes::id(),
    );
    let jb = JuryBoard {
        random_vrf: None,
        dispute,
        pool_id: 0,
        selected_leaves: leaves,
        frozen_stakes: [500_000, 500_000, 500_000, 0, 0],
        panel_size,
        round: ROUND_INITIAL,
        runoff_choices: None,
        fee_pool,
        fee_vault,
        consensus_count,
        fee_claimed_mask: 0,
        settled_mask: (1u8 << panel_size) - 1,
        rent_payer,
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

    (dispute, jury_board, fee_vault)
}

fn seed_vote(
    env: &mut common::TestEnv,
    dispute: Pubkey,
    leaf_index: u32,
    choice: VoteChoice,
    rent_payer: Pubkey,
) -> Pubkey {
    let vr_pda = vote_record_pda(&dispute, ROUND_INITIAL, leaf_index);
    let (_, vr_bump) = Pubkey::find_program_address(
        &[
            pactum_disputes::constants::VOTE_RECORD_SEED.as_bytes(),
            dispute.as_ref(),
            &[ROUND_INITIAL],
            &leaf_index.to_le_bytes(),
        ],
        &pactum_disputes::id(),
    );
    let vr = VoteRecord {
        dispute,
        round: ROUND_INITIAL,
        leaf_index,
        commit_hash: [1u8; 32],
        revealed_choice: Some(choice),
        has_revealed: true,
        rent_payer,
        bump: vr_bump,
    };
    env.svm
        .set_account(
            vr_pda,
            Account {
                lamports: 1_000_000_000,
                data: serialize_account(&vr),
                owner: pactum_disputes::id(),
                executable: false,
                rent_epoch: 0,
            },
        )
        .unwrap();
    vr_pda
}

#[test]
fn claim_jury_fee_distributes_shares_with_remainder_and_blocks_duplicate_or_outlier() {
    let mut env = setup_svm(true);
    let client_kp = Keypair::new();
    let provider_kp = Keypair::new();
    let j1_kp = Keypair::new();
    let j2_kp = Keypair::new();
    let j3_kp = Keypair::new();
    for kp in [&client_kp, &j1_kp, &j2_kp, &j3_kp] {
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

    let j1 = seed_judge(&mut env.svm, &market, &j1_kp.pubkey(), 2_000_000, 0, 1);
    let j2 = seed_judge(&mut env.svm, &market, &j2_kp.pubkey(), 2_000_000, 0, 2);
    let j3 = seed_judge(&mut env.svm, &market, &j3_kp.pubkey(), 2_000_000, 0, 3);

    // Odd fee_pool (2_000_001) across 2 consensus jurors -> 1_000_000 + 1_000_001.
    let (dispute, jury_board, fee_vault) = seed_resolved_jury(
        &mut env,
        agreement,
        market,
        client,
        provider,
        client_kp.pubkey(),
        2_000_001,
        2,
        [1, 2, 3, 0, 0],
        3,
    );

    let vr1 = seed_vote(&mut env, dispute, 1, VoteChoice::ClientWins, j1_kp.pubkey());
    let vr2 = seed_vote(&mut env, dispute, 2, VoteChoice::ClientWins, j2_kp.pubkey());
    let vr3 = seed_vote(
        &mut env,
        dispute,
        3,
        VoteChoice::ProviderWins,
        j3_kp.pubkey(),
    );

    let j1_ta = create_token_account(&mut env.svm, &env.usdc_mint, &j1_kp.pubkey(), 0);
    let j2_ta = create_token_account(&mut env.svm, &env.usdc_mint, &j2_kp.pubkey(), 0);
    let j3_ta = create_token_account(&mut env.svm, &env.usdc_mint, &j3_kp.pubkey(), 0);

    let (cpi_authority, _) =
        Pubkey::find_program_address(&[CPI_AUTHORITY_SEED.as_bytes()], &pactum_disputes::id());
    let token_program = common::TOKEN_PROGRAM_ID;

    // 1. First consensus juror claims base_share = 1_000_000.
    let ix1 = Instruction::new_with_bytes(
        pactum_disputes::id(),
        &pactum_disputes::instruction::ClaimJuryFee { juror_index: 0 }.data(),
        pactum_disputes::accounts::ClaimJuryFee {
            dispute,
            jury_board,
            marketplace: market,
            judge: j1,
            vote_record: vr1,
            fee_vault,
            judge_token_account: j1_ta,
            global_config: env.global_config,
            cpi_authority,
            authority: j1_kp.pubkey(),
            token_program,
        }
        .to_account_metas(None),
    );
    send_ix(&mut env.svm, ix1, &j1_kp, &[&j1_kp]).unwrap();
    assert_eq!(token_account_amount(&env.svm, &j1_ta), 1_000_000);

    // 2. Duplicate claim by j1 is rejected.
    let ix1_dup = Instruction::new_with_bytes(
        pactum_disputes::id(),
        &pactum_disputes::instruction::ClaimJuryFee { juror_index: 0 }.data(),
        pactum_disputes::accounts::ClaimJuryFee {
            dispute,
            jury_board,
            marketplace: market,
            judge: j1,
            vote_record: vr1,
            fee_vault,
            judge_token_account: j1_ta,
            global_config: env.global_config,
            cpi_authority,
            authority: j1_kp.pubkey(),
            token_program,
        }
        .to_account_metas(None),
    );
    assert!(send_ix(&mut env.svm, ix1_dup, &j1_kp, &[&j1_kp]).is_err());

    // 3. Outlier juror j3 (ProviderWins) is rejected.
    let ix3 = Instruction::new_with_bytes(
        pactum_disputes::id(),
        &pactum_disputes::instruction::ClaimJuryFee { juror_index: 2 }.data(),
        pactum_disputes::accounts::ClaimJuryFee {
            dispute,
            jury_board,
            marketplace: market,
            judge: j3,
            vote_record: vr3,
            fee_vault,
            judge_token_account: j3_ta,
            global_config: env.global_config,
            cpi_authority,
            authority: j3_kp.pubkey(),
            token_program,
        }
        .to_account_metas(None),
    );
    assert!(send_ix(&mut env.svm, ix3, &j3_kp, &[&j3_kp]).is_err());

    // 4. Last consensus juror claims base_share + remainder = 1_000_001.
    let ix2 = Instruction::new_with_bytes(
        pactum_disputes::id(),
        &pactum_disputes::instruction::ClaimJuryFee { juror_index: 1 }.data(),
        pactum_disputes::accounts::ClaimJuryFee {
            dispute,
            jury_board,
            marketplace: market,
            judge: j2,
            vote_record: vr2,
            fee_vault,
            judge_token_account: j2_ta,
            global_config: env.global_config,
            cpi_authority,
            authority: j2_kp.pubkey(),
            token_program,
        }
        .to_account_metas(None),
    );
    send_ix(&mut env.svm, ix2, &j2_kp, &[&j2_kp]).unwrap();
    assert_eq!(token_account_amount(&env.svm, &j2_ta), 1_000_001);
    assert_eq!(token_account_amount(&env.svm, &fee_vault), 0);

    let jb_after: JuryBoard = deserialize_account(&env.svm, &jury_board);
    assert_eq!(jb_after.fee_claimed_mask, 0b011);
}
