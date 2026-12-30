//! The certificate permits V4 preparation. Only its subsequent selected
//! handover permits a fresh Job. Historical Jobs retain that exact handover.
use super::*;
use crate::{
    palw_fast_final600::{cycle::CycleLeaseV1, permit::owner_key_commitment},
    palw_state_v2::fast_cycle::FastCycleLeaseReceipt,
    palw_tb1::{
        rebootstrap::RecoveryPurpose,
        vss_public::successor_ready::{CommonVssEpoch, common_round_ref},
    },
};

fn matches_lease(
    lease: &CycleLeaseV1,
    assignment: Hash64,
    generation: u64,
    certificate: Option<Hash64>,
    keys: &[[u8; 2592]; 4],
) -> bool {
    lease.role_assignment == assignment
        && lease.role_epoch == generation
        && certificate == Some(lease.source_anchor)
        && keys.iter().zip(&lease.operational_keys).all(|(key, expected)| owner_key_commitment(key) == *expected)
}

// Blue strictly advances with each selected child. A source at the same
// Blue score must be the handover itself, including its DAA score.
fn activated_at_source(block: Hash64, blue: u64, daa: u64, source: &PalwBlockContextV2) -> bool {
    if block == source.block {
        (blue, daa) == (source.blue_score, source.daa_score)
    } else {
        blue < source.blue_score && daa <= source.daa_score
    }
}

impl PalwChainStateV2 {
    /// Fresh intake only. Older lease versions retain their original checks.
    pub fn fast_job_authority_active(&self, lease: &CycleLeaseV1) -> io::Result<bool> {
        if lease.initial_resident() {
            let Some(point) = self.last_point() else { return Ok(false) };
            return crate::palw_tb1::publication::initial::accepts_job(self, lease, point.daa_score);
        }
        if lease.version != CycleLeaseV1::CERTIFIED_SUCCESSOR {
            return Ok(true);
        }
        let round = common_round_ref(lease.role_assignment, RecoveryPurpose::Role);
        if self.tb1_current_common_handover()? != Some(round) {
            return Ok(false);
        }
        self.job_authority_at_source(lease, self.last_point().ok_or(io::ErrorKind::WouldBlock)?)
    }

    fn job_authority_at_source(&self, lease: &CycleLeaseV1, source: &PalwBlockContextV2) -> io::Result<bool> {
        let round = common_round_ref(lease.role_assignment, RecoveryPurpose::Role);
        let Some(handover) = self.tb1_common_handover(round)? else { return Ok(false) };
        // Reconstruct just this edge. This also rechecks the predecessor
        // statement, selected certificate slot and key commitments.
        let epoch = CommonVssEpoch::for_role_round(self, round)?.ok_or_else(|| invalid("Job handover lost its duty or keys"))?;
        let reservation =
            self.tb1_stage_reservation(lease.role_assignment)?.ok_or_else(|| invalid("Job handover lost its reservation"))?;
        Ok(epoch.authority_id.is_some_and(|id| id != Hash64::default())
            && matches_lease(lease, epoch.assignment, epoch.epoch_number, epoch.authority_block(), &epoch.keys)
            && reservation.assignment == lease.role_assignment
            && Some(reservation.policy) == epoch.capacity_policy
            && handover.block != Hash64::default()
            && handover.block != lease.source_anchor
            && activated_at_source(handover.block, reservation.accepted_blue, reservation.accepted_daa, source)
            && source.daa_score < lease.original_service_until_exclusive_daa)
    }

