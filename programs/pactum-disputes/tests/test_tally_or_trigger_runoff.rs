mod common;

use {
    anchor_lang::{
        prelude::{AccountMeta, Pubkey},
        solana_program::instruction::Instruction,
        InstructionData, Space, ToAccountMetas,
    },
    common::{
        create_token_account, deserialize_account, dispute_pda, jury_board_pda,
        seed_agreement_with_vault, seed_client, seed_marketplace, seed_offer, seed_provider,
        send_ix, serialize_account, setup_svm, token_account_amount, vote_record_pda, warp_to_ts,
    },
    pactum_core::state::{DisputeMode as MarketDisputeMode, DisputeParty},
    pactum_disputes::{
        constants::{
            CPI_AUTHORITY_SEED, DISPUTE_SEED, JURY_BOARD_SEED, JURY_PANEL_SIZE, ROUND_INITIAL,
            ROUND_RUNOFF, VOTE_RECORD_SEED,
        },
        state::{
            Dispute, DisputeMode, DisputeOutcome, DisputeStatus, JuryBoard, VoteChoice, VoteRecord,
        },
    },
    pactum_escrow::constants::CPI_AUTHORITY_SEED as ESCROW_CPI_SEED,
    solana_account::Account,
    solana_keypair::Keypair,
    solana_signer::Signer,
};

fn seed_voting_dispute_and_board(
    svm: &mut litesvm::LiteSVM,
    agreement: Pubkey,
    marketplace: Pubkey,
    parties: (Pubkey, Pubkey, Pubkey),
    leaves: [u32; JURY_PANEL_SIZE],
    panel_size: u8,
    phase_started_at: i64,
) -> (Pubkey, Pubkey) {
    let (client, provider, rent_payer) = parties;
    let (dispute, bump) = Pubkey::find_program_address(
        &[DISPUTE_SEED.as_bytes(), agreement.as_ref()],
        &pactum_disputes::id(),
    );
    let d = Dispute {
        agreement,
        marketplace,
        client,
        provider,
        opened_by: DisputeParty::Client,
        mode: DisputeMode::DecentralizedJury,
        client_evidence: None,
        provider_evidence: None,
        status: DisputeStatus::Voting,
        outcome: None,
        is_reservation: false,
        created_at: 100,
        phase_started_at,
        rent_payer,
        bump,
    };
    let mut d_data = serialize_account(&d);
    d_data.resize(8 + Dispute::INIT_SPACE, 0);
    svm.set_account(
        dispute,
        Account {
            lamports: 1_000_000_000,
            data: d_data,
            owner: pactum_disputes::id(),
            executable: false,
            rent_epoch: 0,
        },
    )
    .unwrap();

    let (board, board_bump) = Pubkey::find_program_address(
        &[JURY_BOARD_SEED.as_bytes(), dispute.as_ref()],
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
        fee_pool: 0,
        fee_vault: Pubkey::default(),
        consensus_count: 0,
        fee_claimed_mask: 0,
        settled_mask: 0,
        rent_payer,
        bump: board_bump,
    };
    let mut jb_data = serialize_account(&jb);
    jb_data.resize(8 + JuryBoard::INIT_SPACE, 0);
    svm.set_account(
        board,
        Account {
            lamports: 1_000_000_000,
            data: jb_data,
            owner: pactum_disputes::id(),
            executable: false,
            rent_epoch: 0,
        },
    )
    .unwrap();

    (dispute, board)
}

fn seed_vote_record(
    svm: &mut litesvm::LiteSVM,
    dispute: Pubkey,
    round: u8,
    leaf_index: u32,
    choice: VoteChoice,
    rent_payer: Pubkey,
) -> Pubkey {
    let vr_pda = vote_record_pda(&dispute, round, leaf_index);
    let bump = Pubkey::find_program_address(
        &[
            VOTE_RECORD_SEED.as_bytes(),
            dispute.as_ref(),
            &[round],
            &leaf_index.to_le_bytes(),
        ],
        &pactum_disputes::id(),
    )
    .1;
    let acc = VoteRecord {
        dispute,
        round,
        leaf_index,
        commit_hash: [1u8; 32],
        revealed_choice: Some(choice),
        has_revealed: true,
        rent_payer,
        bump,
    };
    svm.set_account(
        vr_pda,
        Account {
            lamports: 1_000_000_000,
            data: serialize_account(&acc),
            owner: pactum_disputes::id(),
            executable: false,
            rent_epoch: 0,
        },
    )
    .unwrap();
    vr_pda
}

