//! RFC-0006 §9.2 new-contract selected-edge clock. No existing exact-Blue
//! contract, profile, authorization or signature may use this clock.
//!
//! The caller supplies the first selected header observing acceptance, each
//! authenticated selected child, and occupancy from one fixed scenario. We
//! check their linkage and timing only. Actual admission still needs the
//! receipt ID, assignment, purpose, rule, parent/child and state root, proof
//! of prerequisite records in the parent state, and shared reservations
//! including Court, exclusive carriers, fees, verification and storage.
//! A timing match grants no permission to admit, freeze or sign.

use std::collections::BTreeMap;

pub type Hash64 = [u8; 64];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub block: Hash64,
    pub parent: Hash64,
    pub blue: u64,
    pub daa: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Lane {
    pub start_edges: u64,
    pub phase_edges: [u64; 4],
    /// Absolute floors at start, four phase ends and freeze, respectively.
    pub min_blue: [u64; 6],
    /// Absolute DAA bounds. A delayed acceptance never shifts these.
    pub freeze_from_daa: u64,
    pub release_daa: u64,
    pub end_daa: u64,
    pub max_edges: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Pending,
    TimingOnly,
    OccupiedFreeze,
    Expired,
    EdgeLimit,
    StageCapacity,
    BlueFloor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidLane,
    InvalidAnchor,
    InvalidChild,
    ConflictingObservation,
    UnknownAncestor,
    Terminal,
}

// Independent per-phase maxima from testnet12_tb1_ready_room.py.
// Rates are supplied for the fixed partition. This does not reserve it.
const LOADS: [u64; 4] = [48, 16, 16, 16];

#[derive(Debug)]
pub struct Clock {
    lane: Lane,
    cuts: [u64; 5],
    earliest: u64,
    status: Status,
    path: Vec<Hash64>,
    // Keep one observation per distinct block in the offline trace, including
    // detached blocks, so replay cannot change a block's parent or occupancy.
    observed: BTreeMap<Hash64, (Header, bool)>,
}

impl Clock {
    /// `accepted` is the expected anchor block hash, not the transaction ID.
    /// The anchor is edge zero. Only its selected children count toward VSS.
    pub fn new(accepted: Hash64, anchor: Header, lane: Lane, rates: [u64; 4]) -> Result<Self, Error> {
        if accepted != anchor.block || accepted == [0; 64] || anchor.parent == [0; 64] || anchor.parent == accepted {
            return Err(Error::InvalidAnchor);
        }
        let (cuts, insufficient) = Self::layout(lane, rates)?;
        let status = if insufficient {
            Status::StageCapacity
        } else if cuts[4] >= lane.max_edges {
            Status::EdgeLimit
        } else if anchor.daa >= lane.release_daa {
            Status::Expired
        } else {
            Status::Pending
        };
        Ok(Self { lane, cuts, earliest: 0, status, path: vec![accepted], observed: BTreeMap::from([(accepted, (anchor, false))]) })
    }

    /// Contract bounds independent of the observed acceptance header.
    pub(super) fn layout(lane: Lane, rates: [u64; 4]) -> Result<([u64; 5], bool), Error> {
        if lane.start_edges == 0
            || lane.phase_edges.contains(&0)
            || rates.contains(&0)
            || !(1..=1_000_000).contains(&lane.max_edges)
            || lane.freeze_from_daa == 0
            || lane.freeze_from_daa >= lane.release_daa
            || lane.release_daa >= lane.end_daa
        {
            return Err(Error::InvalidLane);
        }
        let mut cuts = [lane.start_edges; 5];
        let mut insufficient = false;
        for i in 0..4 {
            cuts[i + 1] = cuts[i].checked_add(lane.phase_edges[i]).ok_or(Error::InvalidLane)?;
            insufficient |= lane.phase_edges[i] < LOADS[i].div_ceil(rates[i]);
        }
        Ok((cuts, insufficient))
    }

