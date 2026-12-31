//! Native account carriers use real dual signatures, including after row-stream restoration.
use fips205::{
    slh_dsa_shake_256s::KG,
    traits::{KeyGen, SerDes, Signer},
};
use kaspa_consensus_core::{
    Hash64,
    palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
    palw_state_v2::PalwDeltaEntryV2,
    pq_accounts::{internal_address, is_authority_carrier, protocol_address, registration_address},
};
use kaspa_hashes::blake2b_512_address_payload;
use libcrux_ml_dsa::ml_dsa_87::{generate_key_pair, sign};
use misaka_pq_auth::account::{AccountPolicy, COMMAND_MAGIC, POSSESSION, REGISTER, ROTATE};
use rand::{SeedableRng, rngs::StdRng};

#[test]
fn registration_and_rotation_follow_selected_owner_and_generation() {
    let network = Hash64::from_u64_word(29);
    let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(network, network), None, Default::default());
    let domain = Hash64::from_bytes(route.header.policy.network_domain);
    let old_ml = generate_key_pair([1; 32]);
    let (old_pk, old_sk) = KG::keygen_from_seed(&[2; 32], &[3; 32], &[4; 32]);
    let new_ml = generate_key_pair([5; 32]);
    let (new_pk, new_sk) = KG::keygen_from_seed(&[6; 32], &[7; 32], &[8; 32]);
    let old_keys = [old_ml.verification_key.as_slice(), &old_pk.into_bytes()].concat();
    let new_keys = [new_ml.verification_key.as_slice(), &new_pk.into_bytes()].concat();
    let owner = blake2b_512_address_payload(old_ml.verification_key.as_slice());
    let addr = internal_address(domain, owner);
    assert!(!protocol_address(addr));
    let mut rng = StdRng::from_seed([11; 32]);
    let (prior, opening) = AccountPolicy::prepare(domain, owner, None, &old_keys, false).unwrap();
    let sign_old = |digest: Hash64, ctx, rng: &mut StdRng| {
        let ml = sign(&old_ml.signing_key, digest.as_byte_slice(), ctx, [12; 32]).unwrap();
        let slh = old_sk.try_sign_with_rng(rng, digest.as_byte_slice(), ctx, false).unwrap();
        [ml.as_slice(), &slh].concat()
    };
    let register =
        [COMMAND_MAGIC.as_slice(), &[0], owner.as_byte_slice(), &[0], &old_keys, &sign_old(opening, REGISTER, &mut rng)].concat();
    assert!(is_authority_carrier(&register));
    assert_eq!(registration_address(domain, &register), Some(addr));
    assert_eq!(registration_address(domain, &register[..register.len() - 1]), None);
    let mut invalid_policy = register.clone();
    invalid_policy[COMMAND_MAGIC.len() + 65] = 2;
    assert_eq!(registration_address(domain, &invalid_policy), None);
    assert!(route.pq_account_command(42, &register, |_| Ok(false)).is_err());
    let entry = route.pq_account_command(42, &register, |a| Ok(a == addr)).unwrap();
    let PalwDeltaEntryV2::KernelRouteRow { table, key, old: None, new: Some(value) } = entry else { panic!("expected insertion") };
    route.aux.insert((table, key.clone()), value.clone());

    let (next, digest) = AccountPolicy::prepare(domain, owner, Some(&prior), &new_keys, true).unwrap();
    let successor_ml = sign(&new_ml.signing_key, digest.as_byte_slice(), POSSESSION, [13; 32]).unwrap();
    let successor_slh = new_sk.try_sign_with_rng(&mut rng, digest.as_byte_slice(), POSSESSION, false).unwrap();
    let rotate = [
        COMMAND_MAGIC.as_slice(),
        &[1],
        owner.as_byte_slice(),
        &[1],
        &old_keys,
        &sign_old(digest, ROTATE, &mut rng),
        &new_keys,
        successor_ml.as_slice(),
        &successor_slh,
    ]
    .concat();
    assert_eq!(registration_address(domain, &rotate), None);
    let entry = route.pq_account_command(43, &rotate, |_| panic!("rotation must use existing owner")).unwrap();
    let PalwDeltaEntryV2::KernelRouteRow { table: t, key: k, old: Some(prev), new: Some(v) } = entry else {
        panic!("expected update")
    };
    assert_eq!((t, &k, prev), (table, &key, value));
    route.aux.insert((t, k), v);
    let restored = PalwKernelRouteStateV1::from_served_rows_v1(
        &borsh::to_vec(&route.header).unwrap(),
        route.rows.iter().chain(&route.aux).map(|((t, k), v)| (*t, k.clone(), v.clone())),
        &route.ledger_root(),
        &route.aux_root(),
    )
    .unwrap();
    use kaspa_consensus_core::{
        hashing::sighash::Mldsa87SigHashReusedValuesUnsync,
        mldsa87_primitives::p2pkh_mldsa87_spk,
        pq_accounts::native,
        subnets::SUBNETWORK_ID_NATIVE,
        tx::{PopulatedTransaction, Transaction, TransactionInput, TransactionOutpoint, TransactionOutput, UtxoEntry},
    };
    let script = p2pkh_mldsa87_spk(&owner.as_bytes());
    let entry = UtxoEntry::new(200_000, script.clone(), 12, false);
    let mut tx = Transaction::new(
        0,
        vec![TransactionInput::new(TransactionOutpoint::new(network, 0), vec![], 0, 2)],
        vec![TransactionOutput::new(150_000, script)],
        0,
        SUBNETWORK_ID_NATIVE,
        0,
        vec![],
    );
    let input_digest = |tx: &Transaction, net| {
        native::digest(net, &PopulatedTransaction::new(tx, vec![entry.clone()]), 0, &Mldsa87SigHashReusedValuesUnsync::new())
    };
    tx.inputs[0].sig_op_count = 1;
    let original_digest = input_digest(&tx, domain);
    let ordinary =
        sign(&old_ml.signing_key, prior.operation_message(original_digest).as_byte_slice(), native::DOMAIN, [15; 32]).unwrap();
    let ordinary_witness = [native::MAGIC.as_slice(), &old_keys, ordinary.as_slice()].concat();
    assert!(native::verify(prior, original_digest, &ordinary_witness));
    assert!(!native::verify(restored.pq_account(owner, addr).unwrap().unwrap(), original_digest, &ordinary_witness));
    tx.inputs[0].sig_op_count = 2;
    let spend_digest = input_digest(&tx, domain);
    let message = next.operation_message(spend_digest);
    let ml = sign(&new_ml.signing_key, message.as_byte_slice(), native::DOMAIN, [14; 32]).unwrap();
    let slh = new_sk.try_sign_with_rng(&mut rng, message.as_byte_slice(), native::DOMAIN, false).unwrap();
    let witness = [native::MAGIC.as_slice(), &new_keys, ml.as_slice(), &slh].concat();
    assert!(native::verify(restored.pq_account(owner, addr).unwrap().unwrap(), spend_digest, &witness));
    assert!(!native::verify(prior, spend_digest, &witness));
    assert!(!native::verify(next, spend_digest, &witness[..witness.len() - slh.len()]));
    assert!(!native::verify(next, input_digest(&tx, Hash64::from_u64_word(30)), &witness));
    tx.outputs[0].value -= 1;
    assert!(!native::verify(next, input_digest(&tx, domain), &witness));
    assert_eq!(restored.pq_account(owner, addr).unwrap(), Some(next));
    assert!(restored.pq_account_command(44, &rotate, |_| panic!("rotation must use existing owner")).is_err());
}

