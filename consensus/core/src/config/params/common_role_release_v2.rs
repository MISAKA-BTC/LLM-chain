//! A separately adopted ROLE release boundary. No preset selects a DAA.
//! The predecessor is authenticated in full before adding this one fence.
use super::{CommonDutySettings, ConsensusParamsId, Hash, Params};
use crate::{Hash64, palw_mode_v2::PalwModeV2Error};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommonRoleReleaseV2 {
    pub genesis: Hash64,
    pub prior_params_id: Hash,
    pub prior_schedule_id: Hash,
    pub activation_daa: u64,
}

impl CommonRoleReleaseV2 {
    pub(super) fn write_fingerprint(&self, h: &mut ConsensusParamsId) {
        h.write(b"MISAKA/TB1/common-role-release/v2");
        h.write(self.genesis.as_byte_slice());
        h.write(self.prior_params_id.as_bytes());
        h.write(self.prior_schedule_id.as_bytes());
        h.write(self.activation_daa.to_le_bytes());
        h.write(crate::palw_tb1::stage_capacity::COMMON_ROLE_RELEASE_V2_BYTES.to_le_bytes());
    }

    pub(crate) fn validate_predecessor(&self, prior: &Params) -> Result<(), PalwModeV2Error> {
        use PalwModeV2Error::Invalid;
        if prior.palw_common_role_release_v2.is_some()
            || prior.public_gc2_predecessor().is_some_and(|p| p.palw_common_role_release_v2.is_some())
            || !(prior.is_palw_testnet12_genesis() || prior.is_paid_devnet())
            || prior.genesis.hash != self.genesis
            || prior.consensus_params_id() != self.prior_params_id
            || prior.consensus_schedule_id() != self.prior_schedule_id
        {
            return Err(Invalid("ROLE release v2 requires the exact common-duty network and predecessor"));
        }
        let at = self.activation_daa;
        // The peer gate hashes a deduplicated list of heights. Sharing a height
        // would make a peer lacking this rule advertise the same fired fork id.
        if at == 0
            || at == u64::MAX
            || prior.fence_schedule_v1().contains(&at)
            || prior.palw_tb1_common_roles_cut().is_none_or(|cut| at <= cut)
            || prior.palw_common_recovery_cut().is_none_or(|cut| at <= cut)
            || prior.palw_current_protocol_cut().is_none_or(|cut| at <= cut)
            || prior.isolated_gc2_profile().is_some_and(|p| at <= p.manifest().activation_daa)
            || (prior.palw_public_court.is_some()
                && prior
                    .palw_public_gc2
                    .and_then(|p| p.public_minimal_activation())
                    .is_none_or(|minimal| at <= minimal.activation_daa))
            || !prior.palw_common_admission_active_at(at)
            || prior.palw_bmr1_policy.is_none_or(|policy| at <= policy.from_daa)
            || prior.palw_tb1_recovery_signing_profile().is_none()
            || CommonDutySettings::from_params(prior).is_none()
        {
            return Err(Invalid("ROLE release v2 needs a distinct finite fence after funded common duties"));
        }
        if !prior
            .palw_tb1_stage_capacity_policy()
            .is_some_and(|p| p.reserves_common_role_release_v2(4, prior.isolated_gc2_profile().is_some()))
        {
            return Err(Invalid("common ROLE evidence stock cannot retain the v2 release index"));
        }
        Ok(())
    }
}

impl Params {
    /// Load an operator-pinned successor after assembling the complete isolated predecessor.
    #[cfg(feature = "private-integration-config")]
    pub fn install_isolated_role_release_v2_file(&mut self, path: &std::path::Path, pin: &str) -> Result<(), String> {
        if !self.is_paid_devnet() {
            return Err("isolated ROLE release input requires a paid devnet".into());
        }
        let bytes = crate::config::gc2_input::read_pinned_bytes(path, pin, 4096)?;
        let descriptor = serde_json::from_slice(&bytes).map_err(|e| format!("invalid ROLE release v2 descriptor: {e}"))?;
        self.install_common_role_release_v2(descriptor)
    }

    /// Apply only the descriptor provided by the adopted profile. An installed
    /// boundary cannot be edited, removed by an overlay, or inferred from v1.
    pub fn install_common_role_release_v2(&mut self, value: CommonRoleReleaseV2) -> Result<(), String> {
        if self.palw_common_role_release_v2.is_some_and(|old| old != value) {
            return Err("an installed common ROLE release contract cannot be replaced".into());
        }
        let mut next = self.clone();
        next.palw_common_role_release_v2 = Some(value);
        next.validate_palw_v2().map_err(|error| error.to_string())?;
        *self = next;
        Ok(())
    }

    /// Called only with validated chain parameters. No host clock, selected
    /// tip or service deadline is an input to the version of a new assignment.
    pub fn palw_common_role_release_v2_cut(&self) -> Option<u64> {
        let release = self.palw_common_role_release_v2?;
        let at = release.activation_daa;
        (self.genesis.hash == release.genesis
            && (self.is_palw_testnet12_genesis() || self.is_paid_devnet())
            && at != u64::MAX
            && self.palw_tb1_common_roles_cut().is_some_and(|cut| cut < at))
        .then_some(at)
    }

