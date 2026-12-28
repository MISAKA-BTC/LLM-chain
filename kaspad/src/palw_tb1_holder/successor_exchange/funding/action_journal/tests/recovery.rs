use super::*;

#[test]
fn torn_intent_never_calls_signer_again_or_blocks_an_independent_input() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (_, prepared) = fixture();
    let action = Hash64::from_u64_word(41);
    let binding = Hash64::from_bytes(digest(b"order"));
    let state = || original_state(root, action, binding);
    assert!(matches!(state().unwrap(), OriginalState::Unsigned));
    let result = sign_using(
        root,
        action,
        b"order",
        "payment.borsh",
        false,
        &prepared,
        || Ok(()),
        || Ok(()),
        || Err(io::Error::other("interrupted signing operation")),
    );
    assert!(result.is_err());
    assert!(matches!(state().unwrap(), OriginalState::IntentOnly));
    let retry = || {
        sign_using(
            root,
            action,
            b"order",
            "payment.borsh",
            false,
            &prepared,
            || panic!("uncertain intent reached funding"),
            || panic!("uncertain intent reached reservation"),
            || panic!("uncertain intent reached signer"),
        )
    };
    assert!(retry().is_err());
    let intent = root.join(format!("funded-action-{action}.intent"));
    std::fs::remove_file(&intent).unwrap();
    assert!(state().is_err());
    assert!(retry().is_err());
    std::fs::write(&intent, [1; 12]).unwrap();
    assert!(retry().is_err());
    let (key, other) = fixture_for_output(2);
    let tx = sign_reserved(root, Hash64::from_u64_word(42), b"other", "other.borsh", &other, &key, || Ok(())).unwrap();
    assert_eq!(reserve_send(root, &tx, 100).unwrap(), SendPermit::Ready);
    assert!(retry().is_err());
}

#[test]
fn only_the_verified_private_original_can_complete_a_missing_projection() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let action = Hash64::from_u64_word(43);
    let binding = Hash64::from_bytes(digest(b"order"));
    let (key, prepared) = fixture();
    let tx = sign_reserved(root, action, b"order", "member", &prepared, &key, || Ok(())).unwrap();
    let replay = || {
        sign_using(
            root,
            action,
            b"order",
            "member",
            false,
            &prepared,
            || Ok(()),
            || Ok(()),
            || panic!("projection repair reached signer"),
        )
    };
    let path = root.join("member");
    let wire = borsh::to_vec(&tx).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(borsh::to_vec(&replay().unwrap()).unwrap(), wire);
    assert_eq!(std::fs::read(&path).unwrap(), wire);
    assert!(matches!(original_state(root, action, binding).unwrap(), OriginalState::Signed(_)));
    std::fs::write(&path, &wire[..13]).unwrap();
    assert!(replay().is_err());
    assert!(require_original(root, action, binding, &tx).is_err());
    let mut changed = tx.clone();
    changed.inputs[0].signature_script[9] ^= 1;
    assert_eq!(tx.id(), changed.id());
    std::fs::write(&path, borsh::to_vec(&changed).unwrap()).unwrap();
    std::fs::write(root.join(format!("funded-action-{action}.signed")), signed_record(&changed).unwrap()).unwrap();
    assert!(require_original(root, action, binding, &changed).is_err());
    assert!(replay().is_err());
}

#[test]
fn unknown_group_attempt_survives_partial_timestamp_and_only_exact_order_retries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let h = Hash64::from_u64_word;
    let binding = Hash64::from_bytes(digest(b"group"));
    let txs = [1u32, 2].map(|n| {
        let (key, carrier) = fixture_for_output(n);
        sign_reserved(root, h(u64::from(n)), b"group", &format!("member-{n}"), &carrier, &key, || Ok(())).unwrap()
    });
    let members = [&txs[0], &txs[1]];
    let reserve = |at, parent| reserve_group_at(root, &members, at, 2, parent, "selected-packet");
    assert_eq!(reserve(500, h(100)).unwrap(), SendPermit::Ready);
    let witness = Hash64::from_bytes(digest(&borsh::to_vec(members[1]).unwrap()));
    let projection = root.join(format!("funded-send-{witness}-0"));
    std::fs::remove_file(&projection).unwrap();
    for id in [1, 2] {
        assert!(matches!(original_state(root, h(id), binding).unwrap(), OriginalState::DispatchUnknown(_)));
    }
    assert!(!group_ready(root, &txs, 1499).unwrap());
    assert_eq!(reserve(1499, h(101)).unwrap(), SendPermit::Backoff);
    assert!(!projection.exists());
    assert!(reserve_group_at(root, &[members[1], members[0]], 1500, 2, h(102), "selected-packet").is_err());
    assert!(reserve_group_at(root, &members[..1], 1500, 2, h(102), "selected-packet").is_err());
    assert!(reserve_group_at(root, &members, 1500, 2, h(102), "different-packet").is_err());
    let mut altered = members[1].clone();
    altered.inputs[0].signature_script[8] ^= 1;
    assert!(reserve_group_at(root, &[members[0], &altered], 1500, 2, h(102), "selected-packet").is_err());
    assert_eq!(reserve(1500, h(102)).unwrap(), SendPermit::Ready);
    assert_eq!(std::fs::read(&projection).unwrap(), 500u64.to_le_bytes());
    for at in [3500, 7500, 15500] {
        assert_eq!(reserve(at, h(103)).unwrap(), SendPermit::Ready);
    }
    assert_eq!(reserve(u64::MAX, h(104)).unwrap(), SendPermit::Exhausted);
    assert_eq!(timestamp_count(root), 2 * MAX_SENDS);
    std::fs::write(&projection, 42u64.to_le_bytes()).unwrap();
    assert!(reserve(u64::MAX, h(105)).is_err());
    let (key, other) = fixture_for_output(3);
    assert_eq!(reserve_send(root, &other.sign(&key).unwrap(), u64::MAX).unwrap(), SendPermit::Ready);
}