#[test]
fn tally_or_trigger_runoff_settles_escrow_and_records_fee_pool() {
    let mut env = setup_svm(true);
    let client_kp = Keypair::new();
    let provider_kp = Keypair::new();
    env.svm.airdrop(&client_kp.pubkey(), 1_000_000_000).unwrap();

    let market = seed_marketplace(&mut env.svm, 1, MarketDisputeMode::DecentralizedJury);
    let client = seed_client(&mut env.svm, &market, &client_kp.pubkey());
    let provider = seed_provider(&mut env.svm, &market, &provider_kp.pubkey());
    let offer = seed_offer(&mut env.svm, &provider, 1);
    let (agreement, vault) = seed_agreement_with_vault(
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
    let mut ag: pactum_escrow::state::Agreement = deserialize_account(&env.svm, &agreement);
    ag.status = pactum_escrow::state::AgreementStatus::Disputed;
    env.svm
        .set_account(
            agreement,
            Account {
                lamports: 1_000_000_000,
                data: serialize_account(&ag),
                owner: pactum_escrow::id(),
                executable: false,
                rent_epoch: 0,
            },
        )
        .unwrap();

    let (dispute, jury_board) = seed_voting_dispute_and_board(
        &mut env.svm,
        agreement,
        market,
        (client, provider, client_kp.pubkey()),
        [1, 2, 3, 0, 0],
        3,
        1_000,
    );
    let vr1 = seed_vote_record(
        &mut env.svm,
        dispute,
        1,
        1,
        VoteChoice::ClientWins,
        Pubkey::new_unique(),
    );
    let vr2 = seed_vote_record(
        &mut env.svm,
        dispute,
        1,
        2,
        VoteChoice::ClientWins,
        Pubkey::new_unique(),
    );
    let vr3 = seed_vote_record(
        &mut env.svm,
        dispute,
        1,
        3,
        VoteChoice::ProviderWins,
        Pubkey::new_unique(),
    );

    let (cpi_authority, _) =
        Pubkey::find_program_address(&[CPI_AUTHORITY_SEED.as_bytes()], &pactum_disputes::id());
    let (escrow_cpi_authority, _) =
        Pubkey::find_program_address(&[ESCROW_CPI_SEED.as_bytes()], &pactum_escrow::id());

    let client_ta = create_token_account(&mut env.svm, &env.usdc_mint, &client_kp.pubkey(), 0);
    let provider_ta = create_token_account(&mut env.svm, &env.usdc_mint, &provider_kp.pubkey(), 0);
    let fee_dest_ta = create_token_account(&mut env.svm, &env.usdc_mint, &cpi_authority, 0);

    warp_to_ts(&mut env.svm, 1_000 + 172_800 + 86_400);

    let mut metas = pactum_disputes::accounts::TallyOrTriggerRunoff {
        dispute,
        jury_board,
        dispute_config: env.dispute_config,
        client,
        provider,
        agreement: Some(agreement),
        reservation: None,
        escrow_vault: vault,
        client_token_account: client_ta,
        provider_token_account: provider_ta,
        platform_vault: env.platform_vault,
        fee_destination: fee_dest_ta,
        usdc_mint: env.usdc_mint,
        rent_payer: client_kp.pubkey(),
        escrow_config: env.escrow_config,
        global_config: env.global_config,
        cpi_authority,
        escrow_cpi_authority,
        escrow_program: pactum_escrow::id(),
        core_program: pactum_core::id(),
        token_program: common::TOKEN_PROGRAM_ID,
    }
    .to_account_metas(None);

    for vr in [vr1, vr2, vr3] {
        metas.push(AccountMeta::new_readonly(vr, false));
    }

    let ix = Instruction::new_with_bytes(
        pactum_disputes::id(),
        &pactum_disputes::instruction::TallyOrTriggerRunoff {}.data(),
        metas,
    );
    send_ix(&mut env.svm, ix, &client_kp, &[&client_kp]).unwrap();

    assert_eq!(token_account_amount(&env.svm, &client_ta), 13_000_000);
    assert_eq!(token_account_amount(&env.svm, &provider_ta), 1_000_000);
    assert_eq!(token_account_amount(&env.svm, &fee_dest_ta), 2_000_000);

    let d: Dispute = deserialize_account(&env.svm, &dispute);
    assert_eq!(d.status, DisputeStatus::Resolved);
    assert_eq!(d.outcome, Some(DisputeOutcome::ClientWins));

    let jb: JuryBoard = deserialize_account(&env.svm, &jury_board);
    assert_eq!(jb.fee_pool, 2_000_000);
}

#[test]
fn tally_or_trigger_runoff_triggers_round_2_on_round_1_tie() {
    let mut env = setup_svm(true);
    let client_kp = Keypair::new();
    let provider_kp = Keypair::new();
    env.svm.airdrop(&client_kp.pubkey(), 1_000_000_000).unwrap();

    let market = seed_marketplace(&mut env.svm, 2, MarketDisputeMode::DecentralizedJury);
    let client = seed_client(&mut env.svm, &market, &client_kp.pubkey());
    let provider = seed_provider(&mut env.svm, &market, &provider_kp.pubkey());
    let offer = seed_offer(&mut env.svm, &provider, 1);
    let (agreement, vault) = seed_agreement_with_vault(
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

    let (dispute, jury_board) = seed_voting_dispute_and_board(
        &mut env.svm,
        agreement,
        market,
        (client, provider, client_kp.pubkey()),
        [1, 2, 0, 0, 0],
        2,
        1_000,
    );
    let vr1 = seed_vote_record(
        &mut env.svm,
        dispute,
        1,
        1,
        VoteChoice::ClientWins,
        Pubkey::new_unique(),
    );
    let vr2 = seed_vote_record(
        &mut env.svm,
        dispute,
        1,
        2,
        VoteChoice::ProviderWins,
        Pubkey::new_unique(),
    );

    let (cpi_authority, _) =
        Pubkey::find_program_address(&[CPI_AUTHORITY_SEED.as_bytes()], &pactum_disputes::id());
    let (escrow_cpi_authority, _) =
        Pubkey::find_program_address(&[ESCROW_CPI_SEED.as_bytes()], &pactum_escrow::id());

    let client_ta = create_token_account(&mut env.svm, &env.usdc_mint, &client_kp.pubkey(), 0);
    let provider_ta = create_token_account(&mut env.svm, &env.usdc_mint, &provider_kp.pubkey(), 0);
    let fee_dest_ta = create_token_account(&mut env.svm, &env.usdc_mint, &cpi_authority, 0);

    warp_to_ts(&mut env.svm, 1_000 + 172_800 + 86_400);

    let mut metas = pactum_disputes::accounts::TallyOrTriggerRunoff {
        dispute,
        jury_board,
        dispute_config: env.dispute_config,
        client,
        provider,
        agreement: Some(agreement),
        reservation: None,
        escrow_vault: vault,
        client_token_account: client_ta,
        provider_token_account: provider_ta,
        platform_vault: env.platform_vault,
        fee_destination: fee_dest_ta,
        usdc_mint: env.usdc_mint,
        rent_payer: client_kp.pubkey(),
        escrow_config: env.escrow_config,
        global_config: env.global_config,
        cpi_authority,
        escrow_cpi_authority,
        escrow_program: pactum_escrow::id(),
        core_program: pactum_core::id(),
        token_program: common::TOKEN_PROGRAM_ID,
    }
    .to_account_metas(None);

    for vr in [vr1, vr2] {
        metas.push(AccountMeta::new_readonly(vr, false));
    }

    let ix = Instruction::new_with_bytes(
        pactum_disputes::id(),
        &pactum_disputes::instruction::TallyOrTriggerRunoff {}.data(),
        metas,
    );
    send_ix(&mut env.svm, ix, &client_kp, &[&client_kp]).unwrap();

    let d: Dispute = deserialize_account(&env.svm, &dispute_pda(&agreement));
    assert_eq!(d.status, DisputeStatus::Voting);

    let jb: JuryBoard = deserialize_account(&env.svm, &jury_board_pda(&dispute));
    assert_eq!(jb.round, ROUND_RUNOFF);
    assert!(jb.runoff_choices.is_some());
}

#[test]
fn tally_or_trigger_runoff_returns_to_vrf_pending_when_no_juror_reveals() {
    let mut env = setup_svm(true);
    let client_kp = Keypair::new();
    let provider_kp = Keypair::new();
    env.svm.airdrop(&client_kp.pubkey(), 1_000_000_000).unwrap();

    let market = seed_marketplace(&mut env.svm, 3, MarketDisputeMode::DecentralizedJury);
    let client = seed_client(&mut env.svm, &market, &client_kp.pubkey());
    let provider = seed_provider(&mut env.svm, &market, &provider_kp.pubkey());
    let offer = seed_offer(&mut env.svm, &provider, 1);
    let (agreement, vault) = seed_agreement_with_vault(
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

    let (dispute, jury_board) = seed_voting_dispute_and_board(
        &mut env.svm,
        agreement,
        market,
        (client, provider, client_kp.pubkey()),
        [1, 0, 0, 0, 0],
        1,
        1_000,
    );

    let (cpi_authority, _) =
        Pubkey::find_program_address(&[CPI_AUTHORITY_SEED.as_bytes()], &pactum_disputes::id());
    let (escrow_cpi_authority, _) =
        Pubkey::find_program_address(&[ESCROW_CPI_SEED.as_bytes()], &pactum_escrow::id());

    let client_ta = create_token_account(&mut env.svm, &env.usdc_mint, &client_kp.pubkey(), 0);
    let provider_ta = create_token_account(&mut env.svm, &env.usdc_mint, &provider_kp.pubkey(), 0);
    let fee_dest_ta = create_token_account(&mut env.svm, &env.usdc_mint, &cpi_authority, 0);
    let missing_vr = vote_record_pda(&dispute, ROUND_INITIAL, 1);

    warp_to_ts(&mut env.svm, 1_000 + 172_800 + 86_400);

    let mut metas = pactum_disputes::accounts::TallyOrTriggerRunoff {
        dispute,
        jury_board,
        dispute_config: env.dispute_config,
        client,
        provider,
        agreement: Some(agreement),
        reservation: None,
        escrow_vault: vault,
        client_token_account: client_ta,
        provider_token_account: provider_ta,
        platform_vault: env.platform_vault,
        fee_destination: fee_dest_ta,
        usdc_mint: env.usdc_mint,
        rent_payer: client_kp.pubkey(),
        escrow_config: env.escrow_config,
        global_config: env.global_config,
        cpi_authority,
        escrow_cpi_authority,
        escrow_program: pactum_escrow::id(),
        core_program: pactum_core::id(),
        token_program: common::TOKEN_PROGRAM_ID,
    }
    .to_account_metas(None);
    metas.push(AccountMeta::new_readonly(missing_vr, false));

    let ix = Instruction::new_with_bytes(
        pactum_disputes::id(),
        &pactum_disputes::instruction::TallyOrTriggerRunoff {}.data(),
        metas,
    );
    send_ix(&mut env.svm, ix, &client_kp, &[&client_kp]).unwrap();

    let d: Dispute = deserialize_account(&env.svm, &dispute);
    assert_eq!(d.status, DisputeStatus::VrfPending);
    assert_eq!(d.outcome, None);
    // Escrow remains funded/frozen because no verdict was reached.
    assert_eq!(token_account_amount(&env.svm, &vault), 16_000_000);
}
