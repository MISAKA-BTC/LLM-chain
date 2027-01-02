//! Binds the complete adopted carrier policy to a signed fast contract.
//! The 32-byte carrier domain and 64-byte PALW network identity are distinct.
use super::Params;
use crate::{
    Hash64,
    palw_unified_carrier_and_eligibility_v1::{
        UAI1_CARRIER_SLOT_MS_V1,
        schedule::{NativeRateClockPolicy, SchedulePolicy},
    },
};
use sha3::{Digest, Sha3_512};

impl Params {
    pub fn resident_service_v3_active_at(&self, daa: u64) -> bool {
        self.palw_resident_service_v3.is_some_and(|at| {
            at != u64::MAX && daa >= at && self.palw_fast_final600_at(at).is_some_and(|p| p.review.is_some())
        })
    }

    /// Shared by native admission and the worker. Never use this for releases,
    /// settlement or recovery of an already accepted duty.
    pub fn admits_new_cycle_version(&self, version: u16, daa: u64) -> bool {
        use crate::palw_fast_final600::cycle::CycleLeaseV1;
        if version == CycleLeaseV1::CERTIFIED_SUCCESSOR {
            return self.certified_successor_v4_active_at(daa);
        }
        if self.palw_resident_service_v3.is_some_and(|at| daa >= at) {
            return version == CycleLeaseV1::RESIDENT && self.resident_service_v3_active_at(daa);
        }
        version == 1 || (version == CycleLeaseV1::INDEPENDENT && self.is_paid_devnet())
    }

    pub fn fast_final600_schedule_id(policy: &SchedulePolicy) -> Hash64 {
        let mut hash = Sha3_512::new()
            .chain_update(b"MISAKA/PALW/FastFinal600/carrier-policy/v1")
            .chain_update(UAI1_CARRIER_SLOT_MS_V1.to_le_bytes());
        match policy.rate_clock {
            NativeRateClockPolicy::SelectedParentTimestampV1 { origin_ms } => {
                hash.update([1]);
                hash.update(origin_ms.to_le_bytes());
            }
            NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms } => {
                hash.update([2]);
                hash.update(origin_ms.to_le_bytes());
            }
        }
        hash.update(policy.history_blocks.to_le_bytes());
        hash.update(policy.history_bytes_per_block.to_le_bytes());
        hash.update(policy.activation_daa.to_le_bytes());
        hash.update(policy.generation.to_le_bytes());
        hash.update(policy.purpose_domain.as_byte_slice());
        hash.update(policy.allocation_policy.as_byte_slice());
        hash.update(policy.plan_anchor.as_byte_slice());
        hash.update(policy.max_plan_entries.to_le_bytes());
        for value in policy.schedule_partition.0 {
            hash.update(value.to_le_bytes());
        }
        hash.update(policy.credit_lifetime_daa.to_le_bytes());
        hash.update(policy.permit_lifetime_slots.to_le_bytes());
        hash.update(policy.publication_lead_slots.to_le_bytes());
        hash.update(policy.exec_slot_mask.to_le_bytes());
        hash.update(policy.max_schedule_slots.to_le_bytes());
        hash.update(policy.max_reservation_changes.to_le_bytes());
        hash.update(policy.carrier_network);
        for row in policy.carrier_meter.rows() {
            for dimension in row.as_array() {
                hash.update(dimension.to_le_bytes());
            }
        }
        for dimension in policy.flow_cap.as_array() {
            hash.update(dimension.to_le_bytes());
        }
        Hash64::from_bytes(hash.finalize().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_fast_final600::FastFinalProfileV1;

    #[test]
    fn resident_fence_only_switches_new_intake_on_the_selected_branch() {
        use crate::palw_fast_final600::cycle::CycleLeaseV1;
        let mut params = crate::config::params::palw_t12_shipped_params();
        let v3 = CycleLeaseV1::RESIDENT;
        assert_eq!(params.palw_resident_service_v3, None);
        assert!(!params.admits_new_cycle_version(v3, 101));
        params.palw_resident_service_v3 = Some(100);
        assert!(!params.admits_new_cycle_version(v3, 100));
        params.palw_resident_service_v3 = None;
        let profile = crate::palw_fast_final600::test_native_profile();
        assert!(profile.active_at(100));
        params.palw_fast_final600 = Some(profile);
        let previous = params.clone();
        params.palw_resident_service_v3 = Some(100);
        assert_eq!(params.consensus_identity_id(), previous.consensus_identity_id());
        assert_ne!(params.consensus_schedule_id(), previous.consensus_schedule_id());
        assert_ne!(params.consensus_params_id(), previous.consensus_params_id());
        assert_eq!(params.consensus_params_id_at_role_cut(99), previous.consensus_params_id_at_role_cut(99));
        assert!(params.palw_fences_v1().iter().any(|(name, at)|
            *name == "palw_resident_service_v3" && at.is_some_and(|cut| cut.daa_score() == 100)));
        for daa in [99, 100, 101, 99] {
            assert_eq!(params.admits_new_cycle_version(1, daa), daa < 100);
            assert!(!params.admits_new_cycle_version(CycleLeaseV1::INDEPENDENT, daa));
            assert_eq!(params.admits_new_cycle_version(v3, daa), daa >= 100);
            assert!(!params.admits_new_cycle_version(4, daa));
        }
        for at in [profile.activation_daa - 1, u64::MAX] {
            params.palw_resident_service_v3 = Some(at);
            assert!(!params.admits_new_cycle_version(v3, u64::MAX));
        }
    }

    #[test]
    fn optional_fast_profile_changes_identity_without_opening_old_contracts() {
        let mut params = crate::config::params::palw_t12_shipped_params();
        let original_identity = params.consensus_identity_id();
        let original_schedule = params.consensus_schedule_id();
        let original_target = params.palw_winner_difficulty;
        assert!(params.palw_fast_final600.is_none());
        let id = Hash64::from_u64_word;
        let profile = FastFinalProfileV1 {
            network: crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash)),
            activation_daa: 900_001,
            origin_ms: 1_700_000_000_000,
            capacity_commitment: id(2),
            carrier_policy: id(3),
            job_class: id(4),
            court: crate::palw_tb1::winner_capacity::fast_court::test_policy(),
            economics: None,
            meter: None,
            retarget: None,
            max_jobs_per_cycle: 1,
            review: None,
            max_payload_bytes: 1_024,
        };
        params.palw_fast_final600 = Some(profile);
        assert_ne!(params.consensus_identity_id(), original_identity);
        assert_ne!(params.consensus_schedule_id(), original_schedule);
        assert_eq!(params.palw_fast_final600_at(profile.activation_daa - 1), None);
        assert_eq!(params.palw_fast_final600_at(profile.activation_daa), None);
        assert!(profile.validate_native_activation().is_err());
        assert_eq!(params.palw_winner_difficulty, original_target);
        let first_id = params.consensus_identity_id();
        params.palw_fast_final600 = Some(FastFinalProfileV1 { max_payload_bytes: 2_048, ..profile });
        assert_ne!(params.consensus_identity_id(), first_id);
        params.palw_fast_final600 = None;
        assert_eq!(params.consensus_identity_id(), original_identity);
        assert_eq!(params.consensus_schedule_id(), original_schedule);
    }
}
