//! Selected-state projection for new offers only. ACTIVE and its Original
//! successor are the single ledger of Job demand, not two reservations.
use super::{ClaimCapacityHold, PalwChainStateV2, PalwStateV2Error, bad, projected_hold_at, shared_job_capacity_at};
use crate::config::params::Params;
use std::io;

impl PalwChainStateV2 {
    /// Additional admission check for an explicitly activated contract.
    /// Disabled profiles need no shared ledger, even on historical replay.
    pub fn fast_job_shared_capacity_hold(&self, params: &Params, daa: u64) -> io::Result<Option<ClaimCapacityHold>> {
        if !shared_job_capacity_at(params, daa) {
            return Ok(None);
        }
        self.fast_job_batch_capacity_hold(params, daa, 1)
    }

    pub(in crate::palw_state_v2) fn fast_job_batch_capacity_hold(
        &self, params: &Params, daa: u64, jobs: usize,
    ) -> io::Result<Option<ClaimCapacityHold>> {
        let profile = params.palw_fast_final600_at(daa).ok_or_else(|| io::Error::other("missing active shared Job profile"))?;
        let native =
            params.palw_winner_service_capacity_at(daa).ok_or_else(|| io::Error::other("missing shared Job native supply"))?;
        projected_hold_at(self, daa, profile.court, native, jobs, shared_job_capacity_at(params, daa)).map_err(io::Error::other)
    }
}

pub(super) fn material_hold(
    (registered, assigned): (u128, u128),
    (other, shared_limit): (u128, u64),
    bytes_per_job: u64,
    local_limit: u64,
    jobs: usize,
) -> Result<Option<ClaimCapacityHold>, PalwStateV2Error> {
    if bytes_per_job == 0 || jobs == 0 {
        return Err(bad("empty shared Job reservation"));
    }
    let extra = u128::from(bytes_per_job).checked_mul(jobs as u128).ok_or_else(|| bad("shared Job demand overflow"))?;
    let winner =
        registered.checked_add(assigned).and_then(|n| n.checked_add(extra)).ok_or_else(|| bad("Job winner stock overflow"))?;
    let all = other.checked_add(winner).ok_or_else(|| bad("shared Job stock overflow"))?;
    if winner > u128::from(local_limit) {
        return Ok(Some(ClaimCapacityHold::Material { bytes: winner - u128::from(local_limit) }));
    }
    Ok((all > u128::from(shared_limit)).then(|| ClaimCapacityHold::SharedMaterial { bytes: all - u128::from(shared_limit) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_and_local_ceilings_include_the_whole_batch() {
        assert_eq!(material_hold((2, 3), (3, 12), 2, 9, 2).unwrap(), None);
        assert_eq!(material_hold((2, 3), (3, 12), 2, 8, 2).unwrap(), Some(ClaimCapacityHold::Material { bytes: 1 }));
        let hold = material_hold((2, 3), (3, 11), 2, 9, 2).unwrap().unwrap();
        assert_eq!(hold, ClaimCapacityHold::SharedMaterial { bytes: 1 });
        assert_eq!(hold.into_error().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn earlier_ordered_job_consumes_room_and_original_transfer_does_not_reopen_it() {
        let one = |winner| material_hold(winner, (3, 11), 2, 9, 1).unwrap();
        assert_eq!(one((2, 3)), None);
        assert_eq!(one((2, 5)), Some(ClaimCapacityHold::SharedMaterial { bytes: 1 }));
        assert_eq!(one((4, 3)), one((2, 5)));
    }

    #[test]
    fn invalid_projection_is_never_a_retryable_shortage() {
        for (registered, assigned, other, bytes, count) in
            [(0, 0, 0, 1, 0), (0, 0, 0, 0, 1), (u128::MAX, 1, 0, 1, 1), (u128::MAX, 0, 0, 1, 1), (0, 0, u128::MAX, 1, 1)]
        {
            assert!(material_hold((registered, assigned), (other, 12), bytes, 9, count).is_err());
        }
    }

    #[test]
    fn legacy_profile_needs_no_selected_ledger() {
        let state = PalwChainStateV2::genesis();
        let mut params = crate::config::params::palw_t12_shipped_params();
        params.palw_tb1_generation = None;
        assert_eq!(state.fast_job_shared_capacity_hold(&params, 0).unwrap(), None);
    }
}
