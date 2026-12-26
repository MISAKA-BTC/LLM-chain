//! Joint candidates are reconstructed from both signed VSS transcripts.
//! A live preview alone never creates an accepted receipt.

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
        let epoch = super::initial::at(native, tip, tip, |state| self.joint_epoch(state))?;
        let joint = self.resolve_joint(native, &epoch, s.state_daa)?;
        if stable(native, tip)? != self.import_epoch.ok_or_else(invalid)? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(joint)
    }

    fn joint_epoch(&self, state: &crate::palw_state_v2::PalwChainStateV2) -> io::Result<CommonVssEpoch> {
        let s = self.receipt.selected;
        let tip = s.state_block;
        if state.last_point().is_none_or(|p| (p.block, p.blue_score, p.daa_score) != (tip, s.state_blue, s.state_daa))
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
        state.tb1_reopen_edge_booking(self)?;
        Ok(current)
    }

    fn resolve_joint(&self, native: &dyn ConsensusApi, epoch: &CommonVssEpoch, daa: u64) -> io::Result<ObservedJoint> {
        let s = self.receipt.selected;
        let cuts = self.progress.paid.as_ref().map_err(|_| invalid())?.as_ref().ok_or_else(invalid)?;
        let [Some(exec), Some(panel), Some(_)] = self.terms else { return Err(invalid()) };
        check_room(cuts, exec, daa)?;
        let headers = [phases(&cuts[0])?, phases(&cuts[1])?];
        let resolve = |purpose: RecoveryPurpose, service: Service| {
            let round = self.round(purpose)?;
            let positions = headers[purpose.ordinal() as usize];
            let span = service.lane.phase_edges.into_iter().try_fold(0u64, u64::checked_add).ok_or_else(invalid)?;
            let ready = review_edge_ready(native, epoch, purpose, round, positions, span)?;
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
        Ok(joint)
    }

    pub fn verify_observed_joint(&self, native: &dyn ConsensusApi, expected: &ObservedJoint) -> io::Result<()> {
        if self.observed_joint(native)? != *expected {
            return Err(invalid());
        }
        Ok(())
    }
}

use crate::{
    config::params::Params,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        common_role::handover::generation::receipt,
        qualification::QualifiedExecPanel,
        vss_public::successor_ready::{JointReadyReceipt, RetainedReadyCut},
    },
};

/// Same 72-byte carrier budget as JRD02; never accept its assignment-only signature.
pub const TAG: &[u8; 8] = b"TB1JRD03";

impl ObservedJoint {
    pub fn payload(&self) -> Vec<u8> {
        [TAG.as_slice(), self.commitment().as_byte_slice()].concat()
    }
    pub fn ready_blue(&self) -> u64 {
        self.rounds[0].phases[4].blue.max(self.rounds[1].phases[4].blue)
    }
    fn retained(&self, block: Hash64, parent: Hash64) -> JointReadyReceipt {
        let rounds = self.rounds.each_ref().map(|r| RetainedReadyCut {
            round: r.round,
            cut: Hash64::from_bytes(r.phases[4].block),
            ends: r.ends.map(|end| end.map(|e| (Hash64::from_bytes(e.transcript_root), Hash64::from_bytes(e.end_anchor)))),
            holder_masks: r.masks,
        });
        JointReadyReceipt { block, parent, plan: self.assignment, rounds }
    }
}

impl Projection {
    fn check_joint_child(&self, blue: u64, daa: u64) -> io::Result<()> {
        let s = self.receipt.selected;
        let edges = self.service_cursor.1.checked_sub(self.before.prefix().base_edge).ok_or_else(invalid)?;
        if self.service_cursor.0 != s.state_block
            || self.admission_generation.is_some()
            || !self.book.contains(s.assignment.as_bytes())
        {
            return Err(invalid());
        }
        let next = self.progress.preview(edges, s.state_block.as_bytes(), blue, daa).map_err(|_| invalid())?;
        joint_slot(next)
    }

    /// Bind the fee decision to the same parent, candidate clocks and import.
    pub fn joint_for_signing(&self, native: &dyn ConsensusApi, params: &Params, blue: u64, daa: u64) -> io::Result<ObservedJoint> {
        self.check_view(native)?;
        self.check_joint_child(blue, daa)?;
        let tip = self.receipt.selected.state_block;
        let epoch = super::initial::at(native, tip, tip, |state| {
            let epoch = self.joint_epoch(state)?;
            receipt::check_joint_origin(params, state, &epoch, blue, daa)?;
            Ok(epoch)
        })?;
        let joint = self.resolve_joint(native, &epoch, daa)?;
        self.check_view(native)?;
        if native.palw_tb1_candidate_clock(tip)? != (blue, daa)
            || !native.palw_producer_view_current_v1(tip, daa, self.import_epoch.ok_or_else(invalid)?)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(joint)
    }
}

