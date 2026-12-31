//! Volatile transport hints only. No selection, signing, publication or
//! admission decision can be recovered from this record.
use super::Hash64;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Anchor {
    pub tip: Hash64,
    pub import: u64,
    pub assignment: Hash64,
    pub activation: Hash64,
    pub seat: usize,
    pub key_blocks: [Hash64; 4],
    pub rounds: (Hash64, Option<Hash64>),
}

impl Anchor {
    // Called only after native exchange_windows has reopened the selected
    // booking, checked the current keys/channels and computed fresh cuts.
    // The paid round commits to all three terms. None means ROLE alone.
    pub(super) fn follows(self, previous: Self, ancestor: impl FnOnce(Hash64, Hash64) -> bool) -> bool {
        self == Self { tip: self.tip, ..previous } && (previous.tip == self.tip || ancestor(previous.tip, self.tip))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn anchor() -> Anchor {
        let id = Hash64::from_u64_word;
        Anchor {
            tip: id(1),
            import: 2,
            assignment: id(3),
            activation: id(4),
            seat: 0,
            key_blocks: [id(5); 4],
            rounds: (id(6), Some(id(7))),
        }
    }

    #[test]
    fn require_continuous_selected_branch_and_the_same_authenticated_scope() {
        let old = anchor();
        let other = Hash64::from_u64_word(9);
        assert!(old.follows(old, |_, _| panic!("same block")));
        let next = Anchor { tip: other, ..old };
        assert!(next.follows(old, |a, b| a == old.tip && b == other));
        assert!(!next.follows(old, |_, _| false));
        for changed in [
            Anchor { seat: 1, ..next },
            Anchor { import: 3, ..next },
            Anchor { assignment: other, ..next },
            Anchor { activation: other, ..next },
            Anchor { key_blocks: [other; 4], ..next },
            Anchor { rounds: (other, old.rounds.1), ..next },
            Anchor { rounds: (old.rounds.0, None), ..next },
            Anchor { rounds: (old.rounds.0, Some(other)), ..next },
        ] {
            assert!(!changed.follows(old, |_, _| true));
        }
    }

    #[test]
    fn one_success_per_selected_tip_reaches_all_thirty_role_routes_before_cut() {
        use super::super::dealer_routes::Outbound;
        use std::time::Instant;

        // A temporary unavailable projection between every two polls used
        // to restart the sweep from slot zero on each selected child.
        let mut routes = Outbound::default();
        let mut done = [false; 120];
        let mut previous = anchor();
        let open = [None, None, Some((100, 100))];
        let now = Instant::now();
        for i in 2..=31 {
            let next = Anchor { tip: Hash64::from_u64_word(i), ..previous };
            if !next.follows(previous, |a, b| a == previous.tip && b == next.tip) {
                routes = Outbound::default();
                done.fill(false);
            }
            let slot = routes.select(now, 0, &done, open, |_, _| Ok(true), || Ok(false)).unwrap().unwrap();
            assert_eq!((slot % 24) / 8, 2);
            assert!(!std::mem::replace(&mut done[slot], true));
            previous = next;
        }
        assert_eq!(done.iter().filter(|v| **v).count(), 30);
        assert_eq!(routes.select(now, 0, &done, open, |_, _| Ok(true), || Ok(false)).unwrap(), None);
        assert_eq!(routes.select(now, 0, &[false; 120], [None; 3], |_, _| panic!(), || panic!()).unwrap(), None);
    }
}
