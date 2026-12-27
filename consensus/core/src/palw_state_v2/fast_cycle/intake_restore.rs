//! RFC-0006 and RFC-0018. Decoding an internally consistent receipt is
//! insufficient when the selected chain has a different intake schedule.
use super::super::restore_scratch::Scratch;
use super::*;
use crate::palw_fast_final600::cycle::ResidentIntake;

fn check_handover(grants: &mut [ResidentIntake]) -> io::Result<()> {
    // The native index is ordered by signed ID. Sorting a compact projection
    // also checks non-adjacent grants without a pairwise historical scan.
    grants.sort_unstable();
    if grants.windows(2).any(|w| !w[0].precedes(w[1])) {
        return Err(invalid("resident Job intake overlaps or reverses a ROLE handover"));
    }
    grants.sort_unstable_by_key(|grant| grant.assignment);
    if grants.windows(2).any(|w| w[0].assignment == w[1].assignment && w[0].epoch != w[1].epoch) {
        return Err(invalid("resident ROLE assignment reused across epochs"));
    }
    Ok(())
}

impl PalwChainStateV2 {
    /// Called at the full-Params restore boundary, never while building each
    /// template. Inspect retained closed leases as well as the active index.
    /// A lease may straddle a cut, so each Job has its own admission point.
    pub fn check_cycle_intake_history(&self, params: &Params) -> io::Result<()> {
        let Some(route) = &self.kernel_route else { return Ok(()) };
        let tip = self.last_point().map(|p| p.daa_score);
        let mut residents = 0usize;
        for prefix in [LEASE, crate::palw_state_v2::fast_jobs::OFFER] {
            for ((table, key), _) in route.aux.range((TABLE, prefix.to_vec())..) {
                if *table != TABLE || !key.starts_with(prefix) {
                    break;
                }
                let id = Hash64::from_bytes(key[prefix.len()..].try_into().map_err(|_| invalid("invalid retained cycle key"))?);
                let (lease_id, job) = if prefix == LEASE {
                    (id, None)
                } else {
                    let row = self.fast_cycle_offer(id)?.ok_or_else(|| invalid("missing retained Job"))?;
                    (row.offer.lease, Some((row.accepted.daa_score, row.offer.version)))
                };
                let duty = self.fast_cycle_lease(lease_id)?.ok_or_else(|| invalid("missing retained lease"))?;
                let version = duty.lease.version;
                if tip.is_none_or(|daa| daa < duty.accepted_daa)
                    || !params.admits_new_cycle_version(version, duty.accepted_daa)
                    || params.palw_fast_final600_at(duty.accepted_daa) != Some(duty.profile)
                {
                    return Err(invalid("restored lease differs from its original network profile or intake fence"));
                }
                if job.is_none() && version == CycleLeaseV1::CERTIFIED_SUCCESSOR {
                    crate::palw_fast_final600::cycle::certified::check_retained(params, self, &duty)?;
                }
                if job.is_none() && CycleLeaseV1::resident_version(version) {
                    residents = residents.checked_add(1).ok_or_else(|| invalid("resident lease count overflow"))?;
                }
                if let Some((accepted, wire)) = job
                    && (accepted < duty.accepted_daa
                        || tip.is_none_or(|daa| daa < accepted)
                        || !params.admits_new_cycle_version(version, accepted)
                        || (duty.lease.independent() && wire != 2))
                {
                    return Err(invalid("restored Job violates its original lease version or intake fence"));
                }
            }
        }
        if residents > 1 {
            let mut grants = Scratch::new(residents)?;
            for ((table, key), raw) in route.aux.range((TABLE, LEASE.to_vec())..) {
                if *table != TABLE || !key.starts_with(LEASE) {
                    break;
                }
                // Already validated against key, contract and fence above.
                let row: FastCycleLeaseReceipt = borsh::from_slice(raw)?;
                if let Some(scope) = row.lease.resident_intake() {
                    grants.push(scope)?;
                }
            }
            check_handover(grants.as_mut_slice())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resident_intake_never_returns_to_an_earlier_term() {
        let (_, _, verified, _) = super::super::tests::fixture();
        let initial = CycleLeaseV1 { version: CycleLeaseV1::RESIDENT, ..*verified.lease() };
        let grant = |first, epoch, assignment| CycleLeaseV1 {
            first_sequence: first,
            end_sequence_exclusive: first + 1,
            role_epoch: epoch,
            role_assignment: assignment,
            ..initial
        };
        let other = Hash64::from_bytes([93; 64]);
        let adjacent = grant(3, 3, other);
        let gap = grant(6, 4, other);
        let same = grant(4, 2, initial.role_assignment);
        let scopes = |leases: &[CycleLeaseV1]| {
            let mut rows = leases.iter().map(|l| l.resident_intake().unwrap()).collect::<Vec<_>>();
            check_handover(&mut rows)
        };
        for valid in [adjacent, gap, same] {
            assert!(!initial.conflicts(&valid) && !valid.conflicts(&initial));
            scopes(&[valid, initial]).unwrap();
        }
        for invalid in [grant(1, 3, other), grant(2, 3, other), grant(3, 2, other), grant(3, 3, initial.role_assignment)] {
            assert!(initial.conflicts(&invalid) && invalid.conflicts(&initial));
            assert!(scopes(&[invalid, initial]).is_err());
        }
        assert!(scopes(&[same, initial, adjacent]).is_err());
        assert!(scopes(&[grant(5, 4, initial.role_assignment), initial, adjacent]).is_err());
        scopes(&[same, gap, initial]).unwrap();
        // V1 and V2 retain their original admission rules.
        for version in [1, CycleLeaseV1::INDEPENDENT] {
            assert!(!CycleLeaseV1 { version, ..initial }.conflicts(&CycleLeaseV1 { version, ..grant(1, 3, other) }));
        }
    }

    #[test]
    fn restore_checks_the_receipt_cut_and_preserves_older_liabilities() {
        for version in [1, CycleLeaseV1::RESIDENT] {
            let keys = std::array::from_fn(|i| [71 + i as u8; 2592]);
            let (_, state, id, _) = super::super::tests::lease_fixture(keys, version);
            let row = state.fast_cycle_lease(id).unwrap().unwrap();
            let mut params = crate::config::params::palw_t12_shipped_params();
            params.palw_fast_final600 = Some(row.profile);
            let cut = row.accepted_daa;
            for activation in [None, Some(cut + 1), Some(cut), Some(cut - 1)] {
                params.palw_resident_service_v3 = activation;
                let active = activation.is_some_and(|at| at <= cut);
                assert_eq!(state.check_cycle_intake_history(&params).is_ok(), active == (version == CycleLeaseV1::RESIDENT));
            }
            params.palw_resident_service_v3 = (version == CycleLeaseV1::RESIDENT).then_some(cut);
            params.palw_fast_final600 = None;
            assert!(state.check_cycle_intake_history(&params).is_err());
        }
    }
}