fn joint_slot(next: [Option<Status>; 3]) -> io::Result<()> {
    if next[0] != Some(Status::Pending) || next[1] != Some(Status::Pending) || next[2] == Some(Status::TimingOnly) {
        return Err(invalid());
    }
    Ok(())
}

/// Recomputed on a literal parent for both template and acceptance. This
/// reader never consults the local producer's preferred tip or import epoch.
pub fn at_parent(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    parent: Hash64,
    blue: u64,
    daa: u64,
) -> io::Result<ObservedJoint> {
    if state.last_point().is_none_or(|p| p.block != parent) {
        return Err(invalid());
    }
    let epoch = CommonVssEpoch::from_state(state)?.ok_or_else(invalid)?;
    receipt::check_joint_origin(params, state, &epoch, blue, daa)?;
    let projection = super::role_lock::replay_parent(params, state, native, epoch.assignment, super::role_lock::Target::Joint)?;
    projection.check_joint_child(blue, daa)?;
    let epoch = projection.joint_epoch(state)?;
    projection.resolve_joint(native, &epoch, daa)
}

#[derive(Clone)]
pub struct CheckedJoint {
    ready: JointReadyReceipt,
    marker: Hash64,
    root: Hash64,
    blue: u64,
    daa: u64,
}

impl CheckedJoint {
    pub fn verify(
        params: &Params,
        state: &PalwChainStateV2,
        native: &dyn ConsensusApi,
        parent: Hash64,
        candidate: &crate::header::Header,
        payload: &[u8],
    ) -> io::Result<Self> {
        let observed = at_parent(params, state, native, parent, candidate.blue_score, candidate.daa_score)?;
        if payload != observed.payload() {
            return Err(invalid());
        }
        let ready = observed.retained(candidate.hash, parent);
        let mut epoch = CommonVssEpoch::from_state(state)?.ok_or_else(invalid)?;
        epoch.bind_paid_cuts(&ready)?;
        let marker = Hash64::from_bytes(QualifiedExecPanel::from_common_ready(state, &epoch, &ready)?.commitment());
        Ok(Self { ready, marker, root: state.state_root(), blue: candidate.blue_score, daa: candidate.daa_score })
    }
    pub fn marker(&self) -> Hash64 {
        self.marker
    }
    pub(crate) fn check_parent(&self, state: &PalwChainStateV2) -> io::Result<()> {
        if self.root != state.state_root() || state.last_point().map(|p| p.block) != Some(self.ready.parent) {
            return Err(invalid());
        }
        Ok(())
    }
    pub(crate) fn take(self, epoch: &mut CommonVssEpoch, blue: u64, daa: u64) -> io::Result<(Box<JointReadyReceipt>, Hash64)> {
        if (blue, daa) != (self.blue, self.daa) {
            return Err(invalid());
        }
        epoch.bind_paid_cuts(&self.ready)?;
        Ok((Box::new(self.ready), self.marker))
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
    fn joint_never_uses_an_exclusive_freeze_or_a_lost_paid_lane() {
        let p = Some(Status::Pending);
        let f = Some(Status::TimingOnly);
        assert!(joint_slot([p, p, None]).is_ok());
        assert!(joint_slot([p, p, p]).is_ok());
        assert!(joint_slot([p, p, f]).is_err());
        assert!(joint_slot([f, p, None]).is_err());
        assert!(joint_slot([p, None, None]).is_err());
        assert!(joint_slot([p, Some(Status::Expired), None]).is_err());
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
        let wire = joint.payload();
        assert_eq!(wire.len(), 72);
        assert_eq!(wire.get(..8), Some(TAG.as_slice()));
        let stored = joint.retained(id(100), id(99));
        assert_eq!(stored.rounds[0].round, id(10));
        assert_eq!(stored.rounds[1].round, id(11));
        assert_eq!(stored.rounds[0].cut, Hash64::from_bytes(h(5).block));
        assert_eq!(stored.rounds[0].holder_masks, joint.rounds[0].masks);
        assert_eq!(stored.rounds[1].qualified_ends().count(), joint.rounds[1].masks.iter().filter(|m| m.count_ones() >= 3).count());
        let changed = |f: fn(&mut ObservedJoint)| {
            let mut other = joint.clone();
            f(&mut other);
            assert_ne!(wire, other.payload());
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