    /// A signed edge floor may separate Ready from freeze. It cannot be
    /// increased after even one header has been observed, including undo.
    pub(super) fn bind_floor(&mut self, edge: u64) -> Result<(), Error> {
        if self.earliest != 0 || self.observed.len() != 1 || edge <= self.cuts[4] || edge > self.lane.max_edges {
            return Err(Error::InvalidLane);
        }
        self.earliest = edge;
        Ok(())
    }

    pub fn status(&self) -> Status {
        self.status
    }

    pub fn edges(&self) -> u64 {
        (self.path.len() - 1) as u64
    }

    /// A malformed observation leaves the prefix intact. A valid edge that
    /// misses a fixed cut ends this run, even if the next carrier is free.
    pub fn advance(&mut self, child: Header, occupied: bool) -> Result<Status, Error> {
        if self.status != Status::Pending {
            return Err(Error::Terminal);
        }
        let parent = self.observed[self.path.last().unwrap()].0;
        if child.parent != parent.block
            || child.block == [0; 64]
            || child.block == self.observed[&self.path[0]].0.parent
            || child.blue <= parent.blue
            || child.daa < parent.daa
        {
            return Err(Error::InvalidChild);
        }
        // Strictly increasing Blue excludes a second visit to any retained
        // ancestor with the same header, even when DAA does not move.
        if self.observed.get(&child.block).is_some_and(|old| *old != (child, occupied)) {
            return Err(Error::ConflictingObservation);
        }
        let status = self.next_status(child.parent, child.blue, child.daa, occupied)?;
        self.observed.insert(child.block, (child, occupied));
        self.path.push(child.block);
        self.status = status;
        Ok(self.status)
    }

    /// Check a template before its block ID exists. Never retain a forecast.
    /// The eventual observation also verifies header identity and replay.
    pub(super) fn next_status(&self, parent: Hash64, blue: u64, daa: u64, occupied: bool) -> Result<Status, Error> {
        if self.status != Status::Pending {
            return Err(Error::Terminal);
        }
        let tip = self.observed[self.path.last().unwrap()].0;
        if parent != tip.block || blue <= tip.blue || daa < tip.daa {
            return Err(Error::InvalidChild);
        }
        let edge = self.edges().checked_add(1).ok_or(Error::InvalidChild)?;
        Ok(self.evaluate(edge, blue, daa, occupied))
    }

    fn evaluate(&self, edge: u64, blue: u64, daa: u64, occupied: bool) -> Status {
        if daa >= self.lane.release_daa {
            return Status::Expired;
        }
        if let Some(i) = self.cuts.iter().position(|&cut| cut == edge) {
            if blue < self.lane.min_blue[i] {
                return Status::BlueFloor;
            }
        }
        // The last phase must already be visible in the parent. Test the
        // first eligible child, including the last allowed edge, exactly once.
        if edge >= self.earliest
            && edge > self.cuts[4]
            && daa >= self.lane.freeze_from_daa
            && blue >= self.lane.min_blue[5]
        {
            return if occupied { Status::OccupiedFreeze } else { Status::TimingOnly };
        }
        if edge == self.lane.max_edges {
            return Status::EdgeLimit;
        }
        Status::Pending
    }

