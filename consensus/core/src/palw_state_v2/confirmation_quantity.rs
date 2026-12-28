//! Purchasing observation up to the original threshold. Only selected, still
//! eligible successors can offset demand. This never grants release authority.
use crate::Hash64;
use kaspa_math::Uint512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmationQuantity {
    pub required_depth: u64,
    /// Distinct anchors, capped at required_depth.
    pub certified_depth: u64,
    pub missing_depth: u64,
    /// None on G14, whose original policy has no GC2 weight threshold.
    pub work: Option<ConfirmationWork>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmationWork {
    pub required_le_hex: Hash64,
    /// Full-width authenticated weight up to the required amount.
    pub certified_le_hex: Hash64,
    pub missing_le_hex: Hash64,
}

impl ConfirmationQuantity {
    pub(super) fn g14(required_depth: u64, certified: u64) -> Self {
        let certified_depth = required_depth.min(certified);
        Self { required_depth, certified_depth, missing_depth: required_depth - certified_depth, work: None }
    }

    pub(super) fn gc2(required_depth: u32, missing_depth: u32, required: Uint512, missing: Uint512) -> Self {
        // Both remainders are outputs of the same bounded, positive-only
        // selection pass. Do not re-run the selection on a different branch.
        Self {
            required_depth: required_depth.into(),
            certified_depth: (required_depth - missing_depth).into(),
            missing_depth: missing_depth.into(),
            work: Some(ConfirmationWork {
                required_le_hex: Hash64::from_bytes(required.to_le_bytes()),
                certified_le_hex: Hash64::from_bytes((required - missing).to_le_bytes()),
                missing_le_hex: Hash64::from_bytes(missing.to_le_bytes()),
            }),
        }
    }

    /// Independent thresholds. Check the selected tip and all other economic
    /// gates again before consuming the result.
    pub fn needs_follow_on(&self) -> bool {
        self.missing_depth != 0 || self.work.is_some_and(|w| w.missing_le_hex != Hash64::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g14_depth_shortfall_never_creates_a_gc2_work_requirement() {
        let q = ConfirmationQuantity::g14(3, 1);
        assert_eq!((q.missing_depth, q.work, q.needs_follow_on()), (2, None, true));
        assert!(!ConfirmationQuantity::g14(3, 4).needs_follow_on());
    }

    #[test]
    fn gc2_follow_on_keeps_full_width_work_separate_from_anchor_depth() {
        let mut high = [0; 64];
        high[63] = 1;
        let weight = Uint512::from_le_bytes(high);
        let count_short = ConfirmationQuantity::gc2(2, 1, weight, Uint512::ZERO);
        assert_eq!(count_short.work.unwrap().certified_le_hex, Hash64::from_bytes(high));
        assert!(count_short.needs_follow_on());
        let work_short = ConfirmationQuantity::gc2(2, 0, weight, Uint512::from(1u64));
        assert_eq!(work_short.missing_depth, 0);
        assert_eq!(work_short.work.unwrap().missing_le_hex, Hash64::from_bytes(Uint512::from(1u64).to_le_bytes()));
        assert!(work_short.needs_follow_on());
        assert!(!ConfirmationQuantity::gc2(2, 0, weight, Uint512::ZERO).needs_follow_on());
    }
}
