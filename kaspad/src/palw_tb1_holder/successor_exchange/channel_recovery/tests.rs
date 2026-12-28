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

fn launch(queue: &mut Queue, import: u64, now: Instant) -> Option<(Request, usize)> {
    let turn = queue.prepare(import, now)?;
    queue.started(turn, now).unwrap();
    Some((turn.request, turn.peer))
}

#[test]
fn repeated_missing_rows_cannot_restart_rotation_or_bypass_other_leases() {
    let mut queue = Queue::default();
    let first = request(1);
    let next = request(2);
    let now = Instant::now();
    queue.enqueue(first, now);
    queue.enqueue(next, now);
    assert_eq!(launch(&mut queue, 11, now), Some((first, 3)));
    queue.enqueue(first, now);
    assert_eq!(launch(&mut queue, 11, now), Some((next, 0)));
    queue.forget(next);
    assert!(launch(&mut queue, 11, now).is_none());
    assert_eq!(launch(&mut queue, 11, now + RETRY), Some((first, 0)));
    assert_eq!(launch(&mut queue, 11, now + RETRY * 2), Some((first, 1)));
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
    assert!(launch(&mut queue, 12, now).is_none());
    queue.enqueue(request(7), now);
    queue.enqueue(request(7), now + RETRY);
    assert!(launch(&mut queue, 11, now + LIFETIME).is_none());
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
                let (selected, peer) = launch(&mut queue, 11, now + RETRY * pass).unwrap();
                assert_eq!(selected.query, request(n as u64 + 1).query);
                assert!(peer != local && !row[peer] && !round[peer]);
                row[peer] = true;
                round[peer] = true;
            }
        }
        assert!(queue.waiting.is_empty());
    }
}

#[test]
fn three_failed_dials_do_not_rearm_on_reobservation_before_the_original_expiry() {
    let mut queue = Queue::default();
    let row = request(4);
    let start = Instant::now();
    for index in 0..3 {
        let now = start + RETRY * index;
        queue.enqueue(row, now);
        assert_eq!(launch(&mut queue, 11, now).unwrap().0, row);
    }
    assert!(queue.waiting.is_empty());
    let almost = start + LIFETIME - Duration::from_nanos(1);
    for now in [start + 3 * RETRY, almost] {
        queue.enqueue(row, now);
        // Rediscovering the same registration under a different address
        // order must not grant another attempt or change its deadline.
        let mut changed = row;
        changed.peers.swap(0, 1);
        queue.enqueue(changed, now);
        assert!(queue.prepare(11, now).is_none());
    }
    let end = start + LIFETIME;
    assert!(queue.prepare(11, end).is_none());
    queue.enqueue(row, end);
    assert_eq!(launch(&mut queue, 11, end), Some((row, 0)));
}

#[test]
fn a_failed_local_probe_rotates_without_spending_a_remote_seat() {
    let mut queue = Queue::default();
    let start = Instant::now();
    let a = request(4);
    let b = request(5);
    queue.enqueue(a, start);
    queue.enqueue(b, start);
    let probe = queue.prepare(11, start).unwrap();
    // No started() callback after a failed selected read or permit reservation.
    assert_eq!(launch(&mut queue, 11, start + INTERVAL).unwrap().0, b);
    let now = start + 2 * INTERVAL;
    let retry = queue.prepare(11, now).unwrap();
    assert_eq!(probe, retry);
    queue.started(retry, now).unwrap();
    assert!(queue.started(probe, now).is_err());
    queue.forget(b);
    assert!(queue.prepare(11, now + RETRY - Duration::from_nanos(1)).is_none());
    assert_eq!(launch(&mut queue, 11, now + RETRY), Some((a, 0)));
    let stale = queue.prepare(11, now + 2 * RETRY).unwrap();
    queue.enqueue(Request { import: 12, ..a }, now + 2 * RETRY);
    assert!(queue.started(stale, now + 2 * RETRY).is_err());
    assert_eq!(queue.prepare(12, now + 2 * RETRY).unwrap().attempts, 0);
}

#[test]
fn request_expiry_also_bounds_connection_and_a_late_attempt_keeps_its_spacing() {
    let mut queue = Queue::default();
    let start = Instant::now();
    let row = request(1);
    queue.enqueue(row, start);
    let end = start + LIFETIME;
    let now = end - INTERVAL;
    let turn = queue.prepare(11, now).unwrap();
    queue.started(turn, now).unwrap();
    assert!(turn.live(now).is_ok());
    assert_eq!(turn.live(end).unwrap_err().kind(), io::ErrorKind::TimedOut);
    queue.enqueue(row, end);
    assert!(queue.prepare(11, end).is_none());
    queue.enqueue(row, now + RETRY);
    let new = queue.prepare(11, now + RETRY).unwrap();
    assert!(queue.started(turn, now + RETRY).is_err());
    assert_eq!(new.expires, now + RETRY + LIFETIME);
    queue.started(new, now + RETRY).unwrap();
}

#[test]
fn full_opening_queue_yields_slots_to_later_assignments_during_repeated_observations() {
    let mut queue = Queue::default();
    let start = Instant::now();
    let mut visits = [0usize; LIMIT + 8];
    for i in 0..(visits.len() * 3) {
        let now = start + INTERVAL * i as u32;
        for id in 0..visits.len() { queue.enqueue(request(id as u64 + 1), now); }
        assert!(queue.waiting.len() <= LIMIT);
        let (sent, _) = launch(&mut queue, 11, now).unwrap();
        let index = (0..visits.len()).find(|&j| request(j as u64 + 1) == sent).unwrap();
        visits[index] += 1;
        assert!(visits[index] <= 3);
    }
    assert_eq!(visits, [3; LIMIT + 8]);
    assert!(queue.waiting.is_empty());
    queue.enqueue(Request { import: 12, ..request(1) }, start + LIFETIME - INTERVAL);
    assert!(queue.completed.is_empty());
    assert!(queue.prepare(12, start + LIFETIME - INTERVAL).is_some());
}
