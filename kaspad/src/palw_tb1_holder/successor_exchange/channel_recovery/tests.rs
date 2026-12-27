use super::*;
use kaspa_consensus_core::palw_tb1::common_keys::channel_commitment;

const KEY: [u8; KEY_BYTES] = [7; KEY_BYTES];

fn request(id: u64) -> Request {
    Request {
        query: Query {
            assignment: Hash64::from_u64_word(id),
            block: Hash64::from_u64_word(91),
            seat: 2,
            purpose: 1,
            commitment: channel_commitment(&KEY),
        },
        import: 11,
        peers: std::array::from_fn(|i| SocketAddr::from(([127, 0, 0, 1], 9100 + i as u16))),
        local: 2,
    }
}

#[test]
fn repeated_missing_rows_cannot_restart_rotation_or_bypass_other_leases() {
    let mut queue = Queue::default();
    let first = request(1);
    let next = request(2);
    let now = Instant::now();
    queue.enqueue(first, now);
    queue.enqueue(next, now);
    assert_eq!(queue.take(11, now), Some((first, 3)));
    queue.enqueue(first, now);
    assert_eq!(queue.take(11, now), Some((next, 0)));
    queue.forget(next);
    assert!(queue.take(11, now).is_none());
    assert_eq!(queue.take(11, now + RETRY), Some((first, 0)));
    assert_eq!(queue.take(11, now + RETRY * 2), Some((first, 1)));
    assert!(queue.waiting.is_empty());
}

#[test]
fn bounded_queue_drops_stale_imports_and_expired_originals() {
    let now = Instant::now();
    let mut queue = Queue::default();
    for id in 1..=LIMIT + 2 {
        queue.enqueue(request(id as u64), now);
    }
    assert_eq!(queue.waiting.len(), LIMIT);
    assert!(queue.take(12, now).is_none());
    queue.enqueue(request(7), now);
    queue.enqueue(request(7), now + RETRY);
    assert!(queue.take(11, now + LIFETIME).is_none());
}

#[test]
fn only_opted_in_configured_routes_can_queue_public_requests() {
    let old: Settings = serde_json::from_str(r#"{"listen":"127.0.0.1:9102","endpoints":{}}"#).unwrap();
    let r = request(4);
    let enqueue = |s: &Settings, peers| s.request_channel(r.query, r.import, peers, r.local);
    assert!(!enqueue(&old, r.peers).unwrap());
    let Settings::Follow(mut directory) = old else { panic!() };
    directory.recover_channel_openings = true;
    for (i, peer) in r.peers.into_iter().enumerate() {
        if i != r.local {
            directory.endpoints.insert(Hash64::from_u64_word(i as u64 + 1), peer);
        }
    }
    let active = Settings::Follow(directory);
    let mut changed = r.peers;
    changed[1].set_port(9999);
    assert!(enqueue(&active, changed).is_err());
    changed = r.peers;
    changed.swap(1, r.local);
    assert!(enqueue(&active, changed).is_err());
    assert!(enqueue(&active, r.peers).unwrap());
    assert_eq!(active.queue().unwrap().waiting.len(), 1);
    Worker::default().cancel(&active);
    assert!(active.queue().unwrap().waiting.is_empty());
}

#[test]
fn a_stale_or_uncommitted_reply_cannot_publish_a_key() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let query = request(3).query;
    assert!(install(root, query, &[8; KEY_BYTES], || panic!("mismatch before ledger work")).is_err());
    assert!(install(root, query, &KEY, || Err(io::ErrorKind::WouldBlock.into())).is_err());
    assert!(cached(root, query).unwrap().is_none());
    install(root, query, &KEY, || Ok(())).unwrap();
    install(root, query, &KEY, || Ok(())).unwrap();
    let restored: [u8; KEY_BYTES] = super::super::read_configuration(&root.join(cache_name(query))).unwrap();
    assert_eq!(restored, KEY);
    assert_eq!(std::fs::read_dir(root).unwrap().count(), 1);
}

#[test]
fn corrupted_or_linked_cache_is_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let query = request(4).query;
    let path = root.join(cache_name(query));
    std::fs::write(&path, [1; KEY_BYTES]).unwrap();
    assert!(install(root, query, &KEY, || Ok(())).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), vec![1; KEY_BYTES]);
    let other = request(9).query;
    let second = Query { commitment: channel_commitment(&[8; KEY_BYTES]), ..other };
    let link = root.join(cache_name(second));
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(install(root, second, &[8; KEY_BYTES], || Ok(())).is_err());
    assert!(link.is_symlink());
}

#[test]
fn overlapping_old_and_new_rosters_rotate_without_dialing_self() {
    let now = Instant::now();
    for local in 0..4 {
        let mut queue = Queue::default();
        for id in 1..=3 {
            queue.enqueue(Request { local, ..request(id) }, now);
        }
        let mut tried = [[false; 4]; 3];
        for pass in 0..3 {
            let mut round = [false; 4];
            for (n, row) in tried.iter_mut().enumerate() {
                let (selected, peer) = queue.take(11, now + RETRY * pass).unwrap();
                assert_eq!(selected.query, request(n as u64 + 1).query);
                assert!(peer != local && !row[peer] && !round[peer]);
                row[peer] = true;
                round[peer] = true;
            }
        }
        assert!(queue.waiting.is_empty());
    }
}
