use super::*;

fn id(n: u8) -> Hash64 {
    Hash64::from_bytes([n; 64])
}

fn pos(block: u8, daa: u64) -> Position {
    Position { block: id(block), index: 0, daa }
}

fn base() -> State {
    let owner = AccountPolicy { owner: id(1), generation: 7, key_commitment: id(2), require_both_for_spend: true };
    State::new(owner, Rules { binding: id(3), wait: 3, max_lifetime: 8 }, 12).unwrap()
}

fn request() -> Request {
    Request { id: id(4), binding: id(3), generation: 7, nonce: 12, successor_key: id(5), expires: 18 }
}

fn cancel(accepted: Position) -> Operation {
    Operation::Cancel { id: request().id, accepted }
}

fn finish(accepted: Position) -> Operation {
    Operation::Finalize { id: request().id, accepted }
}

/// An exact operation at a specific selected position, not a cryptographic verifier.
struct Fixture(Position, Operation);

impl Authority for Fixture {
    fn request(&self, _: &State, at: Position, r: &Request) -> bool {
        self.0 == at && self.1 == Operation::Request(*r)
    }

    fn cancel(&self, _: &State, at: Position, p: &Pending) -> bool {
        self.0 == at && self.1 == cancel(p.accepted)
    }

    fn finalize(&self, _: &State, at: Position, p: &Pending) -> bool {
        self.0 == at && self.1 == finish(p.accepted)
    }
}

fn plan(state: &State, at: Position, op: Operation) -> Result<Change, Error> {
    state.plan(at, op, &Fixture(at, op))
}

fn roundtrip(state: State, at: Position, op: Operation) -> State {
    let change = plan(&state, at, op).unwrap();
    let mut copy = state;
    change.apply(at, &mut copy).unwrap();
    let result = copy;
    assert_eq!(change.apply(at, &mut copy), Err(Error::Stale));
    assert_eq!(copy, result);
    change.undo(at, &mut copy).unwrap();
    assert_eq!(change.undo(at, &mut copy), Err(Error::Stale));
    assert_eq!(copy, state);
    result
}

fn accept(at: Position, earliest: u64) -> State {
    let state = roundtrip(base(), at, Operation::Request(request()));
    assert_eq!(state.next_nonce(), 13);
    assert_eq!(state.original(), base().original());
    assert_eq!(state.successor(), None);
    assert_eq!(state.pending_at(at.daa).unwrap(), Some(Pending { request: request(), accepted: at, earliest }));
    state
}

#[test]
fn acceptance_boundaries_and_operation_binding() {
    let at = pos(1, 10);
    let r = request();
    for expires in [0, 9, 10, 12, 19, u64::MAX] {
        assert_eq!(plan(&base(), at, Operation::Request(Request { expires, ..r })), Err(Error::Window));
    }
    for expires in [13, 14, 18] {
        roundtrip(base(), at, Operation::Request(Request { expires, ..r }));
    }
    for wrong in [
        Request { nonce: 11, ..r },
        Request { generation: 6, ..r },
        Request { binding: id(9), ..r },
        Request { id: id(0), ..r },
        Request { successor_key: id(0), ..r },
    ] {
        assert_eq!(plan(&base(), at, Operation::Request(wrong)), Err(Error::InvalidRequest));
    }
    let op = Operation::Request(r);
    assert_eq!(base().plan(at, op, &Fixture(at, cancel(at))), Err(Error::Unauthorized));
    assert_eq!(plan(&accept(at, 13), pos(2, 18), op), Err(Error::Busy));
}

#[test]
fn fork_local_clocks_and_anchors() {
    let (a, b, c) = (pos(1, 10), pos(2, 12), pos(3, 10));
    let sa = accept(a, 13);
    let sb = accept(b, 15);
    let sc = accept(c, 13);
    let x = pos(11, 13);
    let y = pos(12, 13);
    let z = pos(13, 13);
    assert_eq!(plan(&sb, y, finish(b)), Err(Error::TooEarly));
    assert_eq!(plan(&sc, z, finish(a)), Err(Error::Stale));
    assert_eq!(plan(&sc, z, cancel(a)), Err(Error::Stale));
    assert_eq!(sc.plan(z, finish(c), &Fixture(x, finish(a))), Err(Error::Unauthorized));
    let mut completed = roundtrip(sb, pos(14, 15), finish(b));
    let sibling = roundtrip(sc, z, finish(c));
    assert_eq!(completed.successor(), sibling.successor());
    assert_ne!(completed, sibling);
    let saved = completed;
    let effect = plan(&sa, x, finish(a)).unwrap();
    let mut wrong = sc;
    assert_eq!(effect.apply(x, &mut wrong), Err(Error::Stale));
    assert_eq!(wrong, sc);
    assert_eq!(effect.undo(z, &mut completed), Err(Error::Stale));
    assert_eq!(effect.undo(x, &mut completed), Err(Error::Stale));
    assert_eq!(completed, saved);
    assert_eq!(completed.successor(), roundtrip(sa, x, finish(a)).successor());
    assert_eq!(plan(&sa, a, cancel(a)), Err(Error::Stale));
    assert_eq!(sa.pending_at(9), Err(Error::Stale));
}

