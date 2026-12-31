//! Mainnet model governance parameters committed by the genesis coinbase.
//! The fixed-size trailer is independent of the resulting genesis block hash.
use crate::{Hash64, config::params::Params, network::NetworkType, palw_model_pause_v1::ModelPauseBurnPolicyV1};
use borsh::{BorshDeserialize, BorshSerialize};
use std::num::NonZeroU64;

pub mod t12;

#[derive(Clone, Copy, Debug, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
pub struct ModelGovernanceProfile {
    pub activation_daa: u64,
    pub full_protocol_daa: u64,
    pub admission_plan: Hash64,
    pub policy_id: Hash64,
    pub safety_assignment: Hash64,
    pub resume_assignment: Hash64,
    pub pause_sompi: u64,
    pub resume_sompi: u64,
    pub service_until_exclusive: u64,
    pub evidence_window_daa: u64,
    pub service_bond_sompi: u64,
    pub max_retirement_review_daa: u64,
    /// Permit the registered HEX64 disclosure codec for model proposals.
    pub registered_hex64: bool,
    /// Explicit grants to the enrolled committee, each with its own ballot domain.
    pub service_grant: bool,
    pub retirement_review_grant: bool,
    pub retirement_grant: bool,
}

impl ModelGovernanceProfile {
    pub(crate) const TAG: &[u8; 8] = b"MAD2MP01";
    // Candidate Mainnet card. The separate tag commits to the authority boundary
    // without changing the meaning of any existing genesis or Testnet profile.
    pub(crate) const AUTONOMOUS_TAG: &[u8; 8] = b"MAD2MP02";
    const SIZE: usize = 8 * 8 + 4 * 64 + 4;

    pub fn from_genesis_payload(payload: &[u8]) -> Option<Self> {
        let autonomous = payload.ends_with(Self::AUTONOMOUS_TAG);
        let tag = if autonomous { Self::AUTONOMOUS_TAG } else { Self::TAG };
        let bytes = payload.strip_suffix(tag)?;
        let terms = Self::try_from_slice(bytes.get(bytes.len().checked_sub(Self::SIZE)?..)?).ok()?;
        (!autonomous || terms.autonomous_terms()).then_some(terms)
    }

    fn autonomous_terms(self) -> bool {
        self.valid_terms()
            && self.registered_hex64
            && self.pause_sompi == 0
            && self.resume_sompi == 0
            && !self.service_grant
            && !self.retirement_review_grant
            && !self.retirement_grant
    }

    /// Only the admission and stop ballots can create new decisions. The old
    /// resume assignment remains a roster commitment, never an active grant.
    pub fn autonomous_genesis_trailer(self) -> std::io::Result<Vec<u8>> {
        if !self.autonomous_terms() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid autonomous model governance grants"));
        }
        let mut bytes = borsh::to_vec(&self)?;
        bytes.extend_from_slice(Self::AUTONOMOUS_TAG);
        Ok(bytes)
    }

    /// The chain card may precede the governance record with other typed records.
    pub fn genesis_prefix(payload: &[u8]) -> Option<&[u8]> {
        Self::from_genesis_payload(payload)?;
        payload.get(..payload.len().checked_sub(Self::SIZE + Self::TAG.len())?)
    }

    pub fn genesis_trailer(self) -> std::io::Result<Vec<u8>> {
        let mut bytes = borsh::to_vec(&self)?;
        bytes.extend_from_slice(Self::TAG);
        Ok(bytes)
    }

    pub fn burn_policy(self) -> Option<ModelPauseBurnPolicyV1> {
        let mut policy = ModelPauseBurnPolicyV1::new(NonZeroU64::new(self.pause_sompi)?, NonZeroU64::new(self.resume_sompi)?).ok()?;
        policy.resume_assignment = Some((self.resume_assignment, self.service_until_exclusive));
        Some(policy)
    }
}

