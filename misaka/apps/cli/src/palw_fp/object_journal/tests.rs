use super::*;
use kaspa_consensus_core::{config::params::SIMNET_PARAMS, mass::MassCalculator};
use kaspa_pq_validator_core::ValidatorKey;
use std::cell::Cell;

fn fixture() -> (Params, ValidatorKey, PalwConsensusObjectV2, UtxoEntry, Request) {
    let params = SIMNET_PARAMS.clone();
    let key = ValidatorKey::from_seed([73; 32]);
    let object = PalwConsensusObjectV2::ObjectChunk { group: Hash64::from_u64_word(200), index: 0, count: 2, bytes: vec![6; 128] };
    let script = pay_to_address_script(&key.funding_address(params.prefix()));
    let funding = UtxoEntry::new(20_000_000_000, script.clone(), 1, false);
    let request = Request::new(
        &params,
        &object,
        script,
        TransactionOutpoint::new(Hash64::from_u64_word(201), 41),
        10_000_000_000,
        Hash64::from_u64_word(202),
        false,
    )
    .unwrap();
    (params, key, object, funding, request)
}

fn fresh_packet(
    directory: &Path,
    params: &Params,
    key: &ValidatorKey,
    object: &PalwConsensusObjectV2,
    funding: &UtxoEntry,
    request: &Request,
) -> Packet {
    let journal = Journal::open(directory, digest(request).unwrap()).unwrap();
    retain_signed(&journal, request, params, object, funding, 17, |fee| {
        key.build_palw_lifecycle_tx(object, request.fee_outpoint, funding, fee).map_err(error)
    })
    .unwrap()
}

#[test]
fn completed_object_carrier_reopens_exact_bytes_without_signing_again() {
    let (params, key, object, funding, request) = fixture();
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("signed");
    let journal = Journal::open(&directory, digest(&request).unwrap()).unwrap();
    let calls = Cell::new(0);
    let packet = retain_signed(&journal, &request, &params, &object, &funding, 17, |fee| {
        assert!(directory.join(format!("{STAGE}.intent.json")).is_file(), "intent must exist before the first signer call");
        assert!(!directory.join(format!("{STAGE}.completed.json")).exists());
        calls.set(calls.get() + 1);
        key.build_palw_lifecycle_tx(&object, request.fee_outpoint, &funding, fee).map_err(error)
    })
    .unwrap();
    let completed = directory.join(format!("{STAGE}.completed.json"));
    let original_file = std::fs::read(&completed).unwrap();
    let reopened = Journal::open(&directory, digest(&request).unwrap()).unwrap();
    let saved = retain_signed(&reopened, &request, &params, &object, &funding, 200, |_| {
        calls.set(calls.get() + 1);
        panic!("completed result cannot invoke the signer again")
    })
    .unwrap();
    assert_eq!(calls.get(), 1);
    assert_eq!(saved.virtual_daa_score, 17, "the original clock is retained");
    assert_eq!(saved.native_transaction_hex, packet.native_transaction_hex);
    assert_eq!(std::fs::read(completed).unwrap(), original_file, "no completed file is rewritten");
    assert_eq!(
        borsh::to_vec(&saved.transaction(&request, &params, &object).unwrap()).unwrap(),
        borsh::to_vec(&packet.transaction(&request, &params, &object).unwrap()).unwrap()
    );
}

#[test]
fn ambiguous_object_intent_refuses_every_retry_before_the_signer() {
    let (params, _, object, funding, request) = fixture();
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("signed");
    let journal = Journal::open(&directory, digest(&request).unwrap()).unwrap();
    let Step::<Packet>::Fresh(intent) = journal.begin(STAGE, &request, LIMIT).unwrap() else {
        panic!("fresh");
    };
    drop(intent);
    let reopened = Journal::open(&directory, digest(&request).unwrap()).unwrap();
    let calls = Cell::new(0);
    let why = retain_signed(&reopened, &request, &params, &object, &funding, 17, |_| {
        calls.set(calls.get() + 1);
        Err(error("must not sign"))
    })
    .err()
    .unwrap();
    assert!(why.msg.contains("automatic re-signing is forbidden"));
    assert_eq!(calls.get(), 0);
    assert!(!directory.join(format!("{STAGE}.completed.json")).exists());
}

#[test]
fn object_journal_refuses_changed_payer_object_network_clock_input_and_fee_cap() {
    let (params, key, object, funding, request) = fixture();
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("signed");
    fresh_packet(&directory, &params, &key, &object, &funding, &request);
    let journal = Journal::open(&directory, digest(&request).unwrap()).unwrap();
    let mut changes = Vec::new();
    let mut q = request.clone();
    q.genesis = Hash64::from_u64_word(91);
    changes.push(q);
    let mut q = request.clone();
    q.object_digest = Hash64::from_u64_word(92);
    changes.push(q);
    let mut q = request.clone();
    q.reviewed_tip = Hash64::from_u64_word(93);
    changes.push(q);
    let mut q = request.clone();
    q.fee_outpoint.index += 1;
    changes.push(q);
    let mut q = request.clone();
    q.maximum_total_fee_sompi += 1;
    changes.push(q);
    let mut q = request.clone();
    q.allow_duplicate = true;
    changes.push(q);
    let mut q = request.clone();
    q.payer_script_public_key = pay_to_address_script(&ValidatorKey::from_seed([74; 32]).funding_address(params.prefix()));
    changes.push(q);
    for changed in changes {
        assert!(Journal::open(&directory, digest(&changed).unwrap()).is_err());
        assert!(journal.inspect::<Packet>(STAGE, &changed, LIMIT).is_err());
    }
}

