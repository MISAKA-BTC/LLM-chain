//! Public-API regression coverage for versioned UTXO commitments.

use kaspa_consensus_core::{
    config::params::{
        DEVNET_PARAMS, ForkActivation, MAINNET_PARAMS, Params, SIMNET_PARAMS, TESTNET_PARAMS, TESTNET11_PARAMS, devnet_shipped_params,
        palw_rc_shipped_params, palw_t12_shipped_params,
    },
    constants::TX_VERSION,
    fork_id_v1,
    mldsa87_primitives::p2pkh_mldsa87_spk,
    muhash::MuHashExtensions,
    subnets::SUBNETWORK_ID_NATIVE,
    tx::{PopulatedTransaction, Transaction, TransactionInput, TransactionOutpoint, TransactionOutput, UtxoEntry},
};
use kaspa_muhash::{
    MuHash, MuHashScheme,
    MuHashScheme::{LegacyV1, Shake256V2},
};

#[test]
fn utxo_commitment_v2_activation_is_explicit_and_boundary_exact() {
    let mut params = MAINNET_PARAMS;
    for daa in [0, 9, 10, u64::MAX] {
        assert_eq!(params.utxo_commitment_scheme_at(daa), LegacyV1);
    }
    params.utxo_commitment_v2 = Some(ForkActivation::never());
    assert_eq!(params.utxo_commitment_scheme_at(u64::MAX), LegacyV1);
    params.utxo_commitment_v2 = Some(ForkActivation::new(10));
    assert_eq!(params.utxo_commitment_scheme_at(9), LegacyV1);
    assert_eq!(params.utxo_commitment_scheme_at(10), Shake256V2);
    assert_eq!(params.utxo_commitment_scheme_at(11), Shake256V2);
    params.utxo_commitment_v2 = Some(ForkActivation::always());
    assert_eq!(params.utxo_commitment_scheme_at(0), Shake256V2);
}

#[test]
fn utxo_commitment_v2_schedule_is_reported_without_changing_legacy_identity() {
    let legacy = MAINNET_PARAMS;
    let mut scheduled = legacy.clone();
    scheduled.utxo_commitment_v2 = Some(ForkActivation::new(10));
    assert_eq!(scheduled.consensus_identity_id(), legacy.consensus_identity_id());
    assert_ne!(scheduled.consensus_params_id(), legacy.consensus_params_id());
    assert_ne!(scheduled.consensus_schedule_id(), legacy.consensus_schedule_id());
    assert!(scheduled.palw_fences_v1().contains(&("utxo_commitment_v2", Some(ForkActivation::new(10)))));
    assert!(fork_id_v1::fork_id_gate_fences_v1(&scheduled).contains(&10));
    let old_peer = fork_id_v1::fork_id_v1(&legacy, 9);
    assert!(!fork_id_v1::evaluate_fork_id_v1(&scheduled, 9, old_peer.fired.as_bytes().as_slice(), old_peer.next).refuses());
    assert!(fork_id_v1::evaluate_fork_id_v1(&scheduled, 10, old_peer.fired.as_bytes().as_slice(), old_peer.next).refuses());

    let mut later = scheduled.clone();
    later.utxo_commitment_v2 = Some(ForkActivation::new(11));
    assert_eq!(scheduled.consensus_identity_id(), later.consensus_identity_id());
    assert_ne!(scheduled.consensus_params_id(), later.consensus_params_id());
    assert_ne!(scheduled.consensus_schedule_id(), later.consensus_schedule_id());

    let mut from_genesis = legacy.clone();
    from_genesis.utxo_commitment_v2 = Some(ForkActivation::always());
    assert_ne!(from_genesis.consensus_identity_id(), legacy.consensus_identity_id());
    let mut never = legacy.clone();
    never.utxo_commitment_v2 = Some(ForkActivation::never());
    assert_eq!(never.consensus_identity_id(), legacy.consensus_identity_id());
}

