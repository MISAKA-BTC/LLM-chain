//! The recovery review authenticates a parent state and an inclusion clock.
//! Ignore ordinary transfers, nonce and parent ordering, which may vary
//! between the holder's and the payer's independent template requests.
use kaspa_consensus_core::Hash64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryCandidate {
    selected: (Hash64, u64, u64),
    parents: Vec<Hash64>,
    daa: u64,
    blue: u64,
    root: Hash64,
}

impl RecoveryCandidate {
    pub(super) fn clocks(&self) -> ([u64; 2], [u64; 2]) {
        ([self.selected.1, self.selected.2], [self.daa, self.blue])
    }

    /// The selected header and candidate clocks are always (DAA, Blue).
    pub fn checked(
        selected: (Hash64, u64, u64),
        virtual_view: (Hash64, u64, &[Hash64]),
        direct_parents: &[Hash64],
        daa: u64,
        blue: u64,
        root: Hash64,
    ) -> Result<Self, &'static str> {
        let (tip, parent_daa, parent_blue) = selected;
        let (sink, virtual_daa, virtual_parents) = virtual_view;
        if sink != tip || daa != virtual_daa || daa < parent_daa || blue <= parent_blue {
            return Err("recovery template does not follow the selected and virtual clocks");
        }
        let mut parents = direct_parents.to_vec();
        let mut expected = virtual_parents.to_vec();
        parents.sort_unstable();
        expected.sort_unstable();
        if parents != expected || !parents.contains(&tip) || parents.windows(2).any(|p| p[0] == p[1]) {
            return Err("recovery template differs from the virtual parents");
        }
        Ok(Self { selected, parents, daa, blue, root })
    }
}

// The node's common recovery selector and native transition both
// require a singleton lifecycle carrier. Other transfers may coexist.
pub(super) fn recovery_slot<'a>(mut subnets: impl Iterator<Item = &'a kaspa_consensus_core::subnets::SubnetworkId>) -> bool {
    use kaspa_consensus_core::subnets::{SUBNETWORK_ID_COINBASE, SUBNETWORK_ID_PALW_LIFECYCLE};
    subnets.next() == Some(&SUBNETWORK_ID_COINBASE)
        && subnets.all(|id| id != &SUBNETWORK_ID_COINBASE && id != &SUBNETWORK_ID_PALW_LIFECYCLE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_needs_the_only_lifecycle_slot_but_keeps_transfers() {
        use kaspa_consensus_core::subnets::{
            SUBNETWORK_ID_COINBASE as CB, SUBNETWORK_ID_NATIVE as PAY, SUBNETWORK_ID_PALW_LIFECYCLE as DUTY,
        };
        assert!(recovery_slot([CB].iter()));
        assert!(recovery_slot([CB, PAY, PAY].iter()));
        for body in [vec![], vec![PAY], vec![CB, CB], vec![CB, DUTY], vec![CB, PAY, DUTY, PAY]] {
            assert!(!recovery_slot(body.iter()));
        }
    }

    #[test]
    fn same_sink_merge_requires_a_fresh_review_even_with_flat_daa() {
        let [tip, side, other, root] = [1, 2, 3, 4].map(Hash64::from_u64_word);
        let selected = (tip, 32_253, 131_284);
        let check = |parents: &[Hash64], direct: &[Hash64], daa, blue, state| {
            RecoveryCandidate::checked(selected, (tip, daa, parents), direct, daa, blue, state)
        };
        let original = check(&[tip], &[tip], 32_253, 131_285, root).unwrap();
        assert!(check(&[tip, side], &[tip], 32_253, 131_285, root).is_err());
        let merged = check(&[side, tip], &[tip, side], 32_253, 131_286, root).unwrap();
        assert_ne!(original, merged);
        assert_eq!(merged, check(&[tip, side], &[side, tip], 32_253, 131_286, root).unwrap());
        assert_ne!(merged, check(&[tip, other], &[other, tip], 32_253, 131_286, root).unwrap());
        assert_ne!(merged, check(&[tip, side], &[tip, side], 32_254, 131_286, root).unwrap());
        assert_ne!(merged, check(&[tip, side], &[tip, side], 32_253, 131_287, root).unwrap());
        assert_ne!(merged, check(&[tip, side], &[tip, side], 32_253, 131_286, other).unwrap());
    }

    #[test]
    fn virtual_daa_is_not_the_projected_start_of_the_signed_window() {
        let [tip, sibling, root] = [5, 6, 7].map(Hash64::from_u64_word);
        let selected = (tip, 400, 814);
        let check = |sink, virtual_daa, parents: &[Hash64], daa, blue| {
            RecoveryCandidate::checked(selected, (sink, virtual_daa, parents), parents, daa, blue, root)
        };
        assert!(check(tip, 400, &[tip], 400, 815).is_ok());
        assert!(check(tip, 400, &[tip], 401, 815).is_err());
        assert!(check(tip, 401, &[tip], 400, 815).is_err());
        assert!(check(tip, 399, &[tip], 399, 815).is_err());
        assert!(check(tip, 400, &[tip], 400, 814).is_err());
        assert!(check(tip, 400, &[tip, tip], 400, 815).is_err());
        assert!(check(tip, 400, &[], 400, 815).is_err());
        assert!(check(tip, 400, &[sibling], 400, 815).is_err());
        assert!(check(sibling, 400, &[tip, sibling], 400, 815).is_err());
    }
}
