//! Read-only Joint candidate for the inactive selected-edge contract.
//! The accepted child below observes CHO. This cannot create or replace a
//! Joint transaction, its acceptance receipt, a signature or a paid grant.

use super::super::{Header, Service, Status, book::Book, cuts::Cuts};
use super::{Projection, stable};
use crate::{
    Hash64,
    api::ConsensusApi,
    palw_tb1::{
        qualification::Tb1VssEnd,
        rebootstrap::RecoveryPurpose,
        vss_public::successor_ready::{CommonVssEpoch, SuccessorReadyCut, review_edge_ready},
    },
};
use sha3::{Digest, Sha3_512};
use std::io;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent selected-edge Joint qualification or window")
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Qualification {
    round: Hash64,
    phases: [Header; 5],
    ends: [Option<Tb1VssEnd>; 4],
    masks: [u8; 4],
}

/// This type has no conversion to a legacy JointReadyReceipt. Fields are
/// obtained only by resolving both native histories under one selected tip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObservedJoint {
    assignment: Hash64,
    accepting_child: Hash64,
    reservation: Hash64,
    base_edge: u64,
    booking: Hash64,
    rounds: [Qualification; 2],
}

fn booking(book: &Book) -> Hash64 {
    let digest = Sha3_512::new().chain_update(b"MISAKA/TB1/observed-joint/book/v1").chain_update(book.encode()).finalize();
    Hash64::from_bytes(digest.into())
}

impl ObservedJoint {
    /// Stable across later reads of the same evidence. Projection::round
    /// already commits to the original authority, acceptance and all lane
    /// terms, including each absolute DAA window and the earliest freeze.
    /// The current tip and import epoch guard the read only.
    pub fn commitment(&self) -> Hash64 {
        let mut hash = Sha3_512::new();
        hash.update(b"MISAKA/TB1/observed-joint/qualification/v1");
        for id in [self.assignment, self.accepting_child, self.reservation, self.booking] {
            hash.update(id.as_byte_slice());
        }
        hash.update(self.base_edge.to_le_bytes());
        for cut in &self.rounds {
            hash.update(cut.round.as_byte_slice());
            for h in cut.phases {
                hash.update(h.block);
                hash.update(h.parent);
                hash.update(h.blue.to_le_bytes());
                hash.update(h.daa.to_le_bytes());
            }
            for (end, mask) in cut.ends.iter().zip(cut.masks) {
                hash.update([mask, u8::from(end.is_some())]);
                if let Some(end) = end {
                    hash.update(end.transcript_root);
                    hash.update(end.end_anchor);
                }
            }
        }
        Hash64::from_bytes(hash.finalize().into())
    }
}

fn retain(round: Hash64, phases: [Header; 5], ready: SuccessorReadyCut) -> io::Result<Qualification> {
    if ready.round != round || ready.cut.as_bytes() != phases[4].block || ready.qualified_dealers().count() < 3 {
        return Err(invalid());
    }
    let mut masks = [0u8; 4];
    for (i, seats) in ready.holders.iter().enumerate() {
        if ready.ends[i].is_some_and(|end| end.end_anchor != phases[3].block)
            || (ready.ends[i].is_none() && !seats.is_empty())
            || seats.iter().any(|&seat| seat >= 4)
        {
            return Err(invalid());
        }
        for &seat in seats {
            masks[i] |= 1 << seat;
        }
    }
    Ok(Qualification { round, phases, ends: ready.ends, masks })
}

fn phases(cuts: &Cuts) -> io::Result<[Header; 5]> {
    if cuts.status() != Status::Pending {
        return Err(invalid());
    }
    let [Some(a), Some(b), Some(c), Some(d), Some(e)] = cuts.phase_positions() else {
        return Err(io::ErrorKind::WouldBlock.into());
    };
    Ok([a, b, c, d, e])
}

fn check_room([exec, panel]: &[Cuts; 2], service: Service, daa: u64) -> io::Result<()> {
    // From this parent: Joint, the child observing Joint, then EXEC.
    // Never rely on a delayed DAA or a Blue jump to create missing edges.
    if exec.edges() != panel.edges()
        || daa >= service.lane.release_daa
        || exec.edges().checked_add(3).is_none_or(|first| first > service.first_freeze)
    {
        return Err(invalid());
    }
    Ok(())
}

