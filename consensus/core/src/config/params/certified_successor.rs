//! RFC-0006 candidate. Only an explicitly reviewed, subsequent activation
//! permits a certified successor to prepare leases before handover.
//! The certificate and the duty still have to be checked on the selected state.
use super::{Hash, Params};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CertifiedSuccessorFenceV4 {
    pub activation_daa: u64,
    pub prior_params_id: Hash,
    pub prior_schedule_id: Hash,
    pub prior_identity_id: Hash,
    pub params_id: Hash,
    pub schedule_id: Hash,
    pub identity_id: Hash,
}

impl CertifiedSuccessorFenceV4 {
    pub(super) fn installed(current: &Params) -> Option<Self> {
        let activation_daa = current.palw_certified_successor_v4?;
        let mut prior = current.clone();
        prior.palw_certified_successor_v4 = None;
        Some(Self {
            activation_daa,
            prior_params_id: prior.consensus_params_id(),
            prior_schedule_id: prior.consensus_schedule_id(),
            prior_identity_id: prior.consensus_identity_id(),
            params_id: current.consensus_params_id(),
            schedule_id: current.consensus_schedule_id(),
            identity_id: current.consensus_identity_id(),
        })
    }

    /// Produce a reviewable descriptor. No activation on the supplied network.
    pub fn candidate(prior: &Params, activation_daa: u64) -> Result<Self, String> {
        if prior.palw_certified_successor_v4.is_some() {
            return Err("certified successor V4 already installed".into());
        }
        prior.validate_palw_v2().map_err(|e| e.to_string())?;
        let mut current = prior.clone();
        current.palw_certified_successor_v4 = Some(activation_daa);
        current.validate_palw_v2().map_err(|e| e.to_string())?;
        let value = Self::installed(&current).ok_or("missing certified successor V4 activation")?;
        // A future rule must be advertised without changing peer identity
        // before the fence. Both exact fingerprints must report the change.
        if value.params_id == value.prior_params_id
            || value.schedule_id == value.prior_schedule_id
            || value.identity_id != value.prior_identity_id
        {
            return Err("certified successor V4 changed the wrong consensus fingerprints".into());
        }
        Ok(value)
    }
}

fn after_predecessors(at: u64, daa: u64, resident: Option<u64>, generation: u64, minimal: u64) -> bool {
    at != u64::MAX && daa >= at && resident.is_some_and(|v3| v3 < at) && generation < at && minimal < at
}

impl Params {
    /// Only new admissions use this gate. The older lease's own terms govern
    /// replay, release and settlement across either direction of a reorg.
    pub fn certified_successor_v4_active_at(&self, daa: u64) -> bool {
        let Some(at) = self.palw_certified_successor_v4 else { return false };
        let Some(rules) = self.palw_tb1_generation else { return false };
        if daa < at
            || at == u64::MAX
            || rules.genesis != self.genesis.hash
            || !self.resident_service_v3_active_at(at)
            || !self.palw_tb1_common_roles_active_at(at)
            || !self.palw_common_recovery_active_at(at)
            || !self.palw_common_admission_active_at(at)
            || !self.palw_tb1_stage_capacity_policy().is_some_and(|p| p.authenticated_handover && p.short_freeze)
        {
            return false;
        }
        let Some(profile) = self.isolated_gc2_profile_at(at) else { return false };
        let minimal = if self.is_paid_devnet() && self.palw_public_gc2.is_none() {
            profile.minimal_activation()
        } else if self.uses_genesis_contract() && self.mainnet_tb1_generation_profile_at(at).is_some() {
            profile.public_minimal_activation().filter(|m| m.is_mainnet()).map(|m| m.common)
        } else {
            None
        };
        minimal.is_some_and(|m| {
            after_predecessors(at, daa, self.palw_resident_service_v3, rules.activation_daa, m.activation_daa)
                && m.genesis == self.genesis.hash
                && self.palw_fast_final600 == Some(m.profile)
                && self.palw_exec_schedule == Some(m.schedule)
        })
    }

    /// Load only the exact reviewed transition. A failed check leaves the
    /// caller's prior configuration untouched, including on repeated installs.
    pub fn install_certified_successor_v4(&mut self, fence: CertifiedSuccessorFenceV4) -> Result<(), String> {
        let mut prior = self.clone();
        if prior.palw_certified_successor_v4.take().is_some_and(|at| at != fence.activation_daa) {
            return Err("cannot replace the certified successor V4 cut".into());
        }
        if CertifiedSuccessorFenceV4::candidate(&prior, fence.activation_daa)? != fence {
            return Err("certified successor V4 descriptor differs from the reviewed parameter transition".into());
        }
        self.palw_certified_successor_v4 = Some(fence.activation_daa);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::params::{OverrideParams, palw_t12_shipped_params},
        palw_fast_final600::cycle::CycleLeaseV1,
    };

