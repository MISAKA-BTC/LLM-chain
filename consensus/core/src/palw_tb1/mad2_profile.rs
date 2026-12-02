//! Mainnet model governance parameters committed by the genesis coinbase.
//! The fixed-size trailer is independent of the resulting genesis block hash.
use crate::{Hash64, config::params::Params, network::NetworkType, palw_model_pause_v1::ModelPauseBurnPolicyV1};
use borsh::{BorshDeserialize, BorshSerialize};
use std::num::NonZeroU64;

#[derive(Clone, Copy, Debug, BorshSerialize, BorshDeserialize)]
pub struct ModelGovernanceProfile {
    pub activation_daa: u64,
    pub admission_plan: Hash64,
    pub safety_assignment: Hash64,
    pub resume_assignment: Hash64,
    pub pause_sompi: u64,
    pub resume_sompi: u64,
    pub service_until_exclusive: u64,
    pub service_bond_sompi: u64,
    pub max_retirement_review_daa: u64,
    /// Explicit grants to the enrolled committee, each with its own ballot domain.
    pub service_grant: bool,
    pub retirement_review_grant: bool,
    pub retirement_grant: bool,
}

impl ModelGovernanceProfile {
    pub(crate) const TAG: &[u8; 8] = b"MAD2MP01";
    const SIZE: usize = 6 * 8 + 3 * 64 + 3;

    pub fn from_genesis_payload(payload: &[u8]) -> Option<Self> {
        let bytes = payload.strip_suffix(Self::TAG)?;
        Self::try_from_slice(bytes.get(bytes.len().checked_sub(Self::SIZE)?..)?).ok()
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
    pub fn mainnet_model_profile(&self) -> Option<ModelGovernanceProfile> {
        if self.net.network_type() != NetworkType::Mainnet { return None; }
        let p = ModelGovernanceProfile::from_genesis_payload(self.genesis.coinbase_payload)?;
        if p.activation_daa == u64::MAX || p.max_retirement_review_daa == 0
            || p.admission_plan == Hash64::default() || p.activation_daa >= p.service_until_exclusive
            || p.service_bond_sompi == 0 || p.service_bond_sompi > crate::constants::MAX_SOMPI
            || p.safety_assignment == Hash64::default()
            || p.resume_assignment == Hash64::default() || p.burn_policy().is_none()
            || self.palw_current_protocol_cut() != Some(p.activation_daa)
            || self.palw_common_admission_v1_fence()?.daa_score() != p.activation_daa
        { return None; }
        Some(p)
    }

    pub fn mainnet_model_profile_at(&self, daa: u64) -> Option<ModelGovernanceProfile> {
        self.mainnet_model_profile().filter(|profile| daa >= profile.activation_daa)
    }
}
