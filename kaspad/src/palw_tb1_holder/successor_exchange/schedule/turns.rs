//! Local hints only. A connection to a different peer must not consume
//! the opportunity to serve a waiting round when this peer is free again.
use super::{Action, Hash64};
use std::{
    collections::BTreeMap,
    ops::Bound::{Excluded, Unbounded},
};

#[derive(Default)]
pub(super) struct Turns {
    peer: usize,
    last: [Option<Hash64>; 4],
}

impl Turns {
    // No allocation or state change during search. At most four scans of
    // the bounded live roster. Each peer keeps its own round rotation.
    pub(super) fn pick<T>(
        &self,
        seats: &BTreeMap<Hash64, T>,
        action: impl Fn(&T, usize) -> Option<Action>,
    ) -> Option<(Hash64, usize, Action)> {
        for offset in 0..4 {
            let peer = (self.peer + offset) % 4;
            let try_seat = |(&id, seat): (&Hash64, &T)| action(seat, peer).map(|a| (id, peer, a));
            let next = match self.last[peer] {
                None => seats.iter().find_map(try_seat),
                Some(id) => seats.range((Excluded(id), Unbounded)).chain(seats.range(..=id)).find_map(try_seat),
            };
            if next.is_some() {
                return next;
            }
        }
        None
    }

    pub(super) fn started(&mut self, peer: usize, round: Hash64) {
        self.last[peer] = Some(round);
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
                let (id, got, _) = turns.pick(&seats, |&live, p| (live && p == peer).then_some(Action::Fetch(hash(8)))).unwrap();
                assert_eq!((id, got), (hash(expected), peer));
                turns.started(got, id);
            }
        }
    }

    #[test]
    fn expired_seat_and_abandoned_pick_do_not_steal_another_turn() {
        let mut seats = BTreeMap::from([(hash(1), ()), (hash(3), ())]);
        let mut turns = Turns::default();
        let ready = |_: &(), peer| (peer != 0).then_some(Action::Transfer(peer));
        for expected in [1, 2, 3] {
            let (id, peer, _) = turns.pick(&seats, ready).unwrap();
            assert_eq!((id, peer), (hash(1), expected));
            turns.started(peer, id);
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
        seat.retire_packet();
        assert!(seat.responses.iter().all(Option::is_none));
        assert!(seat.next_action(view, 0, false, false, false).is_none());
    }
}