impl Projection {
    /// Reopen the selected keys and native signed VSS records. A diagnostic
    /// count, an earlier Joint or a supplied list of dealers cannot qualify.
    pub fn observed_joint(&self, native: &dyn ConsensusApi) -> io::Result<ObservedJoint> {
        let s = self.receipt.selected;
        let tip = s.state_block;
        if stable(native, tip)? != self.import_epoch.ok_or_else(invalid)? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let cuts = self.progress.paid.as_ref().map_err(|_| invalid())?.as_ref().ok_or_else(invalid)?;
        let [Some(exec), Some(panel), Some(_)] = self.terms else { return Err(invalid()) };
        check_room(cuts, exec, s.state_daa)?;
        let headers = [phases(&cuts[0])?, phases(&cuts[1])?];
        let mut epoch = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if epoch.is_some()
                || state.last_point().is_none_or(|p| (p.block, p.blue_score, p.daa_score) != (tip, s.state_blue, s.state_daa))
                || state.state_root() != s.state_root
                || state.tb1_common_joint_ready(s.assignment)?.is_some()
            {
                return Err(invalid());
            }
            let row = state.tb1_stage_reservation(s.assignment)?.ok_or_else(invalid)?;
            let current = CommonVssEpoch::from_state(state)?.ok_or_else(invalid)?;
            if current.assignment != s.assignment
                || current.epoch_number != s.generation
                || current.activated_at != s.handover_block
                || current.authority_id != Some(s.authority)
                || current.capacity_policy != Some(row.policy)
                || row.assignment != s.assignment
                || row.id() != s.reservation
            {
                return Err(invalid());
            }
            epoch = Some(current);
            Ok(())
        })?;
        let epoch = epoch.ok_or_else(invalid)?;
        let resolve = |purpose: RecoveryPurpose, service: Service| {
            let round = self.round(purpose)?;
            let positions = headers[purpose.ordinal() as usize];
            let span = service.lane.phase_edges.into_iter().try_fold(0u64, u64::checked_add).ok_or_else(invalid)?;
            let ready = review_edge_ready(native, &epoch, purpose, round, positions, span)?;
            retain(round, positions, ready)
        };
        let joint = ObservedJoint {
            assignment: s.assignment,
            accepting_child: self.receipt.accepting_child,
            reservation: s.reservation,
            base_edge: self.before.prefix().base_edge,
            booking: booking(&self.book),
            rounds: [resolve(RecoveryPurpose::Exec, exec)?, resolve(RecoveryPurpose::Panel, panel)?],
        };
        if stable(native, tip)? != self.import_epoch.ok_or_else(invalid)? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(joint)
    }

    pub fn verify_observed_joint(&self, native: &dyn ConsensusApi, expected: &ObservedJoint) -> io::Result<()> {
        if self.observed_joint(native)? != *expected {
            return Err(invalid());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{Lane, book::Slot};
    use super::*;

    fn h(i: u8) -> Header {
        Header { block: [i + 2; 64], parent: [i + 1; 64], blue: 100 + 7 * u64::from(i), daa: 10 }
    }

    fn fixture(round: Hash64) -> SuccessorReadyCut {
        let end = Tb1VssEnd { transcript_root: [11; 64], end_anchor: h(4).block };
        SuccessorReadyCut {
            round,
            cut: Hash64::from_bytes(h(5).block),
            ends: [Some(end), Some(end), None, Some(end)],
            holders: [[0, 1, 2].into(), [1, 2, 3].into(), Default::default(), [0, 2, 3].into()],
        }
    }

    #[test]
    fn distinct_authorized_holders_and_matching_ends_are_mandatory() {
        let round = Hash64::from_u64_word(1);
        let observed = [1, 2, 3, 4, 5].map(h);
        let check = |cut| retain(round, observed, cut);
        assert_eq!(check(fixture(round)).unwrap().masks, [7, 14, 0, 13]);
        let mut cut = fixture(round);
        cut.holders[0] = [0, 0, 1].into();
        assert!(check(cut).is_err());
        let mut cut = fixture(round);
        cut.holders[0] = [0, 1, 4].into();
        assert!(check(cut).is_err());
        let mut cut = fixture(round);
        cut.holders[2].insert(0);
        assert!(check(cut).is_err());
        let mut cut = fixture(round);
        cut.ends[0].as_mut().unwrap().end_anchor = [99; 64];
        assert!(check(cut).is_err());
        let mut cut = fixture(round);
        cut.cut = Hash64::from_u64_word(3);
        assert!(check(cut).is_err());
        assert!(check(fixture(Hash64::from_u64_word(2))).is_err());
    }

    #[test]
    fn joint_needs_both_completed_phases_and_three_distinct_future_edges() {
        let service = Service {
            lane: Lane {
                start_edges: 1,
                phase_edges: [1; 4],
                min_blue: [0; 6],
                freeze_from_daa: 10,
                release_daa: 11,
                end_daa: 12,
                max_edges: 9,
            },
            rates: [48, 16, 16, 16],
            first_freeze: 8,
            demand: [[1; 9]; 5],
        };
        let mut cuts: [Cuts; 2] =
            std::array::from_fn(|_| Cuts::with_floor(h(0), service.lane, service.rates, service.first_freeze).unwrap());
        for lane in &mut cuts {
            for i in 1..=4 {
                lane.advance(h(i), false).unwrap();
            }
            assert_eq!(phases(lane).unwrap_err().kind(), io::ErrorKind::WouldBlock);
            lane.advance(h(5), false).unwrap();
            assert_eq!(phases(lane).unwrap(), [1, 2, 3, 4, 5].map(h));
        }
        assert!(check_room(&cuts, service, 10).is_ok());
        assert!(check_room(&cuts, service, 11).is_err());
        cuts[0].advance(h(6), false).unwrap();
        assert!(check_room(&cuts, service, 10).is_err());
        cuts[1].advance(h(6), false).unwrap();
        assert!(check_room(&cuts, service, 10).is_err());
        cuts[0].advance(h(7), false).unwrap();
        cuts[0].advance(h(8), true).unwrap();
        assert!(phases(&cuts[0]).is_err());
    }

    #[test]
    fn commitment_binds_both_observations_and_the_funded_book() {
        let id = Hash64::from_u64_word;
        let cut = |i| retain(id(i), [1, 2, 3, 4, 5].map(h), fixture(id(i))).unwrap();
        let mut book = Book::new([10; 9]).unwrap();
        let slot = Slot { start: 42, end: 43, load: [1; 9] };
        book.reserve([2; 64], &[slot], &[([3; 64], 1)]).unwrap();
        let joint = ObservedJoint {
            assignment: id(1),
            accepting_child: id(2),
            reservation: id(3),
            base_edge: 4,
            booking: booking(&book),
            rounds: [cut(10), cut(11)],
        };
        let changed = |f: fn(&mut ObservedJoint)| {
            let mut other = joint.clone();
            f(&mut other);
            assert_ne!(joint.commitment(), other.commitment());
        };
        changed(|j| j.rounds.swap(0, 1));
        changed(|j| j.accepting_child = Hash64::default());
        changed(|j| j.reservation = Hash64::default());
        changed(|j| j.base_edge += 1);
        changed(|j| j.rounds[0].phases[2].block[63] ^= 1);
        changed(|j| j.rounds[1].phases[1].parent[63] ^= 1);
        changed(|j| j.rounds[1].masks[1] ^= 1);
        changed(|j| j.rounds[0].ends[3].as_mut().unwrap().transcript_root[63] ^= 1);
        changed(|j| j.rounds[1].round = Hash64::default());
        let mut other = Book::new([10; 9]).unwrap();
        other.reserve([2; 64], &[slot], &[([3; 64], 2)]).unwrap();
        assert_ne!(joint.commitment(), ObservedJoint { booking: booking(&other), ..joint.clone() }.commitment());
    }
}