    // Reopen the original direct start or legacy recovery even after
    // CURRENT advances. The Job snapshot, not today's tip, dates the seats.
    pub(in crate::palw_state_v2) fn retained_initial_job_source(
        &self,
        duty: &FastCycleLeaseReceipt,
        source: &PalwBlockContextV2,
    ) -> io::Result<bool> {
        let lease = &duty.lease;
        if let Some(start) = self.tb1_common_direct_start()? {
            if !activated_at_source(start.block, start.blue, start.daa, source)
                || start.seats.iter().zip(&duty.seats).any(|(s, pair)| (s.operator, s.bond) != *pair)
            {
                return Ok(false);
            }
            return crate::palw_tb1::publication::initial::direct_job(self, &start, lease, source.daa_score);
        }
        let recovery = self.tb1_common_initial_recovery()?.ok_or(io::ErrorKind::WouldBlock)?;
        let terms = &recovery.terms;
        let service = &terms.terms;
        if !lease.initial_resident()
            || terms.generation != lease.role_epoch
            || terms.assignment() != lease.role_assignment
            || recovery.block == Hash64::default()
            || !(service.service_from_daa..service.service_until_exclusive).contains(&source.daa_score)
            || service.service_until_exclusive != lease.original_service_until_exclusive_daa
            || service.evidence_until_exclusive != lease.original_evidence_until_exclusive_daa
            || terms.seats.iter().zip(duty.seats.iter()).any(|(s, pair)| (s.operator, s.bond) != *pair)
        {
            return Ok(false);
        }
        let round = common_round_ref(lease.role_assignment, RecoveryPurpose::Role);
        let epoch = CommonVssEpoch::for_role_round(self, round)?.ok_or(io::ErrorKind::WouldBlock)?;
        let reservation = self.tb1_stage_reservation(lease.role_assignment)?.ok_or(io::ErrorKind::WouldBlock)?;
        if epoch.assignment != lease.role_assignment
            || epoch.epoch_number != lease.role_epoch
            || epoch.authority_block() != Some(recovery.block)
            || epoch.authority_id.is_none_or(|id| id == Hash64::default())
            || reservation.assignment != lease.role_assignment
            || Some(reservation.policy) != epoch.capacity_policy
            || !(terms.valid_from_daa..terms.deadline_exclusive_daa).contains(&reservation.accepted_daa)
            || reservation.accepted_blue >= source.blue_score
            || reservation.accepted_daa > source.daa_score
        {
            return Ok(false);
        }
        reservation.check_plan_intervals(&terms.plan, service.evidence_until_exclusive)?;
        // The selected tip can contain a later key opening than the
        // signed Job snapshot. A matching commitment alone cannot date it.
        for (seat, key) in epoch.keys.iter().enumerate() {
            let (block, blue) = self.tb1_common_key_point(epoch.assignment, seat as u8)?.ok_or(io::ErrorKind::WouldBlock)?;
            if owner_key_commitment(key) != lease.operational_keys[seat]
                || block == Hash64::default()
                || block == recovery.block
                || blue > source.blue_score
                || (blue == source.blue_score) != (block == source.block)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Observe an already accepted Job, including after a later handover.
    /// Caller-supplied data cannot substitute for a selected receipt.
    pub fn fast_job_window_at_acceptance(&self, duty: &FastCycleLeaseReceipt, row: &AcceptedJobOfferV1) -> io::Result<bool> {
        if self.fast_cycle_offer(row.id())?.as_ref() != Some(row) || self.fast_cycle_lease(row.offer.lease)?.as_ref() != Some(duty) {
            return Ok(false);
        }
        self.retained_job_window(duty, row)
    }

    pub(super) fn retained_job_window(&self, duty: &FastCycleLeaseReceipt, row: &AcceptedJobOfferV1) -> io::Result<bool> {
        let lease = &duty.lease;
        if lease.initial_resident() || lease.version == CycleLeaseV1::CERTIFIED_SUCCESSOR {
            let terms = row.offer.review.as_ref().ok_or_else(|| invalid("resident Job lost review terms"))?;
            let snapshot = self
                .minimal_review_candidate_snapshot(terms.candidate_snapshot)?
                .ok_or_else(|| invalid("resident Job lost intake source"))?;
            if snapshot.parent.block != row.offer.source_anchor
                || snapshot.parent.block != terms.snapshot_parent
                || snapshot.lease != duty.id()
                || snapshot.parent.blue_score >= row.accepted.blue_score
                || snapshot.parent.daa_score > row.accepted.daa_score
            {
                return Ok(false);
            }
            let authorized = if lease.initial_resident() {
                self.retained_initial_job_source(duty, &snapshot.parent)?
            } else {
                self.job_authority_at_source(lease, &snapshot.parent)?
            };
            if !authorized {
                return Ok(false);
            }
        }
        self.fast_job_window_terms(
            duty,
            row.offer.cycle_sequence,
            ConsensusTimeMs(row.accepted_clock_ms),
            row.accepted.blue_score,
            row.accepted.daa_score,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handover_is_required_even_when_all_preparation_conditions_are_available() {
        let mut lease = crate::palw_state_v2::fast_cycle::tests::fixture().2.receipt().lease;
        let state = PalwChainStateV2::genesis();
        for version in [1, CycleLeaseV1::INDEPENDENT, CycleLeaseV1::RESIDENT] {
            lease.version = version;
            assert!(state.fast_job_authority_active(&lease).unwrap());
        }
        lease.role_epoch = 1;
        assert!(!state.fast_job_authority_active(&lease).unwrap());
        lease.role_epoch = 2;
        lease.version = CycleLeaseV1::CERTIFIED_SUCCESSOR;
        assert!(!state.fast_job_authority_active(&lease).unwrap());
    }

    #[test]
    fn retained_initial_job_keeps_its_recovery_keys_and_service_window_after_handover() {
        use crate::palw_state_v2::{
            fast_cycle::tests::{fixture, independent_admission::initial_source},
            qf1_terminal_court::common_key_point_row,
        };
        use crate::palw_tb1::{common_role::handover, stage_capacity::RECORD};
        let h = Hash64::from_u64_word;
        let src = initial_source(std::array::from_fn(|i| [i as u8 + 11; 2592]), std::array::from_fn(|i| [i as u8 + 21; 2592]));
        let mut state = src.selected;
        let mut duty = fixture().2.receipt().clone();
        duty.lease = src.lease;
        let id = duty.lease.role_assignment;
        duty.seats = state.tb1_common_service_duty(id).unwrap().unwrap().seats;
        let at = |blue, daa| PalwBlockContextV2 { block: h(blue), blue_score: blue, daa_score: daa, subsidy: 0 };
        assert!(state.fast_job_authority_active(&duty.lease).unwrap());
        // This pointer only closes fresh intake. It cannot authorize a
        // successor or substitute for G1's own retained receipt.
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, handover::CURRENT.to_vec()), borsh::to_vec(&h(501)).unwrap());
        assert!(!state.fast_job_authority_active(&duty.lease).unwrap());
        let check = |s: &PalwChainStateV2, source| s.retained_initial_job_source(&duty, &source);
        assert!(check(&state, at(120, 120)).unwrap());
        assert!(check(&state, at(163, 163)).unwrap());
        assert!(!check(&state, at(118, 118)).unwrap());
        assert!(!check(&state, at(120, 114)).unwrap());
        assert!(!check(&state, at(200, 200)).unwrap());
        let mut changed = duty.clone();
        changed.lease.operational_keys.swap(1, 3);
        assert!(!state.retained_initial_job_source(&changed, &at(120, 120)).unwrap());
        let mut changed = duty.clone();
        changed.seats.swap(0, 2);
        assert!(!state.retained_initial_job_source(&changed, &at(120, 120)).unwrap());
        let mut changed = state.clone();
        changed
            .kernel_route
            .as_mut()
            .unwrap()
            .aux
            .insert((TABLE, common_key_point_row(id, 3)), borsh::to_vec(&(h(500), 120u64)).unwrap());
        assert!(!check(&changed, at(120, 120)).unwrap());
        let key = (TABLE, [RECORD, id.as_byte_slice()].concat());
        let saved = state.kernel_route.as_mut().unwrap().aux.remove(&key).unwrap();
        assert!(check(&state, at(120, 120)).is_err());
        state.kernel_route.as_mut().unwrap().aux.insert(key, saved);
        assert!(check(&state, at(120, 120)).unwrap());
    }

    #[test]
    fn certificate_replacement_generation_or_changed_key_rejects_the_old_offer() {
        let h = Hash64::from_u64_word;
        let mut lease = crate::palw_state_v2::fast_cycle::tests::fixture().2.receipt().lease;
        lease.version = CycleLeaseV1::CERTIFIED_SUCCESSOR;
        lease.role_assignment = h(1);
        lease.role_epoch = 7;
        lease.source_anchor = h(2);
        let mut keys = std::array::from_fn(|seat| [seat as u8 + 1; 2592]);
        lease.operational_keys = keys.map(|key| owner_key_commitment(&key));
        assert!(matches_lease(&lease, h(1), 7, Some(h(2)), &keys));
        assert!(!matches_lease(&lease, h(3), 7, Some(h(2)), &keys));
        assert!(!matches_lease(&lease, h(1), 8, Some(h(2)), &keys));
        assert!(!matches_lease(&lease, h(1), 7, None, &keys));
        assert!(!matches_lease(&lease, h(1), 7, Some(h(3)), &keys));
        keys.swap(0, 3);
        assert!(!matches_lease(&lease, h(1), 7, Some(h(2)), &keys));
    }

    #[test]
    fn retained_source_accepts_equal_daa_but_rejects_a_sibling_or_pre_handover_point() {
        let h = Hash64::from_u64_word;
        let at = |id, blue, daa| PalwBlockContextV2 { block: h(id), blue_score: blue, daa_score: daa, subsidy: 0 };
        assert!(activated_at_source(h(1), 30, 9, &at(1, 30, 9)));
        assert!(activated_at_source(h(1), 30, 9, &at(2, 34, 9)));
        assert!(!activated_at_source(h(1), 30, 9, &at(2, 30, 9)));
        assert!(!activated_at_source(h(1), 30, 9, &at(1, 30, 10)));
        assert!(!activated_at_source(h(1), 30, 9, &at(2, 29, 9)));
        assert!(!activated_at_source(h(1), 30, 9, &at(2, 31, 8)));
    }
}
