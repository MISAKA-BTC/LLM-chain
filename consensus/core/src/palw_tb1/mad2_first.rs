//! One prospective first committee on public T12. No preset selects a boundary.
//! The pinned plan and the owner consent format are unchanged. The new absolute
//! service end is already signed by every owner in MAD2BD01.
use super::mad2_profile::ModelGovernanceProfile;
use crate::{
    Hash64,
    config::{genesis::PALW_T12_GENESIS, params::Params},
    network::{NetworkId, NetworkType},
    palw_gc2::capacity_v1::CapacityAnchorV1,
    palw_state_v2::PalwChainStateV2,
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::io;

pub const TERM: u64 = 4096;
pub const EVIDENCE: u64 = 64;
pub const BOND: u64 = 20_165_333_013;
pub const SEATS: usize = 4;
const DOMAIN: &[u8] = b"MISAKA/testnet-12/MAD2/first-enrollment/v1";

#[derive(Debug, Clone, Copy, Eq, PartialEq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FirstEnrollmentV1 {
    pub version: u16,
    pub network: Hash64,
    pub genesis: Hash64,
    pub activation_daa: u64,
    pub adoption_anchor: CapacityAnchorV1,
    pub prior_params_id: kaspa_hashes::Hash,
    pub prior_schedule_id: kaspa_hashes::Hash,
    pub prior_identity_id: kaspa_hashes::Hash,
    pub admission_plan: Hash64,
}

crate::palw_native_resource_v1::native_struct!(FirstEnrollmentV1; version, network, genesis, activation_daa,
    adoption_anchor, prior_params_id, prior_schedule_id, prior_identity_id, admission_plan);

fn domain() -> Hash64 {
    crate::palw_attempt_v2::palw_network_domain_v2_for(b"testnet-12", Some(PALW_T12_GENESIS.hash))
}

impl FirstEnrollmentV1 {
    pub fn new(prior: &Params, activation_daa: u64, adoption_anchor: CapacityAnchorV1) -> Result<Self, String> {
        let stage = Self {
            version: 1,
            network: domain(),
            genesis: PALW_T12_GENESIS.hash,
            activation_daa,
            adoption_anchor,
            prior_params_id: prior.consensus_params_id(),
            prior_schedule_id: prior.consensus_schedule_id(),
            prior_identity_id: prior.consensus_identity_id(),
            admission_plan: Params::palw_t12_public_tb1_plan_id_v1(),
        };
        stage.validate_against_params(prior)?;
        Ok(stage)
    }

    pub fn validate(&self) -> io::Result<()> {
        let a = self.adoption_anchor;
        if self.version != 1
            || self.genesis != PALW_T12_GENESIS.hash
            || self.network != domain()
            || self.admission_plan != Params::palw_t12_public_tb1_plan_id_v1()
            || [self.prior_params_id, self.prior_identity_id, self.prior_schedule_id].contains(&kaspa_hashes::Hash::default())
            || [a.block, a.palw_state].contains(&Hash64::default())
            || a.blue_score == u64::MAX
            || a.daa_score >= self.activation_daa
            || self.activation_daa.checked_add(TERM + EVIDENCE).is_none_or(|x| x == u64::MAX)
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid T12 MAD2 first enrollment"));
        }
        Ok(())
    }

    pub fn validate_against_params(&self, prior: &Params) -> Result<(), String> {
        self.validate().map_err(|e| e.to_string())?;
        let parent = self.adoption_anchor.daa_score;
        let p = prior.public_model_profile_at(parent).ok_or("missing public MAD2 predecessor")?;
        if prior.net != NetworkId::with_suffix(NetworkType::Testnet, 12)
            || prior.genesis.hash != self.genesis
            || prior.is_paid_devnet()
            || prior.palw_mad2_first.is_some()
            || prior.mad2_first_predecessor().is_some()
            || prior.consensus_params_id() != self.prior_params_id
            || prior.consensus_schedule_id() != self.prior_schedule_id
            || prior.consensus_identity_id() != self.prior_identity_id
            || p.admission_plan != self.admission_plan
            || p.service_until_exclusive > parent
            || p.evidence_window_daa != EVIDENCE
            || p.service_bond_sompi != BOND
            || prior.palw_fences_v1().iter().any(|(_, f)| f.is_some_and(|v| v.daa_score() == self.activation_daa))
        {
            return Err("wrong T12 MAD2 predecessor, service term, bond, evidence or shared fence".into());
        }
        Ok(())
    }

    pub fn id(&self) -> io::Result<Hash64> {
        self.validate()?;
        Ok(Hash64::from_bytes(Sha3_512::new().chain_update(DOMAIN).chain_update(borsh::to_vec(self)?).finalize().into()))
    }

    pub fn end(&self) -> Option<u64> {
        self.activation_daa.checked_add(TERM)
    }
    pub fn accepts(&self, daa: u64) -> bool {
        daa >= self.activation_daa && self.end().is_some_and(|end| daa < end)
    }
}

