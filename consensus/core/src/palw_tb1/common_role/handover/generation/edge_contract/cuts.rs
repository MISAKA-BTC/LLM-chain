//! Selected headers for the inactive edge-based contract only.
//!
//! The caller authenticates the first child observing acceptance and each
//! selected descendant against the same assignment, purpose and state.
//! A complete set of positions still needs the native VSS transcript,
//! qualification and reservation checks. Never patch a signed Blue plan.

pub use super::super::selected_edges::Error;
use super::super::selected_edges::{Clock, Header, Lane, Status};

#[derive(Debug)]
pub struct Cuts {
    clock: Clock,
    ordinals: [u64; 5],
    phases: [Option<Header>; 5],
    freeze: Option<Header>,
}

impl Cuts {
    /// The observation child is edge zero, outside all five VSS cuts.
    pub fn new(anchor: Header, lane: Lane, rates: [u64; 4]) -> Result<Self, Error> {
        let clock = Clock::new(anchor.block, anchor, lane, rates)?;
        let mut ordinals = [lane.start_edges; 5];
        for (i, width) in lane.phase_edges.into_iter().enumerate() {
            ordinals[i + 1] = ordinals[i].checked_add(width).ok_or(Error::InvalidLane)?;
        }
        Ok(Self { clock, ordinals, phases: [None; 5], freeze: None })
    }

    pub(super) fn with_floor(anchor: Header, lane: Lane, rates: [u64; 4], edge: u64) -> Result<Self, Error> {
        let mut cuts = Self::new(anchor, lane, rates)?;
        cuts.clock.bind_floor(edge)?;
        Ok(cuts)
    }

    /// Observed distance from the accepting child. Never a Blue estimate.
    pub fn edges(&self) -> u64 {
        self.clock.edges()
    }

    pub fn status(&self) -> Status {
        self.clock.status()
    }

    /// Store the actual header only after the clock accepts this edge.
    /// The caller pins the real candidate clock and verifies marker ownership.
    /// This read neither consumes a slot nor authenticates the Ready transcript.
    pub fn next_status(&self, parent: [u8; 64], blue: u64, daa: u64, occupied: bool) -> Result<Status, Error> {
        self.clock.next_status(parent, blue, daa, occupied)
    }

    /// A failed floor or a lost freeze has no replacement on this branch.
    pub fn advance(&mut self, child: Header, occupied: bool) -> Result<Status, Error> {
        let status = self.clock.advance(child, occupied)?;
        match status {
            Status::Pending => {
                if let Some(i) = self.ordinals.iter().position(|&edge| edge == self.clock.edges()) {
                    self.phases[i] = Some(child);
                }
            }
            Status::TimingOnly => self.freeze = Some(child),
            _ => {}
        }
        Ok(status)
    }

    /// Private exchange is exclusive of the first selected phase header.
    /// A Blue jump alone does not consume a selected edge.
    pub(super) fn exchange_open(&self, daa: u64, release: u64) -> bool {
        self.status() == Status::Pending && self.edges() < self.ordinals[0] && self.phases[0].is_none() && daa < release
    }

    /// Parent state that admits the next public message. The right cut is
    /// inclusive for the carrying child and exclusive for a new parent.
    pub fn publication(&self) -> Option<(usize, Header, u64)> {
        let phase = self.phases.partition_point(Option::is_some).checked_sub(1)?;
        if self.status() != Status::Pending || phase >= 4 || self.edges() >= self.ordinals[phase + 1] {
            return None;
        }
        Some((phase, self.phases[phase]?, self.ordinals[phase].checked_sub(self.ordinals[0])?))
    }

    /// The candidate has no hash yet. Return the five actual phase headers
    /// only at the first eligible child of this exact parent.
    pub(super) fn freeze_prefix(&self, parent: [u8; 64], blue: u64, daa: u64) -> Option<[Header; 5]> {
        if self.status() != Status::Pending || self.next_status(parent, blue, daa, false).ok()? != Status::TimingOnly {
            return None;
        }
        let [a, b, c, d, e] = self.phases;
        Some([a?, b?, c?, d?, e?])
    }

    /// Earlier phase anchors are needed to verify messages before freeze.
    /// A failed run retains its observed prefix for diagnosis only.
    pub fn phase_positions(&self) -> [Option<Header>; 5] {
        self.phases
    }

    /// Exchange, complaint, reveal, consistency, Ready, then the first
    /// eligible freeze. Neither partial nor unsuccessful runs return a set.
    pub fn positions(&self) -> Option<[Header; 6]> {
        let [exchange, complaint, reveal, consistent, ready] = self.phases;
        Some([exchange?, complaint?, reveal?, consistent?, ready?, self.freeze?])
    }