impl Params {
    /// Assemble only against the public chain card. Other subsystem owners
    /// supply their prerequisite activations on the base before this step.
    pub fn with_mainnet_model_manifest(mut self) -> Result<Self, crate::palw_mode_v2::PalwModeV2Error> {
        use crate::config::params::ForkActivation;
        use crate::palw_mode_v2::PalwModeV2Error;
        if self.net.network_type() != NetworkType::Mainnet {
            return Err(PalwModeV2Error::Invalid("model governance manifest requires mainnet"));
        }
        let profile = ModelGovernanceProfile::from_genesis_payload(self.genesis.coinbase_payload)
            .ok_or(PalwModeV2Error::Invalid("missing mainnet governance manifest"))?;
        let full = ForkActivation::new(profile.full_protocol_daa);
        if self.palw_full_protocol_v1_fence().is_some_and(|existing| existing != full) {
            return Err(PalwModeV2Error::Invalid("full protocol activation differs from governance manifest"));
        }
        self.palw_full_protocol_v1 = Some(full);
        let at = Some(ForkActivation::new(profile.activation_daa));
        self.palw_current_protocol_v1 = at;
        self.palw_common_admission_v1 = at;
        self.mainnet_model_profile().ok_or(PalwModeV2Error::Invalid("invalid mainnet governance terms"))?;
        if profile.registered_hex64 {
            self.install_mainnet_paid_tb1(&profile)?;
        }
        if self.autonomous_model_governance_at(u64::MAX) {
            self.sync_palw_bond_budget_v1();
        }
        self.validate_palw_v2()?;
        Ok(self)
    }

    pub fn mainnet_model_profile(&self) -> Option<ModelGovernanceProfile> {
        if self.net.network_type() != NetworkType::Mainnet {
            return None;
        }
        let p = ModelGovernanceProfile::from_genesis_payload(self.genesis.coinbase_payload)?;
        let autonomous = self.genesis.coinbase_payload.ends_with(ModelGovernanceProfile::AUTONOMOUS_TAG);
        if !p.valid_terms()
            || (!autonomous && p.burn_policy().is_none())
            || self.palw_full_protocol_v1_fence()?.daa_score() != p.full_protocol_daa
            || self.palw_current_protocol_cut() != Some(p.activation_daa)
            || self.palw_common_admission_v1_fence()?.daa_score() != p.activation_daa
        {
            return None;
        }
        Some(p)
    }

    pub fn autonomous_model_governance_at(&self, daa: u64) -> bool {
        self.net.network_type() == NetworkType::Mainnet
            && self.genesis.coinbase_payload.ends_with(ModelGovernanceProfile::AUTONOMOUS_TAG)
            && self.mainnet_model_profile_at(daa).is_some()
    }

    pub fn model_rotation_profile_at(&self, daa: u64) -> Option<ModelGovernanceProfile> {
        if self.restricted_model_authority_at(daa) {
            return None;
        }
        self.public_model_profile_at(daa)
    }

    /// Testnet upgrades bind the full prospective profile in both schedule fingerprints.
    /// The original testnet assignment and genesis remain the authority for enrollment.
    pub fn public_model_profile_at(&self, daa: u64) -> Option<ModelGovernanceProfile> {
        if self.net.network_type() == NetworkType::Mainnet {
            return self.mainnet_model_profile_at(daa);
        }
        let profile = self.palw_t12_model_governance?;
        let plan = if self.is_paid_devnet() { self.palw_tb1_bootstrap_plan_at(daa)? } else { Self::palw_t12_public_tb1_plan_id_v1() };
        ((self.is_palw_testnet12_genesis() || self.is_paid_devnet())
            && profile.valid_terms()
            && profile.pause_sompi == 0
            && profile.resume_sompi == 0
            && daa >= profile.activation_daa
            && self.palw_full_protocol_v1_fence()?.daa_score() == profile.full_protocol_daa
            && self.palw_current_protocol_cut() == Some(profile.activation_daa)
            && self.palw_common_admission_v1_fence()?.is_active(profile.activation_daa)
            && profile.admission_plan == plan)
            .then_some(profile)
    }

