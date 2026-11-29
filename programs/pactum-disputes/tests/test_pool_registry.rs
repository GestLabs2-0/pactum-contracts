mod common;

use {
    anchor_lang::{
        prelude::{system_program, Pubkey},
        solana_program::instruction::Instruction,
        InstructionData, ToAccountMetas,
    },
    common::{seed_marketplace, send_ix, setup_svm},
    pactum_core::state::DisputeMode as MarketDisputeMode,
    pactum_disputes::{
        constants::{JURY_POOL_SEED, POOL_CAPACITY, POOL_REGISTRY_SEED},
        state::{JuryPool, PoolRegistry},
    },
    solana_account::Account,
    solana_keypair::Keypair,
    solana_signer::Signer,
};

fn read_zero_copy<T: bytemuck::Pod>(data: &[u8]) -> T {
    *bytemuck::from_bytes::<T>(&data[8..8 + core::mem::size_of::<T>()])
}

#[test]
fn init_pool_registry_and_register_sequential_jury_pools() {
    let mut env = setup_svm(true);
    let payer = Keypair::new();
    env.svm.airdrop(&payer.pubkey(), 2_000_000_000).unwrap();

    let market = seed_marketplace(&mut env.svm, 1, MarketDisputeMode::DecentralizedJury);
    let (registry_pda, _) = Pubkey::find_program_address(
        &[POOL_REGISTRY_SEED.as_bytes(), market.as_ref()],
        &pactum_disputes::id(),
    );

    let init_ix = Instruction::new_with_bytes(
        pactum_disputes::id(),
        &pactum_disputes::instruction::InitPoolRegistry {}.data(),
        pactum_disputes::accounts::InitPoolRegistry {
            pool_registry: registry_pda,
            marketplace: market,
            payer: payer.pubkey(),
            system_program: system_program::id(),
        }
        .to_account_metas(None),
    );
    send_ix(&mut env.svm, init_ix, &payer, &[&payer]).unwrap();

    let reg_acc = env.svm.get_account(&registry_pda).unwrap();
    let reg: PoolRegistry = read_zero_copy(&reg_acc.data);
    assert_eq!(reg.marketplace, market);
    assert_eq!(reg.pool_count, 0);
    assert_eq!(reg.total_weight, 0);

    let (pool0_pda, _) = Pubkey::find_program_address(
        &[
            JURY_POOL_SEED.as_bytes(),
            market.as_ref(),
            &0u16.to_le_bytes(),
        ],
        &pactum_disputes::id(),
    );
    let reg0_ix = Instruction::new_with_bytes(
        pactum_disputes::id(),
        &pactum_disputes::instruction::RegisterJuryPool { pool_id: 0 }.data(),
        pactum_disputes::accounts::RegisterJuryPool {
            pool_registry: registry_pda,
            jury_pool: pool0_pda,
            prev_jury_pool: None,
            marketplace: market,
            payer: payer.pubkey(),
            system_program: system_program::id(),
        }
        .to_account_metas(None),
    );
    send_ix(&mut env.svm, reg0_ix, &payer, &[&payer]).unwrap();

    let (pool1_pda, _) = Pubkey::find_program_address(
        &[
            JURY_POOL_SEED.as_bytes(),
            market.as_ref(),
            &1u16.to_le_bytes(),
        ],
        &pactum_disputes::id(),
    );

    // Rejects registering pool 1 while pool 0 is not full.
    let reg1_early_ix = Instruction::new_with_bytes(
        pactum_disputes::id(),
        &pactum_disputes::instruction::RegisterJuryPool { pool_id: 1 }.data(),
        pactum_disputes::accounts::RegisterJuryPool {
            pool_registry: registry_pda,
            jury_pool: pool1_pda,
            prev_jury_pool: Some(pool0_pda),
            marketplace: market,
            payer: payer.pubkey(),
            system_program: system_program::id(),
        }
        .to_account_metas(None),
    );
    assert!(send_ix(&mut env.svm, reg1_early_ix, &payer, &[&payer]).is_err());

    // Mark pool 0 full, then pool 1 succeeds.
    let mut pool0_acc = env.svm.get_account(&pool0_pda).unwrap();
    let mut pool0_state: JuryPool = read_zero_copy(&pool0_acc.data);
    pool0_state.next_leaf = POOL_CAPACITY as u32;
    pool0_state.vacant_count = 0;
    let mut new_data = pool0_acc.data[..8].to_vec();
    new_data.extend_from_slice(bytemuck::bytes_of(&pool0_state));
    pool0_acc.data = new_data;
    env.svm
        .set_account(
            pool0_pda,
            Account {
                lamports: pool0_acc.lamports,
                data: pool0_acc.data,
                owner: pool0_acc.owner,
                executable: false,
                rent_epoch: 0,
            },
        )
        .unwrap();

    let reg1_ix = Instruction::new_with_bytes(
        pactum_disputes::id(),
        &pactum_disputes::instruction::RegisterJuryPool { pool_id: 1 }.data(),
        pactum_disputes::accounts::RegisterJuryPool {
            pool_registry: registry_pda,
            jury_pool: pool1_pda,
            prev_jury_pool: Some(pool0_pda),
            marketplace: market,
            payer: payer.pubkey(),
            system_program: system_program::id(),
        }
        .to_account_metas(None),
    );
    send_ix(&mut env.svm, reg1_ix, &payer, &[&payer]).unwrap();

    let reg_acc_after = env.svm.get_account(&registry_pda).unwrap();
    let reg_after: PoolRegistry = read_zero_copy(&reg_acc_after.data);
    assert_eq!(reg_after.pool_count, 2);
}