    #[test]
    fn certified_cut_requires_an_earlier_resident_generation_and_minimal() {
        for daa in [99, 100, 101, 99] {
            assert_eq!(after_predecessors(100, daa, Some(90), 80, 95), daa >= 100);
        }
        for cut in [100, 101, u64::MAX] {
            assert!(!after_predecessors(100, 101, Some(cut), 80, 95));
            assert!(!after_predecessors(100, 101, Some(90), cut, 95));
            assert!(!after_predecessors(100, 101, Some(90), 80, cut));
        }
        assert!(!after_predecessors(100, 101, None, 80, 95));
        assert!(!after_predecessors(u64::MAX, u64::MAX, Some(90), 80, 95));
    }

    #[test]
    fn certified_fence_is_explicit_and_old_receipts_keep_their_prior_identity() {
        let base = palw_t12_shipped_params();
        let old_json = serde_json::to_value(OverrideParams::from(base.clone())).unwrap();
        assert!(old_json.get("palw_certified_successor_v4").is_none());
        assert!(serde_json::from_value::<OverrideParams>(old_json).unwrap().palw_certified_successor_v4.is_none());
        assert!(!base.admits_new_cycle_version(CycleLeaseV1::CERTIFIED_SUCCESSOR, 100));
        let mut current = base.clone();
        current.palw_certified_successor_v4 = Some(100);
        assert_eq!(current.consensus_identity_id(), base.consensus_identity_id());
        assert_ne!(current.consensus_params_id(), base.consensus_params_id());
        assert_ne!(current.consensus_schedule_id(), base.consensus_schedule_id());
        assert_eq!(current.consensus_params_id_at_role_cut(99), base.consensus_params_id_at_role_cut(99));
        assert!(
            current
                .palw_fences_v1()
                .iter()
                .any(|(name, cut)| *name == "palw_certified_successor_v4" && cut.is_some_and(|c| c.daa_score() == 100))
        );
        let fresh = (1u64..).find(|at| !base.fence_schedule_v1().contains(at)).unwrap();
        let mut changed = base.clone();
        changed.palw_certified_successor_v4 = Some(fresh);
        let fired = |p: &Params, at| crate::fork_id_v1::fork_id_v1(p, at).fired;
        assert_eq!(fired(&changed, fresh - 1), fired(&base, fresh - 1));
        assert_ne!(fired(&changed, fresh), fired(&base, fresh));
        let exported = serde_json::to_value(OverrideParams::from(current.clone())).unwrap();
        let fence = CertifiedSuccessorFenceV4::installed(&current).unwrap();
        assert_eq!(fence.prior_params_id, base.consensus_params_id());
        assert_eq!(fence.prior_schedule_id, base.consensus_schedule_id());
        assert_eq!(fence.prior_identity_id, base.consensus_identity_id());
        assert_eq!(fence.identity_id, fence.prior_identity_id);
        assert!(serde_json::from_value::<CertifiedSuccessorFenceV4>(serde_json::json!(100)).is_err());
        let mut malformed = serde_json::to_value(fence).unwrap();
        malformed.as_object_mut().unwrap().remove("prior_identity_id");
        assert!(serde_json::from_value::<CertifiedSuccessorFenceV4>(malformed).is_err());
        assert_eq!(serde_json::from_value::<OverrideParams>(exported).unwrap().palw_certified_successor_v4, Some(fence));
        current.palw_certified_successor_v4 = Some(101);
        assert_ne!(current.consensus_params_id(), fence.params_id);
        assert_ne!(current.consensus_schedule_id(), fence.schedule_id);
        assert!(!current.admits_new_cycle_version(CycleLeaseV1::CERTIFIED_SUCCESSOR, 101));
        let mut original = base.clone();
        assert!(original.install_certified_successor_v4(fence).is_err());
        assert_eq!(original.consensus_params_id(), base.consensus_params_id());
    }

    #[test]
    fn new_cut_alone_cannot_upgrade_an_unrelated_network_or_replace_v3() {
        let mut params = palw_t12_shipped_params();
        params.palw_fast_final600 = Some(crate::palw_fast_final600::test_native_profile());
        params.palw_resident_service_v3 = Some(100);
        for activation in [None, Some(99), Some(100), Some(101), Some(u64::MAX)] {
            params.palw_certified_successor_v4 = activation;
            assert!(params.admits_new_cycle_version(CycleLeaseV1::RESIDENT, 101));
            assert!(!params.admits_new_cycle_version(CycleLeaseV1::CERTIFIED_SUCCESSOR, 101));
        }
    }
}