    pub fn palw_common_role_release_v2_active_at(&self, acceptance_daa: u64) -> bool {
        self.palw_common_role_release_v2_cut().is_some_and(|at| at <= acceptance_daa)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::params::{OverrideParams, current_protocol_config_tests::funded_court_fixture, palw_t12_shipped_params},
        fork_id_v1::{evaluate_fork_id_v1, fork_id_gate_fences_v1, fork_id_v1},
    };

    fn fixture() -> (Params, CommonRoleReleaseV2) {
        let shipped = palw_t12_shipped_params();
        let full = shipped.palw_full_protocol_v1_fence().unwrap().daa_score();
        let common = full + 10_000;
        let mut duty = funded_court_fixture(common);
        duty.model_governance = Some(crate::palw_tb1::mad2_profile::test_profile(common, full));
        let mut overrides = OverrideParams::from(shipped.clone());
        overrides.palw_common_duty = Some(duty);
        let prior = shipped.override_params(overrides).unwrap();
        prior.validate_palw_v2().unwrap();
        let activation_daa = (common + 1..).find(|n| !prior.fence_schedule_v1().contains(n)).unwrap();
        let release = CommonRoleReleaseV2 {
            genesis: prior.genesis.hash,
            prior_params_id: prior.consensus_params_id(),
            prior_schedule_id: prior.consensus_schedule_id(),
            activation_daa,
        };
        (prior, release)
    }

    #[test]
    fn explicit_role_release_changes_only_the_adopted_schedule_and_fork() {
        let (prior, release) = fixture();
        let at = release.activation_daa;
        let before = OverrideParams::from(prior.clone());
        assert!(!serde_json::to_string(&before).unwrap().contains("common_role_release_v2"));
        assert!(!prior.palw_common_role_release_v2_active_at(u64::MAX));
        let mut candidate = prior.clone();
        candidate.install_common_role_release_v2(release).unwrap();
        assert_eq!(candidate.consensus_identity_id(), prior.consensus_identity_id());
        assert_ne!(candidate.consensus_params_id(), prior.consensus_params_id());
        assert_ne!(candidate.consensus_schedule_id(), prior.consensus_schedule_id());
        assert!(!candidate.palw_common_role_release_v2_active_at(at - 1));
        assert!(candidate.palw_common_role_release_v2_active_at(at));
        assert!(candidate.palw_common_role_release_v2_active_at(at + 1));
        assert!(fork_id_gate_fences_v1(&candidate).contains(&at));
        let stale = fork_id_v1(&prior, at - 1);
        let fresh = fork_id_v1(&candidate, at - 1);
        assert_eq!(fresh.next, at);
        assert_eq!(fresh.fired, stale.fired);
        assert_ne!(fork_id_v1(&candidate, at).fired, fork_id_v1(&prior, at).fired);
        assert!(!evaluate_fork_id_v1(&candidate, at - 1, &stale.fired.as_bytes(), stale.next).refuses());
        assert!(evaluate_fork_id_v1(&candidate, at, &stale.fired.as_bytes(), stale.next).refuses());
        assert!(!evaluate_fork_id_v1(&candidate, at, &fresh.fired.as_bytes(), fresh.next).refuses());
        let json = serde_json::to_vec(&OverrideParams::from(candidate.clone())).unwrap();
        let loaded = palw_t12_shipped_params().override_params(serde_json::from_slice(&json).unwrap()).unwrap();
        assert_eq!(loaded.consensus_params_id(), candidate.consensus_params_id());
        assert_eq!(loaded.consensus_schedule_id(), candidate.consensus_schedule_id());
        assert_eq!(loaded.palw_common_role_release_v2_cut(), Some(at));
        let kept = candidate.clone().override_params(before).unwrap();
        assert_eq!(kept.consensus_params_id(), candidate.consensus_params_id());
    }

    #[test]
    fn missing_wrong_or_replaced_release_pins_are_not_accepted() {
        let (mut prior, release) = fixture();
        let common = prior.palw_tb1_common_roles_cut().unwrap();
        for bad in [
            CommonRoleReleaseV2 { activation_daa: 0, ..release },
            CommonRoleReleaseV2 { activation_daa: common, ..release },
            CommonRoleReleaseV2 { activation_daa: u64::MAX, ..release },
            CommonRoleReleaseV2 { genesis: Hash64::default(), ..release },
            CommonRoleReleaseV2 { prior_params_id: Hash::default(), ..release },
            CommonRoleReleaseV2 { prior_schedule_id: Hash::default(), ..release },
        ] {
            assert!(prior.install_common_role_release_v2(bad).is_err());
            assert_eq!(prior.consensus_params_id(), release.prior_params_id);
            assert_eq!(prior.consensus_schedule_id(), release.prior_schedule_id);
        }
        let mut colliding = prior.clone();
        colliding.palw_moe3_market_burn_v2 = Some(crate::config::params::ForkActivation::new(release.activation_daa));
        let duplicate = CommonRoleReleaseV2 {
            prior_params_id: colliding.consensus_params_id(),
            prior_schedule_id: colliding.consensus_schedule_id(),
            ..release
        };
        assert!(duplicate.validate_predecessor(&colliding).is_err());
        prior.install_common_role_release_v2(release).unwrap();
        let id = prior.consensus_params_id();
        let other = CommonRoleReleaseV2 { activation_daa: release.activation_daa + 1, ..release };
        assert!(prior.install_common_role_release_v2(other).is_err());
        assert_eq!(prior.consensus_params_id(), id);
        prior.max_block_mass -= 1;
        assert!(prior.validate_palw_v2().is_err());
    }
}