/// Framing only. Candidate selection and acceptance also require enrollment_profile.
pub fn carrier_profile(params: &Params, daa: u64) -> Option<ModelGovernanceProfile> {
    let mut p = params.public_model_profile_at(daa)?;
    if let Some(stage) = params.palw_mad2_first.filter(|s| daa >= s.activation_daa) {
        stage.validate().ok()?;
        if p.admission_plan != stage.admission_plan
            || p.service_bond_sompi != BOND
            || p.evidence_window_daa != EVIDENCE
            || params.genesis.hash != stage.genesis
            || params.is_paid_devnet()
            || p.service_until_exclusive > stage.adoption_anchor.daa_score
        {
            return None;
        }
        p.service_until_exclusive = stage.end()?;
    }
    Some(p)
}

/// No fallback to unfunded enrollment on an invalid or missing selected history.
pub fn enrollment_profile(
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
) -> Result<Option<ModelGovernanceProfile>, &'static str> {
    if params.palw_t12_model_authority.is_some_and(|f| daa >= f.activation_daa) {
        return Err("first enrollment is closed under migrated Testnet12 governance");
    }
    let Some(stage) = params.palw_mad2_first.filter(|s| daa >= s.activation_daa) else {
        return Ok(params.public_model_profile_at(daa));
    };
    if !stage.accepts(daa) || !state.mad2_first_eligible(stage, daa) {
        return Err("MAD2 first enrollment expired, already used or not anchored to this selected state");
    }
    carrier_profile(params, daa).map(Some).ok_or("missing funded MAD2 first enrollment profile")
}

#[cfg(test)]
pub(crate) fn fixture() -> (Params, FirstEnrollmentV1) {
    use crate::config::params::{OverrideParams, current_protocol_config_tests::funded_court_fixture, palw_t12_shipped_params};
    let shipped = palw_t12_shipped_params();
    let full = shipped.palw_full_protocol_v1_fence().unwrap().daa_score();
    let cut = full + 10_000;
    let mut duty = funded_court_fixture(cut);
    let mut p = super::mad2_profile::test_profile(cut, full);
    p.service_until_exclusive = cut + TERM;
    p.service_bond_sompi = BOND;
    p.evidence_window_daa = EVIDENCE;
    duty.model_governance = Some(p);
    let mut overrides = OverrideParams::from(shipped.clone());
    overrides.palw_common_duty = Some(duty);
    let prior = shipped.override_params(overrides).unwrap();
    let a = p.service_until_exclusive + 100;
    let anchor = CapacityAnchorV1 {
        daa_score: a - 1,
        blue_score: 12345,
        block: Hash64::from_u64_word(701),
        palw_state: Hash64::from_u64_word(702),
    };
    let stage = FirstEnrollmentV1::new(&prior, a, anchor).unwrap();
    (prior, stage)
}
