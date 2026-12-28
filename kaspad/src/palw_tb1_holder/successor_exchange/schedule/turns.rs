//! Local hints only. A connection to a different peer must not consume
//! the opportunity to serve a waiting round when this peer is free again.
use super::{Action, Hash64};
use std::collections::BTreeMap;

#[derive(Default)]
struct Peer {
    pending: Option<Hash64>,
    monitor: Option<Hash64>,
    consecutive_pending: u8,
}

#[derive(Default)]
pub(super) struct Turns {
    peer: usize,
    peers: [Peer; 4],
}

impl Turns {
    // No allocation or state change during search. One scan per peer.
    // Rechecking a known vote must not take a turn from every missing
    // exchange. Keep monitoring conflicts even under continuous load.
    pub(super) fn pick<T>(
        &self,
        seats: &BTreeMap<Hash64, T>,
        action: impl Fn(&T, usize) -> Option<Action>,
    ) -> Option<(Hash64, usize, Action)> {
        for offset in 0..4 {
            let peer = (self.peer + offset) % 4;
            let cursor = &self.peers[peer];
            let prefer_monitor = cursor.consecutive_pending >= 2;
            let next = seats.iter().filter_map(|(&id, seat)| action(seat, peer).map(|a| (id, peer, a))).min_by_key(|&(id, _, a)| {
                let monitor = matches!(a, Action::Monitor(_));
                let last = if monitor { cursor.monitor } else { cursor.pending };
                (monitor != prefer_monitor, Some(id) <= last, id)
            });
            if next.is_some() {
                return next;
            }
        }
        None
    }

    pub(super) fn started(&mut self, peer: usize, round: Hash64, action: Action) {
        let cursor = &mut self.peers[peer];
        if matches!(action, Action::Monitor(_)) {
            cursor.monitor = Some(round);
            cursor.consecutive_pending = 0;
        } else {
            cursor.pending = Some(round);
            cursor.consecutive_pending = (cursor.consecutive_pending + 1).min(2);
        }
        self.peer = (peer + 1) % 4;
    }
}

// The existing index encodes phase, direction and peer. A slow transfer
// must not cause the other nine exchanges to restart at phase zero.
#[derive(Default)]
pub(super) struct Messages([u8; 4]);

impl Messages {
    pub(super) fn pending(&self, peer: usize, sent: &[bool; 40]) -> Option<usize> {
        (0..10).map(|offset| ((usize::from(self.0[peer]) + offset) % 10) * 4 + peer).find(|&i| !sent[i])
    }

    pub(super) fn started(&mut self, index: usize) {
        self.0[index % 4] = ((index / 4 + 1) % 10) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ScheduleRound, Seat};
    use super::*;
    use std::net::SocketAddr;

    fn hash(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }

    #[test]
    fn fast_peer_work_cannot_reset_the_slow_peer_across_rounds() {
        let seats = BTreeMap::from([(hash(1), true), (hash(2), true), (hash(3), false)]);
        let mut turns = Turns::default();
        for expected in [1, 2, 1, 2] {
            // Only one peer frees its lane at a time. After the first
            // round's fetch, its continued conflict checks still rotate.
            for peer in [1, 3] {
                let (id, got, action) = turns.pick(&seats, |&live, p| (live && p == peer).then_some(Action::Fetch(hash(8)))).unwrap();
                assert_eq!((id, got), (hash(expected), peer));
                turns.started(got, id, action);
            }
        }
    }

    #[test]
    fn expired_seat_and_abandoned_pick_do_not_steal_another_turn() {
        let mut seats = BTreeMap::from([(hash(1), ()), (hash(3), ())]);
        let mut turns = Turns::default();
        let ready = |_: &(), peer| (peer != 0).then_some(Action::Transfer(peer));
        for expected in [1, 2, 3] {
            let (id, peer, action) = turns.pick(&seats, ready).unwrap();
            assert_eq!((id, peer), (hash(1), expected));
            turns.started(peer, id, action);
        }
        seats.remove(&hash(1));
        seats.insert(hash(0), ());
        for _ in 0..2 {
            let (id, peer, _) = turns.pick(&seats, ready).unwrap();
            assert_eq!((id, peer), (hash(3), 1));
        }
        assert!(turns.pick(&seats, |_, _| None).is_none());
    }

    #[test]
    fn pending_exchanges_and_votes_precede_repeat_polls_without_losing_monitoring() {
        let seats = BTreeMap::from([
            (hash(1), Action::Monitor(hash(11))),
            (hash(2), Action::Monitor(hash(12))),
            (hash(3), Action::Transfer(1)),
            (hash(4), Action::Fetch(hash(14))),
        ]);
        let mut turns = Turns::default();
        for expected in [3, 4, 1, 3, 4, 2, 3, 4, 1] {
            // An unrelated peer going idle cannot consume this peer's turn.
            for ready in [1, 3] {
                let (id, peer, action) = turns
                    .pick(&seats, |&a, p| {
                        (p == ready).then_some(match a {
                            Action::Transfer(_) => Action::Transfer(p),
                            _ => a,
                        })
                    })
                    .unwrap();
                assert_eq!((id, peer), (hash(expected), ready));
                turns.started(peer, id, action);
            }
        }
    }

