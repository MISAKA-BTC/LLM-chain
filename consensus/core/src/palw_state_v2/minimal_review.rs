//! Native authority boundary for the independently assigned G14 and Gate C pair.
//!
//! Calculated candidate orders and two valid signatures are necessary, but do
//! not establish a native selection, control-group identity, funded assignment,
//! or independently published Gate C randomness. Until those issuers are
//! connected, this namespace cannot acquire rows or mint an approval token.
//! Old P2 pools and the old two-purpose cycle certificate are never projected.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_minimal_review_v1::{MinimalCandidateSetV1, MinimalCandidateV1, MinimalProvisionalApprovalV1};
use std::io;

pub const PREFIX: &[u8] = b"MinimalReview/v1/";
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("unissued minimal review authority");

fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "minimal review requires native selection, operator-control, funded role and independent Gate C issuers",
    )
}
fn check_unissued_keys<'a>(mut keys: impl Iterator<Item = &'a Vec<u8>>) -> io::Result<()> {
    if keys.any(|key| key.starts_with(PREFIX)) {
        return Err(unsupported());
    }
    Ok(())
}
fn ensure_no_unissued_rows(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    check_unissued_keys(route.aux.keys().map(|(_, key)| key))
}

/// Only this native owner can construct an authenticated token. There is no
/// Borsh decoder or public constructor turning an advertised receipt into one.
#[derive(Clone, Debug)]
pub struct VerifiedMinimalApprovalV1 {
    receipt: MinimalProvisionalApprovalV1,
}
impl VerifiedMinimalApprovalV1 {
    pub fn receipt(&self) -> &MinimalProvisionalApprovalV1 {
        &self.receipt
    }
}

impl PalwChainStateV2 {
    pub fn minimal_review_candidate_set(&self, claim: Hash64) -> io::Result<Option<MinimalCandidateSetV1>> {
        if let Some(route) = &self.kernel_route {
            ensure_no_unissued_rows(route)?;
        }
        if self.minimal_selected_work(claim)?.is_some() {
            return Err(unsupported());
        }
        Ok(None)
    }
    pub fn minimal_review_g14_candidates(&self, claim: Hash64) -> io::Result<Option<Vec<MinimalCandidateV1>>> {
        Ok(self.minimal_review_candidate_set(claim)?.map(|set| set.candidates.into_iter().filter(|c| c.role_mask & 1 != 0).collect()))
    }
    pub fn verified_minimal_approval(&self, claim: Hash64) -> io::Result<Option<VerifiedMinimalApprovalV1>> {
        if let Some(route) = &self.kernel_route {
            let _ = approval_from_route(route, claim)?;
        }
        if self.minimal_selected_work(claim)?.is_some() {
            return Err(unsupported());
        }
        Ok(None)
    }
}

/// Snapshot callers use the same fail-closed issuer boundary as live callers.
/// A saved raw receipt cannot grant a Final or open a public evidence window.
pub(super) fn approval_from_route(route: &PalwKernelRouteStateV1, _claim: Hash64) -> io::Result<Option<MinimalProvisionalApprovalV1>> {
    ensure_no_unissued_rows(route)?;
    if route.aux.keys().any(|(_, key)| key.starts_with(super::minimal_selection::PREFIX)) {
        return Err(unsupported());
    }
    Ok(None)
}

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
    if let Some(route) = &state.kernel_route {
        ensure_no_unissued_rows(route).map_err(|_| INVALID)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unissued_saved_receipt_cannot_become_native_approval() {
        let mut keys = vec![b"existing/history".to_vec()];
        check_unissued_keys(keys.iter()).unwrap();
        keys.push([PREFIX, b"approval"].concat());
        assert_eq!(check_unissued_keys(keys.iter()).unwrap_err().kind(), io::ErrorKind::Unsupported);
    }
}