#[test]
fn reserved_launch_addresses_include_all_protocol_handlers() {
    use kaspa_consensus_core::evm::{
        MISAKA_MLDSA_VERIFY_PRECOMPILE,
        model_market::{MISAKA_MODEL_AMM_PRECOMPILE, facade_address_v1},
    };
    for last in 0..=9 {
        let mut address = [0; 20];
        address[19] = last;
        assert!(protocol_address(address));
    }
    assert!(protocol_address(MISAKA_MLDSA_VERIFY_PRECOMPILE.as_bytes()));
    assert!(protocol_address(MISAKA_MODEL_AMM_PRECOMPILE.as_bytes()));
    assert!(protocol_address(facade_address_v1(&Hash64::from_u64_word(4)).as_bytes()));
    assert!(!protocol_address([12; 20]));
}

#[test]
fn legacy_rights_inventory_is_part_of_the_launch_consensus_identity() {
    use kaspa_consensus_core::{config::params::MAINNET_PARAMS, pq_accounts::LaunchRules};
    let mut params = MAINNET_PARAMS.clone();
    let baseline = params.consensus_params_id();
    let launch = LaunchRules {
        falcon: None,
        activation_daa: 50,
        slh_verify_gas: 100u64.try_into().unwrap(),
        contracts: &[],
        legacy_reserved: &[],
        recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
        recovery_generation: 1,
    };
    params.evm_pq_launch = Some(launch);
    let empty = params.consensus_params_id();
    assert_ne!(empty, baseline);
    params.evm_pq_launch = Some(LaunchRules { legacy_reserved: &[[12; 20]], ..launch });
    let first = params.consensus_params_id();
    assert_ne!(first, empty);
    params.evm_pq_launch = Some(LaunchRules { legacy_reserved: &[[13; 20]], ..launch });
    assert_ne!(params.consensus_params_id(), first);
}