#[test]
fn inclusive_window_and_fresh_credentials() {
    let a = pos(1, 10);
    let s = accept(a, 13);
    for daa in [10, 12] {
        assert_eq!(plan(&s, pos(2, daa), finish(a)), Err(Error::TooEarly));
    }
    for daa in [13, 14, 18] {
        let at = pos(2, daa);
        assert_eq!(s.plan(at, finish(a), &Fixture(a, finish(a))), Err(Error::Unauthorized));
        assert_eq!(s.plan(at, finish(a), &Fixture(at, cancel(a))), Err(Error::Unauthorized));
        assert_eq!(s.plan(at, cancel(a), &Fixture(at, finish(a))), Err(Error::Unauthorized));
        let done = roundtrip(s, at, finish(a));
        assert_eq!(done.successor(), Some((8, id(5))));
        assert_eq!(done.original(), base().original());
        assert_eq!(done.next_nonce(), 13);
        assert!(done.pending_at(daa).unwrap().is_none());
    }
}

#[test]
fn same_daa_cancellation_and_finalization_are_ordered() {
    let a = pos(1, 10);
    let s = accept(a, 13);
    let early = Position { index: 1, ..a };
    assert_eq!(roundtrip(s, early, cancel(a)).next_nonce(), 13);
    let at = pos(2, 13);
    let later = Position { index: 1, ..at };
    let done = roundtrip(s, at, finish(a));
    let cancelled = roundtrip(s, at, cancel(a));
    assert_eq!(cancelled.next_nonce(), 13);
    assert_eq!(cancelled.successor(), None);
    for op in [finish(a), cancel(a)] {
        assert_eq!(plan(&done, later, op), Err(Error::Finalized));
        assert_eq!(plan(&cancelled, later, op), Err(Error::NoPending));
    }
    let mut copy = cancelled;
    assert_eq!(plan(&s, at, finish(a)).unwrap().apply(at, &mut copy), Err(Error::Stale));
    assert_eq!(copy, cancelled);
    assert_eq!(plan(&cancelled, later, Operation::Request(request())), Err(Error::InvalidRequest));
}

#[test]
fn expiry_preserves_consumed_nonce_without_a_cleanup_transaction() {
    let a = pos(1, 10);
    let s = accept(a, 13);
    let at = pos(2, 19);
    assert_eq!(s.pending_at(19), Ok(None));
    assert_eq!(s.next_nonce(), 13);
    assert_eq!(plan(&s, at, cancel(a)), Err(Error::NoPending));
    assert_eq!(plan(&s, at, finish(a)), Err(Error::NoPending));
    assert_eq!(plan(&s, at, Operation::Request(request())), Err(Error::InvalidRequest));
    let second = Request { id: id(6), nonce: 13, expires: 24, ..request() };
    let state = roundtrip(s, at, Operation::Request(second));
    assert_eq!(state.next_nonce(), 14);
    assert_eq!(state.pending_at(22).unwrap().unwrap().earliest, 22);
    assert_eq!(plan(&state, pos(3, 22), finish(a)), Err(Error::Stale));
}

#[test]
fn checked_wait_nonce_and_generation() {
    let max = u64::MAX;
    let r = Request { expires: max, ..request() };
    for daa in [max - 2, max - 1, max] {
        assert_eq!(plan(&base(), pos(1, daa), Operation::Request(r)), Err(Error::Overflow));
    }
    for daa in [max - 8, max - 3] {
        let at = pos(1, daa);
        let state = roundtrip(base(), at, Operation::Request(r));
        roundtrip(state, pos(2, max), finish(at));
    }
    let mut s = base();
    for wait in [0, 9] {
        assert_eq!(State::new(s.original(), Rules { wait, ..s.rules() }, 12), Err(Error::InvalidRules));
    }
    s.next_nonce = max;
    assert_eq!(plan(&s, pos(1, 10), Operation::Request(Request { nonce: max, ..request() })), Err(Error::Overflow));
    s = base();
    s.original.generation = max;
    assert_eq!(plan(&s, pos(1, 10), Operation::Request(Request { generation: max, ..request() })), Err(Error::Overflow));
}

#[test]
fn cancellation_retains_order_and_fork_even_after_pending_is_cleared() {
    let a = pos(1, 10);
    let state = accept(a, 13);
    let at = Position { index: 2, ..pos(2, 13) };
    let sibling = pos(3, 13);
    let cancelled = roundtrip(state, at, cancel(a));
    let mut copy = cancelled;
    assert_eq!(plan(&state, sibling, cancel(a)).unwrap().undo(sibling, &mut copy), Err(Error::Stale));
    assert_eq!(copy, cancelled);
    let fresh = Operation::Request(Request { id: id(6), nonce: 13, ..request() });
    for stale in [at, Position { index: 1, ..at }, Position { index: 3, daa: 14, ..at }, pos(4, 12)] {
        assert_eq!(plan(&cancelled, stale, fresh), Err(Error::Stale));
    }
    let next = Position { index: 3, ..at };
    assert_eq!(roundtrip(cancelled, next, fresh).next_nonce(), 14);
    for op in [Operation::Cancel { id: id(6), accepted: a }, Operation::Finalize { id: id(6), accepted: a }] {
        assert_eq!(plan(&state, at, op), Err(Error::Stale));
    }
}