#[test]
fn interrupted_member_pins_only_complete_under_the_original_group() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let a = fixture();
    let b = fixture_for_output(1);
    let a = a.1.sign(&a.0).unwrap();
    let b = b.1.sign(&b.0).unwrap();
    let reserve = || reserve_group(root, &[&a, &b], 10, 2);
    assert_eq!(reserve().unwrap(), SendPermit::Ready);
    // Reconstruct the prefix before the second pin and the send decision.
    for item in std::fs::read_dir(root).unwrap() {
        let item = item.unwrap();
        if item.file_name().to_string_lossy() != format!("funded-member-{}", a.id()) {
            std::fs::remove_file(item.path()).unwrap();
        }
    }
    assert!(reserve_send(root, &a, 10).is_err());
    assert!(reserve_group(root, &[&b, &a], 10, 2).is_err());
    assert_eq!(timestamp_count(root), 0);
    assert_eq!(reserve().unwrap(), SendPermit::Ready);
    assert_eq!(timestamp_count(root), 2);
}

#[test]
fn dispatch_pin_prevents_recreating_a_lost_signing_directory_entry() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let action = Hash64::from_u64_word(44);
    let (key, prepared) = fixture();
    let tx = sign_reserved(root, action, b"order", "member", &prepared, &key, || Ok(())).unwrap();
    assert_eq!(reserve_send_at(root, &tx, 51, Hash64::from_u64_word(72), "holder").unwrap(), SendPermit::Ready);
    for kind in ["intent", "guard", "signed", "witness"] {
        std::fs::remove_file(root.join(format!("funded-action-{action}.{kind}"))).unwrap();
    }
    std::fs::remove_file(root.join("member")).unwrap();
    let result = sign_using(
        root,
        action,
        b"order",
        "member",
        false,
        &prepared,
        || panic!("dispatch lost original"),
        || panic!("dispatch lost reservation"),
        || panic!("dispatch reached signer"),
    );
    assert!(result.unwrap_err().to_string().contains("SigningStateUncertain"));
    assert_eq!(timestamp_count(root), 1);
}

#[test]
fn restore_preexisting_signed_format_and_freeze_legacy_attempt_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let action = Hash64::from_u64_word(45);
    let binding = Hash64::from_bytes(digest(b"old-binding"));
    let (key, prepared) = fixture();
    let tx = prepared.sign(&key).unwrap();
    std::fs::write(root.join(format!("funded-action-{action}.intent")), binding.as_byte_slice()).unwrap();
    std::fs::write(root.join(format!("funded-action-{action}.signed")), signed_record(&tx).unwrap()).unwrap();
    let witness = Hash64::from_bytes(digest(&borsh::to_vec(&tx).unwrap()));
    let first = root.join(format!("funded-send-{witness}-0"));
    std::fs::write(&first, 5u64.to_le_bytes()).unwrap();
    assert!(matches!(original_state(root, action, binding).unwrap(), OriginalState::DispatchUnknown(_)));
    assert_eq!(reserve_send(root, &tx, 1004).unwrap(), SendPermit::Backoff);
    assert_eq!(reserve_send(root, &tx, 1005).unwrap(), SendPermit::Ready);
    std::fs::write(&first, 1u64.to_le_bytes()).unwrap();
    assert!(reserve_send(root, &tx, 3005).is_err());
    assert!(require_original(root, action, binding, &tx).is_err());
    assert_eq!(timestamp_count(root), 2);
}

#[test]
fn concurrent_identical_pre_sign_decision_has_one_winner() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let action = Hash64::from_u64_word(102);
    let (_, prepared) = fixture();
    let binding = digest(b"intent");
    let result = sign_using(
        root,
        action,
        b"intent",
        "member",
        false,
        &prepared,
        || decide_once(root, &format!("funded-action-{action}.intent"), &binding),
        || panic!("second writer tried to reserve"),
        || panic!("second writer tried to sign"),
    );
    assert!(result.unwrap_err().to_string().contains("SigningStateUncertain"));
    assert!(matches!(original_state(root, action, Hash64::from_bytes(binding)).unwrap(), OriginalState::IntentOnly));
    assert!(!root.join("member").exists());
}

#[test]
fn separate_sponsor_cannot_refund_a_lost_holder_attempt() {
    let tmp = tempfile::tempdir().unwrap();
    let signer = tempfile::tempdir().unwrap();
    let (root, private) = (tmp.path(), signer.path());
    let (key, prepared) = fixture();
    let action = Hash64::from_u64_word(54);
    let binding = Hash64::from_bytes(digest(b"separate"));
    let tx = sign_reserved(private, action, b"separate", "sponsor", &prepared, &key, || Ok(())).unwrap();
    forward(root, private, &tx, false).unwrap();
    assert!(forward(root, private, &tx, true).is_err());
    assert_eq!(reserve_send_at(root, &tx, 1000, Hash64::from_u64_word(7), "holder").unwrap(), SendPermit::Ready);
    forward(root, private, &tx, true).unwrap();
    assert!(matches!(original_state(private, action, binding).unwrap(), OriginalState::DispatchUnknown(_)));
    let empty = tempfile::tempdir().unwrap();
    assert!(forward(empty.path(), private, &tx, false).is_err());
}
