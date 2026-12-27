//! Local storage boundary tests. No network, selected chain or send permit.
use super::super::{SourceClass, reservation};
use super::fixture;
use crate::palw_tb1_holder::successor_exchange::{
    duty_keys::Intent,
    funding::action_journal::{self, relay},
    retain_once,
};
use kaspa_consensus_core::{
    Hash64,
    mldsa87_primitives::p2pkh_mldsa87_spk,
    tx::{Transaction, UtxoEntry},
};
use kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier;
use std::{fs, io};

#[test]
fn interrupted_key_export_recovers_only_the_reserved_signed_transaction() {
    exercise(true);
}

#[test]
fn relay_outage_preserves_primary_and_can_finish_private_projection() {
    exercise(false);
}

fn exercise(export: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (config, key, terms) = fixture();
    let point = terms.authorized_sources[0];
    let entry = UtxoEntry::new(10_000_000, p2pkh_mldsa87_spk(&terms.payer.as_bytes()), 1, false);
    let h = Hash64::from_u64_word;
    let (grant, worker, action) = (h(34), h(22), h(44));
    let cap = 1_000_000;
    let intent = Intent {
        parent_assignment: h(1),
        parent_authority: h(2),
        generation: 4,
        assignment: h(3),
        seat: 1,
        terms: h(5),
        proposal: vec![1, 2],
    };
    let prepared = prepare_holder_carrier(&config, &key.verification_key, point, &entry, b"journal-test".to_vec(), cap).unwrap();
    let binding = relay::binding(
        terms.genesis,
        terms.consensus_params,
        terms.consensus_schedule,
        worker,
        &intent,
        point,
        &entry,
        cap,
        prepared.unsigned_transaction(),
    )
    .unwrap();
    assert_eq!(
        binding,
        borsh::to_vec(&(
            b"MISAKA/resident-duty-key-funded/v1".as_slice(),
            terms.genesis,
            terms.consensus_params,
            terms.consensus_schedule,
            worker,
            &intent,
            point,
            &entry,
            cap,
            prepared.unsigned_transaction()
        ))
        .unwrap()
    );
    let row = reservation(action, &binding, &[(point, entry.clone())], SourceClass::SpendableNative, &prepared, h(6), 1, 12).unwrap();
    let signed = root.join(format!("funded-action-{action}.signed"));
    let private = root.join(format!("resident-duty-key-funded-{action}.borsh"));
    let outbox = root.join("key-relay");
    fs::create_dir(&outbox).unwrap();
    let name = format!("elected-{grant}-4.key");
    let envelope = outbox.join(&name);
    let encode = |i: &Intent, t: &Transaction| borsh::to_vec(&(b"TB1KRP01", grant, i, t)).unwrap();
    let (tx, result) = relay::sign(
        root,
        action,
        &binding,
        &prepared,
        &key,
        &intent,
        &entry,
        cap,
        || Ok(()),
        || Ok(grant),
        |tx| {
            assert!(!signed.exists() && !private.exists());
            assert!(root.join(format!("elected-key-{action}.basis")).exists());
            assert!(root.join(format!("funded-action-{action}.intent")).exists());
            if export { retain_once(&outbox, &name, &encode(&intent, tx)) } else { Err(io::ErrorKind::PermissionDenied.into()) }
        },
    )
    .unwrap();
    assert_eq!(result.unwrap().is_ok(), export);
    action_journal::require_original(root, action, row.binding, &tx).unwrap();
    let restore = |g, w| relay::restore(root, action, Some(&row), &key.verification_key, &terms, g, w, 4, point);
    let replay = || {
        relay::sign(
            root,
            action,
            &binding,
            &prepared,
            &key,
            &intent,
            &entry,
            cap,
            || Ok(()),
            || panic!("reopened signing"),
            |_| panic!("republished during private replay"),
        )
    };
    let expected = fs::read(&signed).unwrap();
    let body = fs::read(&private).unwrap();
    // Reproduce precisely the files left between the two private writes.
    fs::remove_file(&private).unwrap();
    assert!(restore(grant, h(23)).is_err());
    assert!(!private.exists());
    if export {
        // Simulate the earlier interruption, immediately after relay commit.
        fs::remove_file(&signed).unwrap();
        let original = fs::read(&envelope).unwrap();
        assert_eq!(original, encode(&intent, &tx));
        fs::remove_file(&envelope).unwrap();
        restore(grant, worker).unwrap();
        assert!(replay().is_err());
        let mut altered = tx.clone();
        altered.inputs[0].signature_script[5] ^= 1;
        altered.finalize();
        let mut other = intent.clone();
        other.seat += 1;
        let mut cheaper = tx.clone();
        cheaper.outputs[0].value += 1;
        cheaper.finalize();
        for damaged in [original[..80].to_vec(), encode(&other, &tx), encode(&intent, &altered), encode(&intent, &cheaper)] {
            fs::write(&envelope, damaged).unwrap();
            assert!(restore(grant, worker).is_err());
            assert!(!signed.exists() && !private.exists());
        }
        fs::write(&envelope, original).unwrap();
        assert!(restore(h(35), worker).is_err());
        assert!(restore(grant, h(23)).is_err());
        assert!(relay::restore(root, action, None, &key.verification_key, &terms, grant, worker, 4, point).is_err());
        assert!(!signed.exists() && !private.exists());
    }
    restore(grant, worker).unwrap();
    fs::remove_dir_all(&outbox).unwrap();
    restore(grant, worker).unwrap();
    assert_eq!(fs::read(&signed).unwrap(), expected);
    assert_eq!(fs::read(&private).unwrap(), body);
    let (same, capture) = replay().unwrap();
    assert!(capture.is_none());
    action_journal::require_original(root, action, row.binding, &same).unwrap();
    fs::write(&private, b"conflict").unwrap();
    assert!(restore(grant, worker).is_err());
    assert_eq!(fs::read(&private).unwrap(), b"conflict");
}