#[test]
fn observation_keeps_original_timer_through_expiration_and_reorg() {
    let at = pos(1, 10);
    let mut state = base();
    assert_eq!(state.status_at(10), Ok(Status::Idle));
    let change = plan(&state, at, Operation::Request(request())).unwrap();
    change.apply(at, &mut state).unwrap();
    let p = Pending { request: request(), accepted: at, earliest: 13 };
    assert_eq!(state.status_at(9), Err(Error::Stale));
    assert_eq!(state.status_at(12), Ok(Status::Waiting(p)));
    assert_eq!(state.status_at(13), Ok(Status::Eligible(p)));
    assert_eq!(state.status_at(18), Ok(Status::Eligible(p)));
    assert_eq!(state.status_at(19), Ok(Status::Expired(p)));
    assert_eq!(state.status_at(18), Ok(Status::Eligible(p)));
    assert_eq!(state.next_nonce(), 13);
    change.undo(at, &mut state).unwrap();
    assert_eq!(state.status_at(19), Ok(Status::Idle));
    assert_eq!(state.next_nonce(), 12);
    let other = accept(pos(2, 11), 14);
    assert!(matches!(other.status_at(13), Ok(Status::Waiting(later)) if later.accepted != p.accepted));
}

#[test]
fn committed_resolution_retains_its_application_and_excludes_sibling_settlement() {
    let accepted = pos(1, 10);
    let original = accept(accepted, 13);
    let pending = original.pending_at(11).unwrap().unwrap();
    let at = pos(2, 18);
    let next = Position { index: 1, ..at };
    let mut state = original;
    let stop = plan(&original, at, cancel(accepted)).unwrap();
    let confirm = plan(&original, at, finish(accepted)).unwrap();
    stop.apply(at, &mut state).unwrap();
    assert_eq!(state.status_at(19), Ok(Status::Cancelled { request: pending, at }));
    assert_eq!(state.next_nonce(), 13);
    assert_eq!(plan(&state, next, finish(accepted)), Err(Error::NoPending));
    assert_eq!(confirm.apply(at, &mut state), Err(Error::Stale));
    stop.undo(at, &mut state).unwrap();
    confirm.apply(at, &mut state).unwrap();
    assert_eq!(state.status_at(19), Ok(Status::Finalized { request: pending, at, generation: 8 }));
    assert_eq!(state.next_nonce(), 13);
    assert_eq!(plan(&state, next, cancel(accepted)), Err(Error::Finalized));
    confirm.undo(at, &mut state).unwrap();
    assert_eq!(state, original);
}

#[test]
fn preflight_uses_the_same_live_request_and_lifetime_as_acceptance() {
    let active = accept(pos(1, 10), 13);
    let candidate = Request { id: id(8), nonce: 13, expires: 22, ..request() };
    assert_eq!(active.check_request(18, candidate), Err(Error::Busy));
    assert_eq!(active.check_request(19, candidate), Ok(22));
    for expires in [21, 22, 27, 28] {
        let next = Request { expires, ..candidate };
        let preview = active.check_request(19, next);
        let acceptance = plan(&active, pos(2, 19), Operation::Request(next));
        assert_eq!(preview, acceptance.map(|change| change.after.pending.unwrap().earliest));
    }
}

#[test]
fn resolved_projection_rechecks_nonce_generation_and_original_window() {
    let start = pos(1, 10);
    let pending = accept(start, 13);
    let resolved = roundtrip(pending, pos(2, 13), finish(start));
    assert!(matches!(resolved.status_at(50), Ok(Status::Finalized { .. })));
    for change in [
        (|s: &mut State| s.next_nonce -= 1) as fn(&mut State),
        |s| s.resolved.as_mut().unwrap().earliest -= 1,
        |s| s.resolved.as_mut().unwrap().request.expires += 1,
        |s| s.resolved.as_mut().unwrap().request.binding = id(8),
        |s| s.successor.as_mut().unwrap().0 += 1,
        |s| s.last.as_mut().unwrap().daa -= 1,
        |s| s.last.as_mut().unwrap().daa = 19,
        |s| s.last.as_mut().unwrap().block = id(1),
    ] {
        let mut damaged = resolved;
        change(&mut damaged);
        assert_eq!(damaged.status_at(50), Err(Error::Stale));
    }
    let cancelled = roundtrip(pending, Position { index: 1, ..start }, cancel(start));
    assert!(matches!(cancelled.status_at(50), Ok(Status::Cancelled { .. })));
    let stale = State { last: Some(start), ..cancelled };
    assert_eq!(stale.status_at(50), Err(Error::Stale));
}
