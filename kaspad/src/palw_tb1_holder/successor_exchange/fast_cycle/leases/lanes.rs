//! The two certified collectors share the original three outbound lanes.
//! A pending socket is owned by a lease and a real seat until it retires.
use super::{CollectorPeer, Hash64, LeaseSource, certified::ExchangeTurn};

#[derive(Default)]
pub(super) struct Cursors {
    // Local hints only. Never persisted or used to grant another attempt.
    peers: [Option<(u64, Hash64, usize)>; 2],
}

impl Cursors {
    pub(super) fn next(&mut self, epoch: u64, lease: Hash64) -> usize {
        if self.peers[1].is_some_and(|(e, l, _)| (e, l) == (epoch, lease)) {
            self.peers.swap(0, 1);
        }
        if self.peers[0].is_none_or(|(e, l, _)| (e, l) != (epoch, lease)) {
            self.peers[1] = self.peers[0];
            self.peers[0] = Some((epoch, lease, 0));
        }
        let (_, _, last) = self.peers[0].as_mut().unwrap();
        *last = *last % 3 + 1;
        *last
    }
}

fn select(used: [Option<CollectorPeer>; 3], candidate: CollectorPeer, overlap: bool) -> Option<usize> {
    if !(1..=3).contains(&candidate.seat) {
        return None;
    }
    let mut own = 0;
    for peer in used.iter().flatten() {
        if peer.address.port() == candidate.address.port() && peer.address.ip().to_canonical() == candidate.address.ip().to_canonical()
        {
            return None;
        }
        if peer.lease == candidate.lease {
            if peer.seat == candidate.seat {
                return None;
            }
            own += 1;
        }
    }
    // Do not evict any accepted request or reset its deadline. While both
    // are scheduled, the first collector cannot fill the other's last lane.
    if overlap && own >= 2 {
        return None;
    }
    if used[candidate.seat - 1].is_none() {
        return Some(candidate.seat);
    }
    used.iter().position(Option::is_none).map(|i| i + 1)
}

impl LeaseSource {
    pub(super) fn free_lane(&self, candidate: CollectorPeer, turn: &ExchangeTurn) -> Option<usize> {
        if !turn.current(candidate.epoch, candidate.lease) {
            return None;
        }
        let mut used = [None; 3];
        for (i, slot) in used.iter_mut().enumerate() {
            let lane = i + 1;
            *slot = match (self.dials.lane_key(lane), self.replies.lane_key(lane)) {
                (Some((peer, ..)), None) => Some(peer),
                (None, Some(peer)) => Some(*peer),
                (None, None) => None,
                (Some(_), Some(_)) => return None,
            };
        }
        select(used, candidate, turn.overlapping())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(lease: u64, seat: usize, port: u16) -> CollectorPeer {
        CollectorPeer { epoch: 11, lease: Hash64::from_u64_word(lease), seat, address: ([127, 0, 0, 1], port).into() }
    }

    #[test]
    fn same_seat_on_another_committee_uses_a_free_lane_without_aliasing() {
        let a = peer(10, 1, 8101);
        let b = peer(20, 1, 8201);
        let used = [Some(a), None, None];
        assert_eq!(select(used, b, true), Some(2));
        assert_eq!(select(used, peer(10, 1, 8109), true), None);
        assert_eq!(select(used, peer(20, 2, 8101), true), None);
        let mapped = CollectorPeer { address: "[::ffff:127.0.0.1]:8101".parse().unwrap(), ..b };
        assert_eq!(select(used, mapped, true), None);
        assert_eq!(select(used, peer(20, 0, 8200), true), None);
        assert_eq!(select(used, peer(20, 4, 8204), true), None);
    }

    #[test]
    fn transition_never_preempts_an_inflight_attempt_or_expands_the_cap() {
        let a = peer(10, 1, 8101);
        let b = peer(10, 2, 8102);
        let c = peer(10, 3, 8103);
        let d = peer(20, 2, 8202);
        let two = [Some(a), Some(b), None];
        assert_eq!(select(two, c, false), Some(3));
        assert_eq!(select(two, c, true), None);
        assert_eq!(select(two, d, true), Some(3));
        assert_eq!(select([Some(a), Some(b), Some(c)], d, true), None);
        assert_eq!(select([None, Some(b), Some(c)], d, true), Some(1));
        assert_eq!(select([Some(d), Some(b), Some(c)], a, true), None);
    }

    #[test]
    fn independent_peer_cursors_survive_alternating_leases_and_reset_on_import() {
        let mut cursors = Cursors::default();
        let (a, b) = (Hash64::from_u64_word(1), Hash64::from_u64_word(2));
        for i in 0..12 {
            assert_eq!(cursors.next(4, a), i % 3 + 1);
            for j in 0..2 {
                assert_eq!(cursors.next(4, b), (2 * i + j) % 3 + 1);
            }
        }
        assert_eq!(cursors.next(4, a), 1);
        assert_eq!(cursors.next(5, a), 1);
    }
}
