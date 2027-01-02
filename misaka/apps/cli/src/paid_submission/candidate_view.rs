//! A selected tip alone does not identify the next paid close. A side
//! parent can change the virtual clock while the selected tip stays put.
use kaspa_consensus_core::{Hash64, header::Header};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct View {
    pub tip: Hash64,
    daa: u64,
    parents: Vec<Hash64>,
}

impl View {
    pub fn new(tip: Hash64, daa: u64, mut parents: Vec<Hash64>) -> Self {
        parents.sort_unstable();
        Self { tip, daa, parents }
    }

    fn follows(&self, selected: (Hash64, u64, u64), parents: &[Hash64], next: (u64, u64)) -> bool {
        let (tip, blue, daa) = selected;
        tip == self.tip
            && next.0 > blue
            && next.1 >= daa
            && next.1 == self.daa
            && self.parents.contains(&tip)
            && self.parents.windows(2).all(|pair| pair[0] != pair[1])
            && *self == Self::new(tip, next.1, parents.to_vec())
    }

    pub fn matches_template(&self, selected: (Hash64, u64, u64), header: &Header) -> bool {
        self.follows(selected, header.direct_parents(), (header.blue_score, header.daa_score))
    }

    // A wake-up is never a signing grant. Check the synchronized template
    // against both observations and compare the state root again after I/O.
    pub fn exec(&self, selected: (Hash64, u64, u64), header: &Header, current: &Self) -> Option<Exec> {
        let next = (header.blue_score, header.daa_score);
        (self == current && self.matches_template(selected, header)).then_some(Exec { clock: next, root: header.palw_state_root })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Exec {
    pub clock: (u64, u64),
    root: Hash64,
}

impl Exec {
    // Display-only. This snapshot cannot authorize signing. Keep the
    // normalized parent set and candidate root even at an unchanged DAA.
    pub fn observation(&self, view: &View) -> serde_json::Value {
        serde_json::json!({"sink":view.tip,"parents":view.parents,"stateRoot":self.root,
            "blueScore":self.clock.0,"daa":self.clock.1})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_exec_close_may_arrive_at_the_same_tip_but_the_candidate_must_survive_review() {
        use kaspa_consensus_core::palw_tb1::freeze::{Tb1MiningPurpose, Tb1MiningRound};
        let [tip, side, other] = [1, 2, 3].map(Hash64::from_u64_word);
        // Real T12 clocks with an illustrative EXEC deadline.
        let head = (tip, 131_035, 32_129);
        let round = Tb1MiningRound {
            chain_id: [0; 64],
            roster_root: [0; 64],
            role_epoch: 1,
            logical_round: 0,
            purpose: Tb1MiningPurpose::Exec,
            schedule_id: [0; 64],
            close_blue_score: 131_037,
            release_from_daa: 32_131,
            deadline_exclusive_daa: 32_135,
        };
        let first = View::new(tip, 32_129, vec![tip]);
        let merged = View::new(tip, 32_130, vec![tip, side]);
        let mut early = Header::from_precomputed_hash(Hash64::default(), vec![tip]);
        early.blue_score = 131_036;
        early.daa_score = 32_129;
        let (blue, daa) = first.exec(head, &early, &first).unwrap().clock;
        assert!(!round.accepts_exec_close_at(blue, daa));
        assert!(merged.exec(head, &early, &merged).is_none());
        let mut exact = Header::from_precomputed_hash(Hash64::default(), vec![side, tip]);
        exact.blue_score = 131_037;
        exact.daa_score = 32_130;
        exact.palw_state_root = tip;
        let reviewed = merged.exec(head, &exact, &merged).unwrap();
        assert!(round.accepts_exec_close_at(reviewed.clock.0, reviewed.clock.1));
        assert_eq!(merged.exec(head, &exact, &merged), Some(reviewed));
        assert_eq!(merged.exec(head, &exact, &first), None);
        let replaced = View::new(tip, 32_130, vec![tip, other]);
        assert_eq!(merged.exec(head, &exact, &replaced), None);
        exact.palw_state_root = other;
        assert_ne!(merged.exec(head, &exact, &merged), Some(reviewed));
        assert_ne!(merged.exec(head, &exact, &merged).unwrap().observation(&merged), reviewed.observation(&merged));
        assert_ne!(reviewed.observation(&merged), reviewed.observation(&replaced));
        exact.palw_state_root = tip;
        exact.blue_score += 1;
        let later = merged.exec(head, &exact, &merged).unwrap();
        assert_ne!(later, reviewed);
        assert!(!round.accepts_exec_close_at(later.clock.0, later.clock.1));
        assert!(!round.accepts_exec_close_at(reviewed.clock.0, round.release_from_daa));
    }

    #[test]
    fn same_sink_merge_wakes_both_watchers_but_parent_reordering_does_not() {
        let [tip, side] = [1, 2].map(Hash64::from_u64_word);
        let merged = View::new(tip, 10, vec![tip, side]);
        assert_ne!(View::new(tip, 10, vec![tip]), merged);
        assert_ne!(View::new(tip, 11, vec![tip, side]), merged);
        assert_ne!(View::new(side, 10, vec![tip, side]), merged);
        assert_eq!(View::new(tip, 10, vec![side, tip]), merged);
    }

    #[test]
    fn candidate_requires_the_selected_tip_exact_parents_and_virtual_clock() {
        let [tip, side, other] = [1, 2, 3].map(Hash64::from_u64_word);
        let merged = View::new(tip, 10, vec![tip, side]);
        let head = (tip, 18, 10);
        assert!(merged.follows(head, &[side, tip], (20, 10)));
        assert!(!merged.follows(head, &[tip], (20, 10)));
        assert!(!merged.follows(head, &[tip, other], (20, 10)));
        assert!(!merged.follows(head, &[tip, side], (18, 10)));
        assert!(!merged.follows(head, &[tip, side], (20, 11)));
        assert!(!merged.follows((tip, 18, 11), &[tip, side], (20, 10)));
        assert!(!merged.follows((side, 18, 10), &[tip, side], (20, 10)));
        for invalid in [vec![], vec![side], vec![tip, tip]] {
            assert!(!View::new(tip, 10, invalid.clone()).follows(head, &invalid, (20, 10)));
        }
    }
}