    /// Restore only an exact ancestor of the current branch. If acceptance
    /// itself was detached, the caller must discard this clock. Never rewind
    /// an external signature journal or exposure record with this prefix.
    pub fn rewind(&mut self, parent: Header) -> Result<(), Error> {
        if self.observed.get(&parent.block).map(|v| v.0) != Some(parent) {
            return Err(Error::UnknownAncestor);
        }
        let index = self.path.iter().rposition(|id| *id == parent.block).ok_or(Error::UnknownAncestor)?;
        if index + 1 < self.path.len() {
            self.path.truncate(index + 1);
            // Only Pending can ever acquire a child.
            self.status = Status::Pending;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exercise all 64 bytes. Fixture IDs differ only in the last word.
    fn id(n: u64) -> Hash64 {
        let mut bytes = [0; 64];
        bytes[56..].copy_from_slice(&n.to_be_bytes());
        bytes
    }

    fn row(i: u64) -> Header {
        Header { block: id(i + 2), parent: id(i + 1), blue: 7 * i, daa: 100 + i / 2 }
    }

    fn lane() -> Lane {
        Lane {
            start_edges: 2,
            phase_edges: LOADS,
            min_blue: [0; 6],
            freeze_from_daa: 150,
            release_daa: 153,
            end_daa: 160,
            max_edges: 110,
        }
    }

    fn new(plan: Lane) -> Clock {
        Clock::new(row(0).block, row(0), plan, [1; 4]).unwrap()
    }

    fn through(clock: &mut Clock, last: u64) {
        for i in clock.edges() + 1..=last {
            assert_eq!(clock.advance(row(i), false), Ok(Status::Pending));
        }
    }

    #[test]
    fn blue_jumps_never_buy_edges_and_equal_daa_counts_twice() {
        let mut clock = new(lane());
        assert_eq!(clock.edges(), 0);
        assert_eq!(clock.cuts, [2, 50, 66, 82, 98]);
        through(&mut clock, 99);
        assert_eq!(clock.advance(row(100), false), Ok(Status::TimingOnly));
        assert_eq!(clock.edges(), 100);
        assert_eq!(clock.advance(row(101), false), Err(Error::Terminal));
    }

    #[test]
    fn each_fixed_cut_requires_its_own_blue_floor() {
        for (i, edge) in [2, 50, 66, 82, 98].iter().copied().enumerate() {
            let mut plan = lane();
            plan.min_blue[i] = row(edge).blue + 1;
            let mut clock = new(plan);
            through(&mut clock, edge - 1);
            assert_eq!(clock.advance(row(edge), false), Ok(Status::BlueFloor));
            assert_eq!(clock.advance(row(edge + 1), false), Err(Error::Terminal));
        }
    }

    #[test]
    fn freeze_requires_prior_phase_in_parent_and_both_lower_bounds() {
        let mut plan = Lane { freeze_from_daa: 149, max_edges: 99, ..lane() };
        let mut clock = new(plan);
        through(&mut clock, 98);
        assert_eq!(clock.advance(row(99), false), Ok(Status::TimingOnly));

        plan.max_edges = 101;
        plan.min_blue[5] = row(101).blue;
        let mut clock = new(plan);
        through(&mut clock, 100);
        assert_eq!(clock.advance(row(101), true), Ok(Status::OccupiedFreeze));
        assert_eq!(clock.advance(row(102), false), Err(Error::Terminal));
    }

    #[test]
    fn half_open_daa_cap_and_stalled_daa_are_independent_vetoes() {
        let mut clock = new(lane());
        through(&mut clock, 99);
        let jump = Header { daa: lane().release_daa, ..row(100) };
        assert_eq!(clock.advance(jump, false), Ok(Status::Expired));
        assert_eq!(clock.advance(row(101), false), Err(Error::Terminal));

        let mut clock = new(lane());
        for i in 1..=lane().max_edges {
            let status = if i == lane().max_edges { Status::EdgeLimit } else { Status::Pending };
            assert_eq!(clock.advance(Header { daa: 100, ..row(i) }, false), Ok(status));
        }
        assert_eq!(clock.advance(row(111), false), Err(Error::Terminal));
        let late = Header { daa: lane().release_daa, ..row(0) };
        assert_eq!(Clock::new(late.block, late, lane(), [1; 4]).unwrap().status(), Status::Expired);
    }

    #[test]
    fn limits_and_independent_stage_loads_are_checked_before_counting() {
        assert_eq!(new(Lane { max_edges: 98, ..lane() }).status(), Status::EdgeLimit);
        for i in 0..4 {
            let mut plan = lane();
            plan.phase_edges[i] -= 1;
            assert_eq!(new(plan).status(), Status::StageCapacity);
            let mut rates = [1; 4];
            rates[i] = u64::MAX;
            assert_eq!(Clock::new(row(0).block, row(0), plan, rates).unwrap().status(), Status::Pending);
        }
        for bad in [
            Lane { start_edges: 0, ..lane() },
            Lane { start_edges: u64::MAX, ..lane() },
            Lane { phase_edges: [0; 4], ..lane() },
            Lane { max_edges: 1_000_001, ..lane() },
            Lane { freeze_from_daa: 0, ..lane() },
            Lane { freeze_from_daa: lane().release_daa, ..lane() },
            Lane { end_daa: lane().release_daa, ..lane() },
        ] {
            assert_eq!(Clock::new(row(0).block, row(0), bad, [1; 4]).unwrap_err(), Error::InvalidLane);
        }
        assert_eq!(Clock::new(row(0).block, row(0), lane(), [1, 1, 0, 1]).unwrap_err(), Error::InvalidLane);
    }

    #[test]
    fn receipt_and_path_failures_leave_the_prefix_intact() {
        assert_eq!(Clock::new(id(3), row(0), lane(), [1; 4]).unwrap_err(), Error::InvalidAnchor);
        for anchor in
            [Header { block: id(0), ..row(0) }, Header { parent: id(0), ..row(0) }, Header { parent: row(0).block, ..row(0) }]
        {
            assert_eq!(Clock::new(anchor.block, anchor, lane(), [1; 4]).unwrap_err(), Error::InvalidAnchor);
        }
        let mut clock = new(lane());
        through(&mut clock, 4);
        for bad in [
            row(6),
            Header { block: id(0), ..row(5) },
            Header { block: row(0).parent, ..row(5) },
            Header { blue: row(4).blue, ..row(5) },
            Header { daa: row(4).daa - 1, ..row(5) },
        ] {
            assert_eq!(clock.advance(bad, false), Err(Error::InvalidChild));
        }
        let repeated = Header { block: row(2).block, ..row(5) };
        assert_eq!(clock.advance(repeated, false), Err(Error::ConflictingObservation));
        assert_eq!(clock.edges(), 4);
        through(&mut clock, 5);
    }

    #[test]
    fn rewind_restores_only_the_selected_prefix_and_never_edits_an_observation() {
        let mut clock = new(lane());
        through(&mut clock, 99);
        assert_eq!(clock.advance(row(100), true), Ok(Status::OccupiedFreeze));
        clock.rewind(row(100)).unwrap();
        assert_eq!(clock.status(), Status::OccupiedFreeze);
        assert_eq!(clock.rewind(Header { daa: 101, ..row(98) }), Err(Error::UnknownAncestor));
        assert_eq!(clock.edges(), 100);

        clock.rewind(row(99)).unwrap();
        assert_eq!(clock.advance(row(100), false), Err(Error::ConflictingObservation));
        assert_eq!(clock.advance(row(100), true), Ok(Status::OccupiedFreeze));
        clock.rewind(row(98)).unwrap();
        assert_eq!(clock.edges(), 98);
        let sibling = Header { block: id(701), ..row(99) };
        assert_eq!(clock.advance(sibling, false), Ok(Status::Pending));
        assert_eq!(clock.rewind(row(99)), Err(Error::UnknownAncestor));
        assert_eq!(clock.advance(row(100), true), Err(Error::InvalidChild));
        let reparented = Header { parent: sibling.block, ..row(100) };
        assert_eq!(clock.advance(reparented, true), Err(Error::ConflictingObservation));
        assert_eq!(clock.advance(Header { block: id(702), ..reparented }, false), Ok(Status::TimingOnly));

        clock.rewind(row(0)).unwrap();
        through(&mut clock, 99);
        assert_eq!(clock.advance(row(100), true), Ok(Status::OccupiedFreeze));
    }
}
