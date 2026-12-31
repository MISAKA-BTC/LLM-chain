//! Native natural-winner projection for the versioned minimal review profile.
//! The selected work comes only from the admitted Original and retained signed
//! Job/candidate snapshot. The obsolete target-free namespace stays rejected.
use super::*;
use crate::palw_minimal_review_v1::SelectedMinimalWorkV1;
use std::io;

pub const PREFIX: &[u8] = b"MinimalSelection/v1/";
impl PalwChainStateV2 {
    pub fn minimal_selected_work(&self, claim: Hash64) -> io::Result<Option<SelectedMinimalWorkV1>> {
        if self.kernel_route.as_ref().is_some_and(|route| route.aux.keys().any(|(_, key)| key.starts_with(PREFIX))) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "obsolete target-free authority row"));
        }
        Ok(self.minimal_review_candidate_set(claim)?.map(|set| set.source))
    }
}

const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("unissued target-free Claim selection authority");

pub(super) fn check_delta(delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    if delta.entries.iter().any(|entry| {
        matches!(entry,
        PalwDeltaEntryV2::KernelRouteRow { key, .. } if key.starts_with(PREFIX))
    }) {
        return Err(INVALID);
    }
    Ok(())
}

pub(super) fn validate_restored_state(state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
    if state.kernel_route.as_ref().is_some_and(|route| route.aux.keys().any(|(_, key)| key.starts_with(PREFIX))) {
        return Err(INVALID);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordinary_and_replayed_deltas_cannot_create_unissued_selection_authority() {
        let point = PalwBlockContextV2 { block: Hash64::from_bytes([1; 64]), daa_score: 1, blue_score: 1, subsidy: 0 };
        let mut delta = PalwStateDeltaV2 { point, entries: Vec::new() };
        assert!(check_delta(&delta).is_ok());
        delta.entries.push(PalwDeltaEntryV2::KernelRouteRow {
            table: 1,
            key: [PREFIX, b"selected"].concat(),
            old: None,
            new: Some(vec![1, 2, 3]),
        });
        assert!(check_delta(&delta).is_err());
        if let PalwDeltaEntryV2::KernelRouteRow { old, new, .. } = &mut delta.entries[0] {
            std::mem::swap(old, new);
        }
        assert!(check_delta(&delta).is_err());
    }
}