#[test]
fn object_fee_cap_is_checked_before_intent_and_before_any_signer() {
    let (params, key, object, funding, mut request) = fixture();
    let (mass, fee) = price_carrier_for_params_v1(&params, &object, request.fee_outpoint, &funding).unwrap();
    assert!(mass > 0 && fee > 0);
    request.maximum_total_fee_sompi = fee - 1;
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("under-cap");
    let journal = Journal::open(&directory, digest(&request).unwrap()).unwrap();
    let calls = Cell::new(0);
    assert!(
        retain_signed(&journal, &request, &params, &object, &funding, 17, |_| {
            calls.set(calls.get() + 1);
            Err(error("must not sign"))
        })
        .is_err()
    );
    assert_eq!(calls.get(), 0);
    assert!(!directory.join(format!("{STAGE}.intent.json")).exists());
    request.maximum_total_fee_sompi = fee;
    let packet = fresh_packet(&root.path().join("exact-cap"), &params, &key, &object, &funding, &request);
    assert_eq!(packet.fee_sompi, fee);
}

#[test]
fn retained_object_packet_refuses_changed_txid_funding_fee_mass_payload_or_encoding() {
    let (params, key, object, funding, request) = fixture();
    let root = tempfile::tempdir().unwrap();
    let packet = fresh_packet(&root.path().join("signed"), &params, &key, &object, &funding, &request);
    let mut changed = packet.clone();
    changed.transaction_id = Hash64::from_u64_word(88);
    assert!(changed.transaction(&request, &params, &object).is_err());
    let mut changed = packet.clone();
    changed.funding_amount += 1;
    assert!(changed.transaction(&request, &params, &object).is_err());
    let mut changed = packet.clone();
    changed.fee_sompi += 1;
    assert!(changed.transaction(&request, &params, &object).is_err());
    let mut changed = packet.clone();
    changed.compute_mass += 1;
    assert!(changed.transaction(&request, &params, &object).is_err());
    let mut changed = packet.clone();
    changed.native_transaction_hex.push('0');
    assert!(changed.transaction(&request, &params, &object).is_err());
    let other = PalwConsensusObjectV2::ObjectChunk { group: Hash64::from_u64_word(200), index: 0, count: 2, bytes: vec![7; 128] };
    assert!(packet.transaction(&request, &params, &other).is_err());
}

#[test]
fn same_object_txid_is_insufficient_if_signed_mempool_bytes_differ() {
    let (params, key, object, funding, request) = fixture();
    let root = tempfile::tempdir().unwrap();
    let packet = fresh_packet(&root.path().join("signed"), &params, &key, &object, &funding, &request);
    let tx = packet.transaction(&request, &params, &object).unwrap();
    use kaspa_rpc_core::{RpcMempoolEntry, mempool_observation::PoolObservation};
    let inspect = |saved: &Transaction| PoolObservation::signed(&tx, Ok(RpcMempoolEntry::new(0, RpcTransaction::from(saved), false)));
    assert_eq!(inspect(&tx).unwrap(), PoolObservation::Present);
    let mut different = tx.clone();
    let last = different.inputs[0].signature_script.len() - 1;
    different.inputs[0].signature_script[last] ^= 1;
    assert_eq!(different.id(), tx.id(), "ID alone must not authorize another signed serialization");
    assert!(inspect(&different).is_err());
}

#[test]
fn unsigned_object_price_matches_the_ordinary_native_signed_carrier() {
    let (params, key, object, funding, request) = fixture();
    let (mass, fee) = price_carrier_for_params_v1(&params, &object, request.fee_outpoint, &funding).unwrap();
    let tx = key.build_palw_lifecycle_tx(&object, request.fee_outpoint, &funding, fee).unwrap();
    let calc = MassCalculator::new(
        params.mass_per_tx_byte,
        params.mass_per_script_pub_key_byte,
        params.mass_per_sig_op,
        params.storage_mass_parameter,
    );
    assert_eq!(mass, calc.calc_non_contextual_masses(&tx).compute_mass);
    assert_eq!(fee, funding.amount - tx.outputs[0].value);
}

#[test]
fn normal_submit_object_cli_requires_all_journal_review_inputs() {
    use clap::Parser;
    let id = Hash64::from_u64_word(99).to_string();
    let point = format!("{id}:41");
    let base = ["misaka", "palw", "submit-object", "--key-stdin", "--object", "fixture.borsh", "--signing-journal", "private-journal"];
    assert!(crate::Cli::try_parse_from(base).is_err());
    let complete =
        [base.as_slice(), &["--fee-outpoint", &point, "--reviewed-tip", &id, "--maximum-total-fee-sompi", "5000000"]].concat();
    assert!(crate::Cli::try_parse_from(&complete).is_ok());
    let submit = [complete.as_slice(), &["--expected-carrier-txid", &id, "--yes"]].concat();
    assert!(crate::Cli::try_parse_from(submit).is_ok());
    let late =
        [base.as_slice(), &["--fee-outpoint", &point, "--reviewed-tip-file", "pin.fifo", "--maximum-total-fee-sompi", "5000000"]]
            .concat();
    assert!(crate::Cli::try_parse_from(&late).is_ok());
    let conflicting = [late.as_slice(), &["--reviewed-tip", &id]].concat();
    assert!(crate::Cli::try_parse_from(conflicting).is_err());
}