    pub fn mainnet_model_profile_at(&self, daa: u64) -> Option<ModelGovernanceProfile> {
        self.mainnet_model_profile().filter(|profile| daa >= profile.activation_daa)
    }
}

impl ModelGovernanceProfile {
    fn valid_terms(self) -> bool {
        self.activation_daa != u64::MAX
            && self.full_protocol_daa <= self.activation_daa
            && self.max_retirement_review_daa > 0
            && self.policy_id != Hash64::default()
            && self.admission_plan != Hash64::default()
            && self.activation_daa < self.service_until_exclusive
            && self.evidence_window_daa > 0
            && self.service_until_exclusive.checked_add(self.evidence_window_daa).is_some()
            && self.service_bond_sompi > 0
            && self.service_bond_sompi <= crate::constants::MAX_SOMPI
            && self.safety_assignment != Hash64::default()
            && self.resume_assignment != Hash64::default()
            && self.safety_assignment != self.resume_assignment
    }
}

#[cfg(test)]
pub(crate) fn test_profile(activation_daa: u64, full_protocol_daa: u64) -> ModelGovernanceProfile {
    ModelGovernanceProfile {
        activation_daa,
        full_protocol_daa,
        admission_plan: Params::palw_t12_public_tb1_plan_id_v1(),
        policy_id: Hash64::from_u64_word(2),
        safety_assignment: Hash64::from_u64_word(3),
        resume_assignment: Hash64::from_u64_word(4),
        pause_sompi: 0,
        resume_sompi: 0,
        service_until_exclusive: activation_daa + 90,
        evidence_window_daa: 21,
        service_bond_sompi: 13,
        max_retirement_review_daa: 8,
        registered_hex64: true,
        service_grant: true,
        retirement_review_grant: false,
        retirement_grant: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::params::{ForkActivation, palw_t12_shipped_params};

    #[test]
    fn autonomous_card_rejects_extra_grants_and_preserves_old_networks() {
        let terms = ModelGovernanceProfile { service_grant: false, ..test_profile(100, 90) };
        let mut params = crate::config::params::MAINNET_PARAMS;
        let mut payload = params.genesis.coinbase_payload.to_vec();
        payload.extend(terms.autonomous_genesis_trailer().unwrap());
        assert_eq!(ModelGovernanceProfile::genesis_prefix(&payload), Some(params.genesis.coinbase_payload));
        params.genesis.coinbase_payload = Box::leak(payload.into_boxed_slice());
        params.palw_full_protocol_v1 = Some(ForkActivation::new(90));
        params.palw_current_protocol_v1 = Some(ForkActivation::new(100));
        params.palw_common_admission_v1 = params.palw_current_protocol_v1;
        assert!(!params.autonomous_model_governance_at(99));
        for at in [100, terms.service_until_exclusive, u64::MAX] {
            assert!(params.autonomous_model_governance_at(at));
            assert!(params.model_rotation_profile_at(at).is_none());
            assert!(params.public_model_profile_at(at).unwrap().burn_policy().is_none());
        }
        for bad in [
            ModelGovernanceProfile { service_grant: true, ..terms },
            ModelGovernanceProfile { retirement_review_grant: true, ..terms },
            ModelGovernanceProfile { retirement_grant: true, ..terms },
            ModelGovernanceProfile { registered_hex64: false, ..terms },
            ModelGovernanceProfile { pause_sompi: 7, resume_sompi: 9, ..terms },
        ] {
            assert!(bad.autonomous_genesis_trailer().is_err());
            let mut bytes = borsh::to_vec(&bad).unwrap();
            bytes.extend_from_slice(ModelGovernanceProfile::AUTONOMOUS_TAG);
            assert!(ModelGovernanceProfile::from_genesis_payload(&bytes).is_none());
        }
        let old = ModelGovernanceProfile { pause_sompi: 7, resume_sompi: 9, ..terms };
        params.genesis.coinbase_payload = Box::leak(old.genesis_trailer().unwrap().into_boxed_slice());
        assert!(!params.autonomous_model_governance_at(100));
        assert!(params.model_rotation_profile_at(100).unwrap().burn_policy().is_some());
        assert!(!palw_t12_shipped_params().autonomous_model_governance_at(u64::MAX));
    }

    #[test]
    fn testnet_stop_and_release_use_distinct_assigned_quorums() {
        use super::super::mad2_admission::control::{Action, Control};
        let terms = test_profile(100, 0);
        let stop_id = Hash64::from_u64_word(1);
        let control = Control {
            model: stop_id,
            artifact: stop_id,
            policy: terms.policy_id,
            version: 1,
            parent: stop_id,
            predecessor: None,
            sequence: 1,
            deadline: 120,
            action: Action::Stop { cause: stop_id },
        };
        let release = Control { action: Action::Release { stop: stop_id }, ..control };
        assert!(terms.burn_policy().is_none());
        assert_ne!(control.scoped_domain(), release.scoped_domain());
        assert_eq!(control.role_assignment(terms), terms.safety_assignment);
        assert_eq!(release.role_assignment(terms), terms.resume_assignment);
        let old = ModelGovernanceProfile { pause_sompi: 7, resume_sompi: 9, ..terms };
        assert_eq!(release.role_assignment(old), old.safety_assignment);
        assert!(old.burn_policy().is_some());
    }

    #[test]
    fn funded_testnet_terms_commit_the_window_grants_and_service_end() {
        let mut params = palw_t12_shipped_params();
        let full = params.palw_full_protocol_v1_fence().unwrap().daa_score();
        let cut = full + 300;
        params.palw_current_protocol_v1 = Some(ForkActivation::new(cut));
        let old_identity = params.consensus_identity_id();
        let old_rules = params.consensus_params_id();
        let old_schedule = params.consensus_schedule_id();
        assert!(params.public_model_profile_at(cut).is_none());
        let terms = test_profile(cut, full);
        params.palw_t12_model_governance = Some(terms);
        assert!(params.public_model_profile_at(cut - 1).is_none());
        assert!(params.public_model_profile_at(cut).is_some());
        assert_eq!(old_identity, params.consensus_identity_id());
        assert_ne!(old_rules, params.consensus_params_id());
        assert_ne!(old_schedule, params.consensus_schedule_id());
        let schedule = params.consensus_schedule_id();
        for bad in [
            ModelGovernanceProfile { pause_sompi: 10, resume_sompi: 20, ..terms },
            ModelGovernanceProfile { resume_sompi: 20, ..terms },
            ModelGovernanceProfile { evidence_window_daa: 0, ..terms },
            ModelGovernanceProfile { service_until_exclusive: cut, ..terms },
            ModelGovernanceProfile { service_until_exclusive: u64::MAX, ..terms },
            ModelGovernanceProfile { resume_assignment: terms.safety_assignment, ..terms },
            ModelGovernanceProfile { admission_plan: Hash64::default(), ..terms },
        ] {
            params.palw_t12_model_governance = Some(bad);
            assert!(params.public_model_profile_at(cut).is_none());
            assert_ne!(params.consensus_schedule_id(), schedule);
        }
        let mut payload = vec![0xfa, 0x13];
        payload.extend(terms.genesis_trailer().unwrap());
        assert_eq!(ModelGovernanceProfile::genesis_prefix(&payload), Some([0xfa, 0x13].as_slice()));
        payload.pop();
        assert!(ModelGovernanceProfile::genesis_prefix(&payload).is_none());
    }
}
