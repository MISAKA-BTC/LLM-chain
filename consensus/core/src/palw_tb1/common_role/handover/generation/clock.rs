//! Independent score and acceptance clocks. A lower bound on future progress
//! can rule out an opening. Only a selected receipt can prove actual progress.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) struct Point {
    pub blue: u64,
    pub daa: u64,
}

impl Point {
    pub fn follows(self, parent: Self) -> bool {
        self.blue > parent.blue && self.daa >= parent.daa
    }

    /// Earliest possible start after the accepted ROLE result. The four
    /// serialized key registrations and predecessor authorization can overlap
    /// the wait for the old contract to end, never the epoch-start edge.
    pub fn can_open(self, from: u64, until: u64, exchange: u64, max_step: u64, protected_key_intake: bool) -> bool {
        if max_step == 0 || self.daa.max(from) >= until {
            return false;
        }
        // With protected intake the first child observes the result. Each
        // independent key may observe the previous one. Observe the last key
        // before approval, and approval before switching. The final two edges
        // below still cover switch observation and the first VSS carrier.
        let switch = if protected_key_intake { u64::from(super::key_intake::LAST_EDGE) + 4 } else { 6 };
        let edges = from.saturating_sub(self.daa).div_ceil(max_step).max(switch);
        self.blue.checked_add(edges).and_then(|start| start.checked_add(2)).is_some_and(|first| first <= exchange)
    }

    /// Joint Ready, registration, then EXEC close must be on separate edges.
    /// The close itself is exact. The Original must strictly precede PANEL.
    pub fn admits_paid(self, prepared: bool, ready: u64, exec: u64, panel: u64, release: u64) -> bool {
        let positioned =
            if prepared { self.blue == exec } else { self.blue > ready && self.blue.checked_add(2).is_some_and(|b| b <= exec) };
        positioned && self.daa < release && exec.checked_add(8).is_some_and(|first| first < panel)
    }

    /// The first possible carrier after the parent containing all prerequisites.
    /// Score differences are never used as evidence for confirmation depth.
    pub fn carrier(self, parent: Self, close: u64, edges: u64, from: u64, end: u64) -> bool {
        self.follows(parent) && from <= self.daa && self.daa < end && close.checked_add(edges).is_some_and(|first| self.blue >= first)
    }
}

#[cfg(test)]
mod tests {
    use super::Point;
    #[test]
    fn first_opening_depends_on_both_actual_scores() {
        let p = Point { blue: 500, daa: 11 };
        assert!(!p.can_open(36, 50, 510, 3, false));
        assert!(p.can_open(36, 50, 511, 3, false));
        assert!(!p.can_open(11, 50, 507, 3, false));
        assert!(p.can_open(11, 50, 508, 3, false));
        assert!(!p.can_open(50, 50, 999, 3, false));
        assert!(!p.can_open(11, 50, 999, 0, false));
        assert!(!Point { blue: u64::MAX - 7, daa: 11 }.can_open(11, 50, u64::MAX, 1, false));
    }
    #[test]
    fn protected_keys_need_observation_edges_and_the_original_daa_floor() {
        let p = Point { blue: 500, daa: 11 };
        assert!(p.can_open(11, 50, 508, 3, false));
        assert!(!p.can_open(11, 50, 510, 3, true));
        assert!(p.can_open(11, 50, 511, 3, true));
        assert!(!p.can_open(39, 50, 511, 3, true));
        assert!(p.can_open(39, 50, 512, 3, true));
        assert!(!p.can_open(50, 50, 512, 3, true));
        assert!(!Point { blue: u64::MAX - 10, daa: 11 }.can_open(11, 50, u64::MAX, 1, true));
    }
    #[test]
    fn registration_and_original_need_distinct_positions() {
        let p = Point { blue: 20, daa: 5 };
        assert!(p.admits_paid(false, 19, 22, 31, 6));
        assert!(!p.admits_paid(false, 19, 21, 31, 6));
        assert!(!p.admits_paid(false, 19, 22, 30, 6));
        assert!(p.admits_paid(true, 17, 20, 29, 6));
        assert!(!p.admits_paid(true, 17, 19, 29, 6));
        assert!(!p.admits_paid(true, 17, 20, 29, 5));
    }
    #[test]
    fn rederive_on_replacement_parent_preserving_original_bounds() {
        let candidate = Point { blue: 15, daa: 7 };
        let permits = |blue, daa| candidate.carrier(Point { blue, daa }, 10, 5, 7, 8);
        assert!(permits(14, 7));
        assert!(!permits(15, 7));
        assert!(!permits(12, 8));
        let parent = Point { blue: 12, daa: 7 };
        assert!(!candidate.carrier(parent, 10, 6, 7, 8));
        assert!(!candidate.carrier(parent, 10, 5, 7, 7));
        assert!(!candidate.carrier(parent, u64::MAX, 5, 7, 8));
    }
}