    /// A rollback before the anchor requires a new authenticated origin.
    /// Reapply replacement children with advance, preserving the same lane.
    pub fn rewind(&mut self, parent: Header) -> Result<(), Error> {
        self.clock.rewind(parent)?;
        let kept = self.clock.edges();
        for (phase, edge) in self.phases.iter_mut().zip(self.ordinals) {
            if edge > kept {
                *phase = None;
            }
        }
        if self.status() != Status::TimingOnly {
            self.freeze = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u64) -> [u8; 64] {
        let mut bytes = [0; 64];
        bytes[56..].copy_from_slice(&n.to_be_bytes());
        bytes
    }

    fn row(i: u64) -> Header {
        Header { block: id(i + 2), parent: id(i + 1), blue: 100 + i * 7, daa: 40 + i / 2 }
    }

    fn lane() -> Lane {
        Lane {
            start_edges: 2,
            phase_edges: [2, 1, 2, 1],
            min_blue: [0; 6],
            freeze_from_daa: 45,
            release_daa: 46,
            end_daa: 48,
            max_edges: 11,
        }
    }

    fn new(plan: Lane) -> Cuts {
        Cuts::new(row(0), plan, [24, 16, 8, 16]).unwrap()
    }

    fn prefix(cuts: &mut Cuts, from: u64, to: u64) {
        for i in from..=to {
            assert_eq!(cuts.advance(row(i), false), Ok(Status::Pending));
            assert_eq!(cuts.positions(), None);
        }
    }

    #[test]
    fn exchange_stops_at_the_selected_cut_or_original_release() {
        let mut cuts = new(lane());
        prefix(&mut cuts, 1, 1);
        assert!(cuts.exchange_open(40, 46));
        assert!(!cuts.exchange_open(46, 46));
        prefix(&mut cuts, 2, 2);
        assert!(!cuts.exchange_open(41, 46));
        cuts.rewind(row(1)).unwrap();
        assert!(cuts.exchange_open(40, 46));
    }

    #[test]
    fn actual_phases_do_not_use_blue_distance_and_end_at_ready() {
        let mut cuts = new(lane());
        let expected = [None, None, Some((0, 2)), Some((0, 2)), Some((1, 4)), Some((2, 5)), Some((2, 5)), Some((3, 7)), None];
        for (edge, phase) in expected.into_iter().enumerate() {
            if edge != 0 {
                prefix(&mut cuts, edge as u64, edge as u64);
            }
            assert_eq!(cuts.publication(), phase.map(|(p, at)| (p, row(at), at - 2)));
        }
        cuts.rewind(row(4)).unwrap();
        assert_eq!(cuts.publication(), Some((1, row(4), 2)));
        let mut replacement = row(5);
        replacement.block = id(130);
        replacement.blue += 90;
        cuts.advance(replacement, false).unwrap();
        assert_eq!(cuts.publication(), Some((2, replacement, 3)));
    }

    #[test]
    fn freeze_prefix_is_bound_to_the_actual_parent_and_cannot_reopen_after_occupation() {
        let mut cuts = new(lane());
        prefix(&mut cuts, 1, 9);
        assert_eq!(cuts.freeze_prefix(row(9).block, 215, 45), Some([2, 4, 5, 7, 8].map(row)));
        assert_eq!(cuts.freeze_prefix(row(8).block, 215, 45), None);
        assert_eq!(cuts.freeze_prefix(row(9).block, 215, 46), None);
        assert_eq!(cuts.advance(row(10), true), Ok(Status::OccupiedFreeze));
        assert_eq!(cuts.freeze_prefix(row(10).block, 215, 45), None);
        cuts.rewind(row(7)).unwrap();
        let replacement = Header { block: id(91), ..row(8) };
        cuts.advance(replacement, false).unwrap();
        cuts.advance(Header { parent: replacement.block, block: id(92), ..row(9) }, false).unwrap();
        assert_eq!(cuts.freeze_prefix(row(9).block, 215, 45), None);
        assert_eq!(cuts.freeze_prefix(id(92), 215, 45).unwrap()[4], replacement);
    }

    #[test]
    fn template_review_matches_selected_freeze_without_advancing() {
        let mut plan = lane();
        plan.min_blue[5] = 168;
        for (blue, daa, occupied, expected) in [
            (167, 45, false, Status::Pending),
            (168, 45, false, Status::TimingOnly),
            (180, 45, false, Status::TimingOnly),
            (180, 45, true, Status::OccupiedFreeze),
            (180, 46, false, Status::Expired),
        ] {
            let mut cuts = new(plan);
            prefix(&mut cuts, 1, 9);
            let parent = row(9);
            let phases = cuts.phase_positions();
            assert_eq!(cuts.next_status(row(8).block, blue, daa, occupied), Err(Error::InvalidChild));
            assert_eq!(cuts.next_status(parent.block, parent.blue, daa, occupied), Err(Error::InvalidChild));
            assert_eq!(cuts.next_status(parent.block, blue, parent.daa - 1, occupied), Err(Error::InvalidChild));
            assert_eq!(cuts.next_status(parent.block, blue, daa, occupied), Ok(expected));
            assert_eq!(cuts.edges(), 9);
            assert_eq!(cuts.phase_positions(), phases);
            assert!(cuts.positions().is_none());
            let child = Header { blue, daa, ..row(10) };
            assert_eq!(cuts.advance(child, occupied), Ok(expected));
            if expected != Status::Pending {
                assert_eq!(cuts.next_status(child.block, blue + 1, daa, false), Err(Error::Terminal));
            }
        }
    }

    #[test]
    fn blue_jumps_and_flat_daa_preserve_the_actual_phase_headers() {
        let mut cuts = new(lane());
        assert_eq!(cuts.phase_positions(), [None; 5]);
        prefix(&mut cuts, 1, 5);
        assert_eq!(cuts.phase_positions(), [Some(row(2)), Some(row(4)), Some(row(5)), None, None]);
        prefix(&mut cuts, 6, 9);
        assert_eq!(cuts.phase_positions(), [2, 4, 5, 7, 8].map(|i| Some(row(i))));
        assert_eq!(cuts.advance(row(10), false), Ok(Status::TimingOnly));
        let expected = [2, 4, 5, 7, 8, 10].map(row);
        assert_eq!(cuts.positions(), Some(expected));
        cuts.rewind(row(10)).unwrap();
        assert_eq!(cuts.advance(row(11), false), Err(Error::Terminal));
        assert_eq!(cuts.positions(), Some(expected));
    }

    #[test]
    fn failed_clocks_never_publish_a_cut_set() {
        let mut cuts = new(lane());
        prefix(&mut cuts, 1, 9);
        assert_eq!(cuts.advance(row(10), true), Ok(Status::OccupiedFreeze));
        assert_eq!(cuts.advance(row(11), false), Err(Error::Terminal));
        assert_eq!(cuts.positions(), None);
        cuts.rewind(row(9)).unwrap();
        assert_eq!(cuts.advance(row(10), false), Err(Error::ConflictingObservation));
        assert_eq!(cuts.positions(), None);

        let mut cuts = new(Lane { max_edges: 9, ..lane() });
        prefix(&mut cuts, 1, 8);
        assert_eq!(cuts.advance(row(9), false), Ok(Status::EdgeLimit));
        assert_eq!(cuts.positions(), None);

        let mut cuts = new(lane());
        prefix(&mut cuts, 1, 9);
        assert_eq!(cuts.advance(Header { daa: lane().release_daa, ..row(10) }, false), Ok(Status::Expired));
        assert_eq!(cuts.positions(), None);

        let mut plan = lane();
        plan.min_blue[1] = row(4).blue + 1;
        let mut cuts = new(plan);
        prefix(&mut cuts, 1, 3);
        assert_eq!(cuts.advance(row(4), false), Ok(Status::BlueFloor));
        assert_eq!(cuts.phase_positions(), [Some(row(2)), None, None, None, None]);
        assert_eq!(cuts.positions(), None);
    }

    #[test]
    fn rewind_retains_only_exact_ancestors_then_replays_either_branch() {
        let mut cuts = new(lane());
        prefix(&mut cuts, 1, 9);
        cuts.advance(row(10), false).unwrap();
        let original = cuts.positions().unwrap();
        assert_eq!(cuts.rewind(Header { parent: id(700), ..row(4) }), Err(Error::UnknownAncestor));
        assert_eq!(cuts.positions(), Some(original));

        cuts.rewind(row(4)).unwrap();
        assert_eq!(cuts.phase_positions(), [Some(row(2)), Some(row(4)), None, None, None]);
        assert_eq!(cuts.positions(), None);
        let sibling = |i| Header { block: id(700 + i), parent: if i == 5 { row(4).block } else { id(699 + i) }, ..row(i) };
        for i in 5..=10 {
            cuts.advance(sibling(i), false).unwrap();
        }
        assert_eq!(cuts.rewind(row(7)), Err(Error::UnknownAncestor));
        assert_eq!(cuts.positions(), Some([row(2), row(4), sibling(5), sibling(7), sibling(8), sibling(10)]));

        cuts.rewind(row(0)).unwrap();
        assert_eq!(cuts.phase_positions(), [None; 5]);
        assert_eq!(cuts.advance(row(2), false), Err(Error::InvalidChild));
        prefix(&mut cuts, 1, 9);
        cuts.advance(row(10), false).unwrap();
        assert_eq!(cuts.positions(), Some(original));
    }
}
