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
