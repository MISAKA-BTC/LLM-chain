//! Native half of scripts/drills/paid_falcon_wallet.py. No node, no public keys
//! from an operator and no network. All inputs are freshly generated fixtures.
#![cfg(feature = "paid-devnet")]
use kaspa_consensus_core::{
    Hash64,
    config::{Config, params::DEVNET_PARAMS},
    evm::{EvmAddress, EvmU256},
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
    palw_state_v2::PalwDeltaEntryV2,
    pq_accounts::{
        FalconSchedule, LaunchRules, internal_address,
        wallet::{Authority, Snapshot},
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint, TransactionOutput, UtxoEntry},
};
use misaka_cli::paid_hex64::{Funding, fund};
use serde_json::json;

fn profile() -> LaunchRules {
    LaunchRules {
        activation_daa: 41,
        falcon: Some(FalconSchedule {
            genesis: DEVNET_PARAMS.genesis.hash,
            generation: 4,
            suite: 42,
            register_from: 42,
            spend_from: 48,
        }),
        legacy_reserved: &[],
        contracts: &[],
        recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
        recovery_generation: 1,
        slh_verify_gas: 500_000.try_into().unwrap(),
    }
}

#[test]
fn account_read_requires_a_consistent_tip_and_vacancy() {
    let net = Hash64::from_u64_word(8);
    let owner = Hash64::from_u64_word(9);
    let tip = Hash64::from_u64_word(10);
    let launch = profile();
    let address = EvmAddress::from_bytes(internal_address(net, owner));
    let row = Snapshot {
        selected: tip,
        daa: 41,
        network: net,
        owner,
        address,
        normal_active: true,
        account: None,
        evm_exists: false,
        balance: EvmU256::ZERO,
        nonce: 0,
        deposit_locked: false,
        position_or_settlement: false,
    };
    let native = LaunchRules { falcon: None, ..launch };
    assert!(row.enrollment_vacant(&launch));
    assert!(row.enrollment_vacant(&native));
    assert!(row.check(tip, 41, net, owner, &native).is_ok());
    let early = Snapshot { daa: 40, ..row.clone() };
    assert!(early.check(tip, 40, net, owner, &native).is_err());
    let mut missing = serde_json::to_value(&row).unwrap();
    missing.as_object_mut().unwrap().remove("account");
    assert!(serde_json::from_value::<Snapshot>(missing).is_err());
    assert!(row.check(tip, 41, net, owner, &launch).is_ok());
    for bad in [
        Snapshot { network: tip, ..row.clone() },
        Snapshot { selected: owner, ..row.clone() },
        Snapshot { owner: tip, ..row.clone() },
        Snapshot { address: Default::default(), ..row.clone() },
        Snapshot { daa: 42, ..row.clone() },
        Snapshot { nonce: 1, ..row.clone() },
        Snapshot { balance: EvmU256::from_u128(1), ..row.clone() },
    ] {
        assert!(bad.check(tip, 41, net, owner, &launch).is_err());
        assert!(bad.check(tip, 41, net, owner, &native).is_err());
    }
    for occupied in [
        Snapshot { evm_exists: true, ..row.clone() },
        Snapshot { deposit_locked: true, ..row.clone() },
        Snapshot { position_or_settlement: true, ..row.clone() },
        Snapshot { address: Default::default(), ..row.clone() },
    ] {
        assert!(!occupied.enrollment_vacant(&launch));
        assert!(!occupied.enrollment_vacant(&native));
    }
    let rich = Snapshot { evm_exists: true, balance: EvmU256::from_be_bytes([255; 32]), nonce: u64::MAX, ..row };
    assert_eq!(serde_json::from_slice::<Snapshot>(&serde_json::to_vec(&rich).unwrap()).unwrap(), rich);
}