#[test]
fn utxo_commitment_v2_is_not_armed_by_shipped_presets() {
    for params in [
        MAINNET_PARAMS,
        TESTNET_PARAMS,
        SIMNET_PARAMS,
        DEVNET_PARAMS,
        palw_rc_shipped_params(),
        palw_t12_shipped_params(),
        devnet_shipped_params(),
    ] {
        assert_eq!(params.utxo_commitment_v2, None, "{} requires a separate public fork decision", params.net);
    }
}

#[test]
fn utxo_commitment_v2_transaction_delta_spends_a_rehashed_pre_fork_output() {
    let spent = TransactionOutpoint::new(kaspa_hashes::Hash64::from_bytes([1; 64]), 3);
    let retained = TransactionOutpoint::new(kaspa_hashes::Hash64::from_bytes([2; 64]), 4);
    let old_entry = UtxoEntry::new(100, p2pkh_mldsa87_spk(&[3; 64]), 2, false);
    let retained_entry = UtxoEntry::new(7, p2pkh_mldsa87_spk(&[4; 64]), 1, true);
    let output = TransactionOutput::new(90, p2pkh_mldsa87_spk(&[5; 64]));
    let tx = Transaction::new(
        TX_VERSION,
        vec![TransactionInput::new(spent, Vec::new(), 0, 1)],
        vec![output.clone()],
        0,
        SUBNETWORK_ID_NATIVE,
        0,
        Vec::new(),
    );
    let populated = PopulatedTransaction::new(&tx, vec![old_entry.clone()]);
    let mut full = MuHash::new_with_scheme(MuHashScheme::Shake256V2);
    full.add_utxo(&spent, &old_entry);
    full.add_utxo(&retained, &retained_entry);
    let delta = MuHash::from_transaction_with_scheme(&populated, 10, MuHashScheme::Shake256V2);
    full.try_combine(&delta).unwrap();

    let mut expected = MuHash::from_utxo_with_scheme(&retained, &retained_entry, MuHashScheme::Shake256V2);
    expected.add_utxo(&TransactionOutpoint::new(tx.id(), 0), &UtxoEntry::new(output.value, output.script_public_key, 10, false));
    assert_eq!(full.finalize(), expected.finalize(), "the old input is removed under the accepting context's V2 mapping");
    let legacy = MuHash::from_transaction(&populated, 10);
    assert_eq!(legacy.scheme(), MuHashScheme::LegacyV1, "the historical convenience constructor is unchanged");
    assert!(full.try_combine(&legacy).is_err());
}

#[test]
fn dormant_utxo_commitment_v2_preserves_original_shipped_fingerprints() {
    // These fixed vectors are copied from the original source's
    // config/params/consensus_params_id_tests.rs::shipped_presets_have_pinned_fingerprints.
    // Materialize by network id, exactly as that regression test does; do not
    // replace the pins with values calculated from the modified implementation.
    let changed: Vec<String> = [
        ("mainnet", MAINNET_PARAMS, "eb866c61ca1a8ab58108be6cd1f39f951b582123472545575a5c7dbe0f1e5aa5"),
        ("testnet", TESTNET_PARAMS, "0d9cf361e02dea6d9e873014ff5e414c2e8e6879e8d705cde6c924a3a3f8dd88"),
        ("testnet-11", TESTNET11_PARAMS, "bd633ce933974d4134676efbdaf46b269dc2fb78f007e0907479aabd4d743f29"),
        ("simnet", SIMNET_PARAMS, "63238ba10766c824ff6915484829b01eb4fc3c105665a7db2cf6b175bf870dfd"),
        ("devnet", DEVNET_PARAMS, "7a27f341e49902ebb5e15ea79a45806fbd37b65daaddf8f0a5a10a15f9bfd4a8"),
    ]
    .into_iter()
    .filter_map(|(name, params, expected)| {
        let actual = Params::from(params.net).consensus_params_id().to_string();
        (actual != expected).then(|| format!("  {name}: pinned {expected}, got {actual}"))
    })
    .collect();
    assert!(changed.is_empty(), "consensus fingerprint changed for {} preset(s):\n{}", changed.len(), changed.join("\n"));
}
