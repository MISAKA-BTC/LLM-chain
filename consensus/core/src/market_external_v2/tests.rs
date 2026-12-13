//! TX09. Synthetic outpoints and unsigned carriers only.
use super::{LOCK_LEN, LOCK_TAG, PayoutPolicy, Request};
use crate::{
    Hash64,
    constants::{MAX_SOMPI, MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    mldsa87_primitives::p2pkh_mldsa87_spk,
    subnets::{SUBNETWORK_ID_NATIVE, SUBNETWORK_ID_PALW_LIFECYCLE},
    tx::{PopulatedTransaction, Transaction, TransactionInput, TransactionOutpoint, TransactionOutput, UtxoEntry},
};
use std::io::ErrorKind;

fn fixture() -> (PayoutPolicy, Request, Transaction, Vec<UtxoEntry>) {
    let id = Hash64::from_u64_word;
    let policy = PayoutPolicy {
        network: id(1),
        genesis: id(2),
        tx_profile: id(3),
        activation_daa: 10,
        service: id(4),
        asset: id(5),
        destination: id(6),
        escrow: id(7),
        owner: id(13),
        max_lock_fee: 10,
        max_payout_fee: 7,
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
fn tx09_unsigned_inspection_never_authenticates_either_input() {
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
fn tx09_payload_has_one_exact_lifecycle_encoding() {
    let (_, request, tx, _) = fixture();
    assert_eq!(LOCK_LEN, 480);
    assert_eq!(LOCK_TAG, b"MXLOCK02");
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
fn tx09_policy_and_request_bind_every_external_domain() {
    let (policy, request, tx, entries) = fixture();
    assert!(policy.valid() && policy.matches(&request));
    let other = Hash64::from_u64_word(42);
    for alternate in [
        PayoutPolicy { owner: other, ..policy },
        PayoutPolicy { max_lock_fee: 9, ..policy },
        PayoutPolicy { max_payout_fee: 9, ..policy },
        PayoutPolicy { tx_profile: other, ..policy },
        PayoutPolicy { activation_daa: 11, ..policy },
        PayoutPolicy { service: other, ..policy },
        PayoutPolicy { escrow: other, ..policy },
        PayoutPolicy { max_amount: 101, ..policy },
        PayoutPolicy { max_pending: 4, ..policy },
        PayoutPolicy { max_rows: 6, ..policy },
        PayoutPolicy { max_bytes: 65_537, ..policy },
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
fn tx09_policy_bounds_cover_the_summary_rows_and_indexes() {
    let (policy, request, _, _) = fixture();
    let floor = 768 + u64::from(policy.max_rows) * 2048;
    assert!(PayoutPolicy { max_bytes: floor, max_pending: policy.max_rows, ..policy }.valid());
    for invalid in [
        PayoutPolicy { service: Hash64::default(), ..policy },
        PayoutPolicy { escrow: policy.destination, ..policy },
        PayoutPolicy { activation_daa: 0, ..policy },
        PayoutPolicy { activation_daa: u64::MAX, ..policy },
        PayoutPolicy { owner: policy.destination, ..policy },
        PayoutPolicy { owner: policy.escrow, ..policy },
        PayoutPolicy { max_lock_fee: 0, ..policy },
        PayoutPolicy { max_payout_fee: 0, ..policy },
        PayoutPolicy { max_amount: 0, ..policy },
        PayoutPolicy { max_amount: MAX_SOMPI + 1, ..policy },
        PayoutPolicy { max_pending: 0, ..policy },
        PayoutPolicy { max_pending: policy.max_rows + 1, ..policy },
        PayoutPolicy { max_bytes: floor - 1, ..policy },
    ] {
        assert!(!invalid.valid());
        assert!(!invalid.matches(&Request { policy: invalid.id(), ..request }));
    }
}

#[test]
fn tx09_lock_consumes_one_exact_source_and_a_distinct_owner_fee_input() {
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
fn tx09_escrow_is_exact_and_only_positive_owner_change_below_the_fee_input_is_allowed() {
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

#[test]
fn tx09_payout_binds_both_outpoints_recipient_amount_fee_and_prefix() {
    use super::{LockRow, PAY_LEN, PAY_TAG, Payout, Prefix};
    let (p, r, lock, _) = fixture();
    let h = Hash64::from_u64_word;
    let row = LockRow {
        request: r,
        source_tx: h(12),
        source_index: 3,
        fee_tx: h(12),
        fee_index: 4,
        fee: 2,
        intent_tx: lock.id(),
        block: h(23),
        daa: 20,
        paid: None,
    };
    let pay = Payout { policy: p.id(), request: r.id().unwrap(), source: r.source, prefix: Prefix { block: h(24), root: h(25) } };
    let bytes = pay.payload().unwrap();
    assert_eq!(bytes.len(), PAY_LEN);
    assert_eq!(&bytes[..8], PAY_TAG);
    assert_eq!(Payout::parse(&bytes).unwrap(), pay);
    assert!(Payout::parse(&bytes[..327]).is_err());
    assert!(Payout::parse(&[bytes.as_slice(), &[0]].concat()).is_err());
    assert!(Payout::parse(&lock.payload).is_err());
    let old: crate::market_external_v1::Request = borsh::from_slice(&lock.payload[8..]).unwrap();
    assert_ne!(old.id().unwrap(), pay.request);
    let tx = Transaction::new(
        TX_VERSION,
        [TransactionOutpoint::new(lock.id(), 0), TransactionOutpoint::new(h(26), 5)]
            .into_iter()
            .map(|pt| TransactionInput::new(pt, vec![], MAX_TX_IN_SEQUENCE_NUM, 1))
            .collect(),
        vec![TransactionOutput::new(17, p2pkh_mldsa87_spk(&p.destination.as_bytes())), TransactionOutput::new(4, p.escrow_script())],
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        bytes,
    );
    let entries = vec![UtxoEntry::new(17, p.escrow_script(), 20, false), UtxoEntry::new(10, p.escrow_script(), 13, false)];
    let populated = PopulatedTransaction::new(&tx, entries.clone());
    assert_eq!(p.inspect_payout(&populated, &row).unwrap(), pay);
    assert_eq!(p.open_payout(&populated, &row).unwrap_err().kind(), ErrorKind::PermissionDenied);
    for i in 0..12 {
        let mut altered = tx.clone();
        let mut coins = entries.clone();
        match i {
            0 => altered.inputs[0].previous_outpoint.index = 1,
            1 => altered.inputs[1].previous_outpoint = TransactionOutpoint::new(lock.id(), 0),
            2 => altered.outputs[0].value -= 1,
            3 => altered.outputs[0].script_public_key = p.escrow_script(),
            4 => altered.outputs[1].value = 2,
            5 => altered.outputs[1].value = 10,
            6 => altered.outputs[1].script_public_key = p2pkh_mldsa87_spk(&p.owner.as_bytes()),
            7 => altered.payload[72] ^= 1,
            8 => altered.payload[136] ^= 1,
            9 => coins[0].block_daa_score += 1,
            10 => coins[1].script_public_key = p2pkh_mldsa87_spk(&p.owner.as_bytes()),
            _ => altered.subnetwork_id = SUBNETWORK_ID_NATIVE,
        }
        altered.finalize();
        assert!(p.inspect_payout(&PopulatedTransaction::new(&altered, coins), &row).is_err());
    }
}