    #[test]
    fn missing_or_busy_categories_yield_and_rollback_cannot_authorize_a_removed_round() {
        let mut seats = BTreeMap::from([(hash(1), Action::Monitor(hash(11))), (hash(2), Action::Fetch(hash(12)))]);
        let mut turns = Turns::default();
        let ready = |a: &Action, p: usize| (p == 1).then_some(*a);
        for _ in 0..2 {
            let (id, peer, action) = turns.pick(&seats, ready).unwrap();
            assert_eq!(id, hash(2));
            turns.started(peer, id, action);
        }
        // A tentative pick neither starts a connection nor rotates priority.
        assert_eq!(turns.pick(&seats, ready).unwrap().0, hash(1));
        assert!(turns.pick(&seats, |_, _| None).is_none());
        assert_eq!(turns.pick(&seats, ready).unwrap().0, hash(1));
        seats.remove(&hash(1));
        let (id, peer, action) = turns.pick(&seats, ready).unwrap();
        assert_eq!(id, hash(2));
        turns.started(peer, id, action);
        seats.insert(hash(3), Action::Monitor(hash(13)));
        let (id, peer, action) = turns.pick(&seats, ready).unwrap();
        assert_eq!(id, hash(3));
        turns.started(peer, id, action);
        seats.remove(&hash(2));
        assert_eq!(turns.pick(&seats, ready).unwrap().0, hash(3));
    }

    #[test]
    fn incomplete_exchanges_rotate_each_direction_and_phase_independently() {
        let mut next = Messages::default();
        let mut sent = [false; 40];
        for step in 0..10 {
            let at = next.pending(1, &sent).unwrap();
            assert_eq!(at, 4 * step + 1);
            next.started(at);
            assert_eq!(next.pending(3, &sent), Some(3));
        }
        for step in 0..10 {
            let i = 4 * step + 1;
            assert_eq!(next.pending(1, &sent), Some(i));
            sent[i] = true;
        }
        assert_eq!(next.pending(1, &sent), None);
        assert_eq!(next.pending(3, &sent), Some(3));
    }

    #[test]
    fn stale_view_and_occupied_lanes_never_supply_dial_authority() {
        let view = (hash(4), 2);
        let mut seat = Seat {
            round: ScheduleRound { network: hash(1), suite: hash(2), generation: 1, round: 1, roster: hash(3), timing_plan: hash(5) },
            channels: [[0; 2592]; 4],
            local: 1,
            peers: [SocketAddr::from(([127, 0, 0, 1], 1000)); 4],
            exchange_open: true,
            view: Some(view),
            transfers: [false; 40],
            next: Messages::default(),
            packet: None,
            monitor: [false; 4],
            responses: Default::default(),
            response_leases: Default::default(),
            max_row: 0,
        };
        assert!(seat.next_action(view, 0, false, false, false).is_none());
        assert!(seat.next_action(view, 1, false, false, false).is_none());
        assert!(seat.next_action(view, 2, true, false, false).is_none());
        assert!(seat.next_action(view, 2, false, true, false).is_none());
        assert!(matches!(seat.next_action(view, 2, false, false, false), Some(Action::Transfer(2))));
        seat.packet = Some((hash(9), vec![1]));
        assert!(seat.next_action((hash(4), 3), 0, false, false, false).is_none());
        assert!(seat.next_action((hash(5), 2), 0, false, false, false).is_none());
        assert!(seat.next_action(view, 0, false, false, true).is_none());
        assert!(matches!(seat.next_action(view, 0, false, false, false), Some(Action::Fetch(token)) if token == hash(9)));
        seat.responses[0] = Some(vec![2]);
        seat.monitor[0] = true;
        assert!(matches!(seat.next_action(view, 0, false, false, false), Some(Action::Monitor(token)) if token == hash(9)));
        assert!(seat.next_action(view, 0, false, false, true).is_none());
        assert!(seat.next_action((hash(4), 3), 0, false, false, false).is_none());
        let monitor =
            super::super::Opening { view, round: seat.round.round_ref(), local: seat.local, action: Action::Monitor(hash(9)) };
        assert!(seat.matches(view, monitor, 0, seat.peers[0]));
        assert!(!seat.matches((view.0, 3), monitor, 0, seat.peers[0]));
        seat.expose(hash(10), vec![3]);
        assert!(!seat.matches(view, monitor, 0, seat.peers[0]));
        assert!(matches!(seat.next_action(view, 0, false, false, false), Some(Action::Fetch(token)) if token == hash(10)));
        seat.retire_packet();
        assert!(seat.responses.iter().all(Option::is_none));
        assert!(seat.next_action(view, 0, false, false, false).is_none());
    }
}
