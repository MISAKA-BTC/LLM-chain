//! TX07. Synthetic outpoints and unsigned carriers only.
use super::{LOCK_LEN, LOCK_TAG, LockPolicy, Request};
use crate::{
    Hash64,
    constants::{MAX_SOMPI, MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    mldsa87_primitives::p2pkh_mldsa87_spk,
    subnets::{SUBNETWORK_ID_NATIVE, SUBNETWORK_ID_PALW_LIFECYCLE},
    tx::{PopulatedTransaction, Transaction, TransactionInput, TransactionOutpoint, TransactionOutput, UtxoEntry},
};
use std::io::ErrorKind;

fn fixture() -> (LockPolicy, Request, Transaction, Vec<UtxoEntry>) {
    let id = Hash64::from_u64_word;
    let policy = LockPolicy {
        network: id(1),
        genesis: id(2),
        tx_profile: id(3),
        activation_daa: 10,
        service: id(4),
        asset: id(5),
        destination: id(6),
        escrow: id(7),
        max_amount: 100,
        max_pending: 3,
        max_rows: 5,
        max_bytes: 65_536,
    };
    let source = TransactionOutpoint::new(id(12), 3);
    let fee = TransactionOutpoint::new(id(12), 4);
    let request = Request {
        network: policy.network,
        genesis: policy.genesis,
        owner: id(13),
        asset: policy.asset,
        amount: 17,
        destination: policy.destination,
        nonce: 9,
        source: Request::source_id(&source),
        policy: policy.id(),
    };
    let payer = p2pkh_mldsa87_spk(&request.owner.as_bytes());
    let tx = Transaction::new(
        TX_VERSION,
        [source, fee].into_iter().map(|point| TransactionInput::new(point, vec![], MAX_TX_IN_SEQUENCE_NUM, 1)).collect(),
        vec![TransactionOutput::new(17, policy.escrow_script()), TransactionOutput::new(8, payer.clone())],
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        request.payload().unwrap(),
    );
    let entries = vec![UtxoEntry::new(17, payer.clone(), 11, false), UtxoEntry::new(10, payer, 12, false)];
    (policy, request, tx, entries)
}

fn refused(change: impl FnOnce(&mut Transaction, &mut Vec<UtxoEntry>)) {
    let (policy, _, mut tx, mut entries) = fixture();
    change(&mut tx, &mut entries);
    tx.finalize();
    let populated = PopulatedTransaction::new(&tx, entries);
    assert_eq!(policy.inspect(&populated).unwrap_err().kind(), ErrorKind::InvalidInput);
    assert_eq!(policy.open(&populated).unwrap_err().kind(), ErrorKind::InvalidInput);
}

#[test]
fn tx07_unsigned_inspection_never_authenticates_either_input() {
    let (policy, request, mut tx, entries) = fixture();
    for outputs in [2, 1] {
        tx.outputs.truncate(outputs);
        tx.finalize();
        let populated = PopulatedTransaction::new(&tx, entries.clone());
        assert_eq!(policy.inspect(&populated).unwrap(), request);
        assert_eq!(policy.open(&populated).unwrap_err().kind(), ErrorKind::PermissionDenied);
    }
}

#[test]
fn tx07_payload_has_one_exact_lifecycle_encoding() {
    let (_, request, tx, _) = fixture();
    assert_eq!(LOCK_LEN, 480);
    assert_eq!(LOCK_TAG, b"MXLOCK01");
    assert_eq!(tx.payload.len(), 480);
    assert_eq!(&tx.payload[..8], LOCK_TAG);
    assert_eq!(borsh::from_slice::<Request>(&tx.payload[8..]).unwrap(), request);
    refused(|tx, _| tx.subnetwork_id = SUBNETWORK_ID_NATIVE);
    refused(|tx, _| tx.payload[0] ^= 1);
    refused(|tx, _| tx.payload.truncate(479));
    refused(|tx, _| tx.payload.push(0));
    for amount in [0, u128::from(MAX_SOMPI) + 1, u128::MAX] {
        assert!(Request { amount, ..request }.payload().is_err());
    }
}

#[test]
fn tx07_policy_and_request_bind_every_external_domain() {
    let (policy, request, tx, entries) = fixture();
    assert!(policy.valid() && policy.matches(&request));
    let other = Hash64::from_u64_word(42);
    for alternate in [
        LockPolicy { tx_profile: other, ..policy },
        LockPolicy { activation_daa: 11, ..policy },
        LockPolicy { service: other, ..policy },
        LockPolicy { escrow: other, ..policy },
        LockPolicy { max_amount: 101, ..policy },
        LockPolicy { max_pending: 4, ..policy },
        LockPolicy { max_rows: 6, ..policy },
        LockPolicy { max_bytes: 65_537, ..policy },
    ] {
        assert!(alternate.valid());
        assert_ne!(alternate.id(), policy.id());
        assert_ne!(alternate.profile_id(), policy.profile_id());
        assert!(!alternate.matches(&request));
        assert!(alternate.inspect(&PopulatedTransaction::new(&tx, entries.clone())).is_err());
    }
    for wrong in [
        Request { network: other, ..request },
        Request { genesis: other, ..request },
        Request { asset: other, ..request },
        Request { destination: other, ..request },
        Request { owner: policy.escrow, ..request },
        Request { amount: 101, ..request },
        Request { policy: policy.profile_id(), ..request },
    ] {
        assert_ne!(wrong.id().unwrap(), request.id().unwrap());
        assert!(!policy.matches(&wrong));
        refused(|tx, _| tx.payload = wrong.payload().unwrap());
    }
    assert!(policy.matches(&Request { amount: 100, ..request }));
    assert_ne!(Request { nonce: 10, ..request }.id().unwrap(), request.id().unwrap());
}

#[test]
fn tx07_policy_bounds_cover_the_summary_rows_and_indexes() {
    let (policy, request, _, _) = fixture();
    let floor = 640 + u64::from(policy.max_rows) * 1280;
    assert!(LockPolicy { max_bytes: floor, max_pending: policy.max_rows, ..policy }.valid());
    for invalid in [
        LockPolicy { service: Hash64::default(), ..policy },
        LockPolicy { escrow: policy.destination, ..policy },
        LockPolicy { activation_daa: 0, ..policy },
        LockPolicy { activation_daa: u64::MAX, ..policy },
        LockPolicy { max_amount: 0, ..policy },
        LockPolicy { max_amount: MAX_SOMPI + 1, ..policy },
        LockPolicy { max_pending: 0, ..policy },
        LockPolicy { max_pending: policy.max_rows + 1, ..policy },
        LockPolicy { max_bytes: floor - 1, ..policy },
    ] {
        assert!(!invalid.valid());
        assert!(!invalid.matches(&Request { policy: invalid.id(), ..request }));
    }
}

#[test]
fn tx07_lock_consumes_one_exact_source_and_a_distinct_owner_fee_input() {
    let (_, request, tx, _) = fixture();
    let source = tx.inputs[0].previous_outpoint;
    for other in [tx.inputs[1].previous_outpoint, TransactionOutpoint::new(Hash64::from_u64_word(99), source.index)] {
        let alias = Request { source: Request::source_id(&other), ..request };
        assert_ne!(alias.source, request.source);
        assert_ne!(alias.id().unwrap(), request.id().unwrap());
        refused(|tx, _| tx.payload = alias.payload().unwrap());
    }
    refused(|tx, _| tx.inputs[1].previous_outpoint = source);
    refused(|tx, _| tx.inputs.swap(0, 1));
    refused(|tx, entries| {
        tx.inputs.truncate(1);
        entries.truncate(1);
    });
    refused(|tx, entries| {
        tx.inputs.push(TransactionInput::new(TransactionOutpoint::new(source.transaction_id, 5), vec![], MAX_TX_IN_SEQUENCE_NUM, 1));
        entries.push(entries[1].clone());
    });
    refused(|tx, _| tx.payload = Request { owner: Hash64::from_u64_word(42), ..request }.payload().unwrap());
    for index in [0, 1] {
        refused(|_, entries| entries[index].script_public_key = p2pkh_mldsa87_spk(&[42; 64]));
    }
    refused(|tx, entries| {
        tx.outputs.truncate(1);
        entries[1].amount = 0;
    });
    refused(|tx, entries| {
        entries[0].amount += 1;
        tx.outputs[0].value += 1;
    });
}

#[test]
fn tx07_escrow_is_exact_and_only_positive_owner_change_below_the_fee_input_is_allowed() {
    refused(|tx, _| tx.outputs.clear());
    refused(|tx, _| tx.outputs.swap(0, 1));
    refused(|tx, _| tx.outputs.push(tx.outputs[1].clone()));
    refused(|tx, _| tx.outputs[0].script_public_key = p2pkh_mldsa87_spk(&[42; 64]));
    for value in [16, 18] {
        refused(|tx, _| tx.outputs[0].value = value);
    }
    refused(|tx, _| tx.outputs[1].script_public_key = p2pkh_mldsa87_spk(&[42; 64]));
    for change in [0, 10, 11] {
        refused(|tx, _| tx.outputs[1].value = change);
    }
}