#[test]
#[ignore = "run via paid_falcon_wallet.py --native-test with ephemeral detached signatures"]
fn funded_commands_match_cli_and_restore() {
    let home = std::path::PathBuf::from(std::env::var_os("FALCON_FIXTURES").unwrap());
    let net: Hash64 = std::fs::read_to_string(home.join("domain")).unwrap().parse().unwrap();
    let mut registry =
        PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(net, Hash64::from_u64_word(4)), None, Default::default());
    let config = Config::new(DEVNET_PARAMS);
    let payer = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([7; 32]);
    let payer_id = kaspa_hashes::blake2b_512_address_payload(payer.verification_key.as_slice());
    let script = p2pkh_mldsa87_spk(&payer_id.as_bytes());
    let seed = home.join("native-seed");
    std::fs::write(&seed, [7; 32]).unwrap();
    let mut stable = None;
    for i in 0..=1 {
        let body = std::fs::read(home.join(format!("{i}.command"))).unwrap();
        let owner = Hash64::from_slice(&body[9..73]);
        assert_eq!(*stable.get_or_insert(owner), owner);
        assert_ne!(payer_id, owner);
        let point = TransactionOutpoint::new(Hash64::from_u64_word(32), i);
        let output = kaspa_rpc_core::RpcTransactionOutput::from(TransactionOutput::new(100_000_000, script.clone()));
        let entry = UtxoEntry::new(100_000_000, script.clone(), 2, false);
        let expected =
            kaspa_pq_validator_core::palw_carrier::quote_holder_carrier(&config, point, &entry, &body, entry.amount, 0).unwrap();
        for axis in [expected.compute_mass, expected.transient_mass, expected.storage_mass] {
            assert!(
                axis <= kaspa_consensus_core::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS && axis <= DEVNET_PARAMS.max_block_mass
            );
        }
        let input: Funding = serde_json::from_value(
            json!({"point":point,"output":output,"accepting_daa":2,"payer_seed":seed,"fee_cap":expected.fee_sompi}),
        )
        .unwrap();
        assert!(expected.fee_sompi > 0);
        for cap in [1_000_000, expected.fee_sompi - 1] {
            let result = input.clone().with_fee_ceiling(cap).prepare_holder_payment(&config, body.clone());
            assert_eq!(result.is_ok(), cap >= expected.fee_sompi);
        }
        let (plan, quote) = input.prepare_holder_payment_with_quote(&config, body.clone()).unwrap();
        assert_eq!(quote, expected);
        let rpc = fund(&config, input, body.clone()).unwrap();
        let stored = serde_json::to_vec(&rpc).unwrap();
        let restored: kaspa_rpc_core::RpcTransaction = serde_json::from_slice(&stored).unwrap();
        let mut tx = Transaction::try_from(restored).unwrap();
        plan.verify_signed(&tx).unwrap();
        assert_eq!(tx.payload, body);
        assert_eq!(tx.subnetwork_id, SUBNETWORK_ID_PALW_LIFECYCLE);
        assert_eq!(tx.inputs[0].previous_outpoint, point);
        assert_eq!(tx.outputs, [TransactionOutput::new(100_000_000 - quote.fee_sompi, script.clone())]);
        tx.inputs[0].signature_script[4] ^= 1;
        assert!(plan.verify_signed(&tx).is_err());
        let before = borsh::to_vec(&registry).unwrap();
        if i == 0 {
            assert!(registry.pq_account_command(41, &body, |_| Ok(false)).is_err());
        }
        let address = internal_address(net, owner);
        let delta = registry.pq_account_command(41, &body, |a| Ok(a == address)).unwrap();
        let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new: Some(new) } = delta else { panic!("wrong row") };
        assert_eq!(registry.aux.insert((table, key.clone()), new.clone()), old);
        let after = borsh::to_vec(&registry).unwrap();
        registry = borsh::from_slice(&after).unwrap();
        let policy = Authority::read(&registry, owner, profile().falcon.unwrap()).unwrap().unwrap();
        assert_eq!(Authority::read_for(&registry, owner, None).unwrap(), Some(policy));
        assert_eq!(policy.falcon, None);
        assert_eq!(policy.generation, u64::from(i));
        assert_eq!(policy.dual_required, i == 1);
        assert!(registry.pq_account_command(41, &body, |_| Ok(true)).is_err());
        if i == 1 {
            assert!(registry.pq_account_command(41, &std::fs::read(home.join("2.command")).unwrap(), |_| Ok(true)).is_err());
        }
        if let Some(v) = old {
            registry.aux.insert((table, key.clone()), v);
        } else {
            registry.aux.remove(&(table, key.clone()));
        }
        assert_eq!(borsh::to_vec(&registry).unwrap(), before);
        registry.aux.insert((table, key), new);
        assert_eq!(borsh::to_vec(&registry).unwrap(), after);
        println!(
            "generation={i} payload={} fee={} mass={}/{}/{}",
            body.len(),
            quote.fee_sompi,
            quote.compute_mass,
            quote.transient_mass,
            quote.storage_mass
        );
    }
}
