//! Finite opt-in for binding existing keys to a native-selected successor duty.
//! This authority neither chooses ROLE seats nor changes the native key codec.
use super::*;
#[cfg(test)]
use libcrux_ml_dsa::ml_dsa_87;
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87VerificationKey, MLDSA87Signature};

pub const DUTY_KEY_OWNER_DOMAIN: &[u8] = b"MISAKA/resident-duty-key-policy/owner/v1";
pub const DUTY_KEY_WORKER_DOMAIN: &[u8] = b"MISAKA/resident-duty-key-policy/worker/v1";
pub const DUTY_KEY_ID_DOMAIN: &[u8] = b"MISAKA/resident-duty-key-policy/v1";
pub const DUTY_KEY_POLICY_FILE: &str = "resident-duty-key-policy-v1.json";
/// Separate the first signed source and its change for per-seat duties.
pub const ISOLATED_SPLIT_FEE_TOKEN: &str = "isolated-role-split-v4.packet";
pub const DUTY_KEY_FEE_TOKEN: &str = "resident-role-publication-v1.packet";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct DutyKeyPolicyTermsV1 {
    /// Local signed mandate only. 1 binds the scheduled profile, 2 the
    /// isolated rolling cohort, 3 ordinary Testnet12 and its exact stage table.
    /// 4 requires an explicit private paid genesis with pinned generation rules.
    /// 5 binds the autonomous Mainnet generation, using its own funded table.
    /// 6 pins the Mainnet public activation and its per-duty KEY06 schedule.
    pub version: u16,
    pub genesis: Hash64,
    pub consensus_params: kaspa_hashes::Hash,
    pub consensus_schedule: kaspa_hashes::Hash,
    pub profile: Hash64,
    pub initial_assignment: Hash64,
    pub initial_authority: Hash64,
    pub owner: Hash64,
    pub worker: Hash64,
    pub channels: [Hash64; 3],
    pub maximum_successor_generations: u16,
    pub not_before_daa: u64,
    pub expires_daa: u64,
    pub drain_until_daa: u64,
    pub maximum_bindings: u16,
    pub maximum_signed_bytes: u64,
    pub maximum_retained_bytes: u64,
    pub maximum_role_exposure_sompi: u64,
    pub maximum_service_until_daa: u64,
    pub maximum_evidence_until_daa: u64,
}

impl DutyKeyPolicyTermsV1 {
    pub fn check_finite(&self) -> io::Result<()> {
        let bytes = (kaspa_consensus_core::palw_tb1::common_keys::SCHEDULE_PAYLOAD_LEN as u64)
            .checked_mul(u64::from(self.maximum_bindings)).ok_or_else(|| bad("duty key budget overflows"))?;
        let public = self.genesis == kaspa_consensus_core::config::genesis::PALW_T12_GENESIS.hash;
        let network_allowed = match self.version {
            1 | 2 => true,
            3 => public,
            4 => cfg!(feature = "private-tb1-generation") && !public,
            5 | 6 => !public,
            _ => false,
        };
        if !network_allowed
            || (matches!(self.version, 3 | 4) && self.profile != kaspa_consensus_core::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY.id())
            || (matches!(self.version, 3..=6) && (self.owner == self.worker || self.channels[0] == self.channels[1]
                || self.channels[0] == self.channels[2] || self.channels[1] == self.channels[2]))
            || (self.version == 2 && self.profile != self.genesis)
            || [self.genesis, self.profile, self.initial_assignment, self.initial_authority, self.owner, self.worker]
                .contains(&Hash64::default())
            || self.channels.contains(&Hash64::default())
            || self.consensus_params == kaspa_hashes::Hash::default()
            || self.consensus_schedule == kaspa_hashes::Hash::default()
            || self.maximum_successor_generations == 0 || self.maximum_successor_generations >= 256
            || self.maximum_bindings == 0 || self.maximum_bindings > self.maximum_successor_generations
            || self.not_before_daa >= self.expires_daa || self.expires_daa > self.drain_until_daa
            || self.drain_until_daa == u64::MAX
            || self.maximum_signed_bytes < bytes
            || self.maximum_retained_bytes < bytes.checked_mul(2).ok_or_else(|| bad("duty retained budget overflows"))?
            || self.maximum_role_exposure_sompi == 0 || self.maximum_role_exposure_sompi == u64::MAX
            || self.maximum_role_exposure_sompi.checked_mul(u64::from(self.maximum_bindings)).is_none()
            || self.maximum_service_until_daa == 0
            || self.maximum_service_until_daa >= self.maximum_evidence_until_daa
            || self.maximum_evidence_until_daa == u64::MAX
        {
            return Err(bad("duty key authority lacks finite native lineage, existing keys, time or retention bounds"));
        }
        Ok(())
    }
    /// Both public ordinary mandates use the original KEY02 exchange. The
    /// signed version and corresponding native scope remain network-specific.
    pub fn public_key02(&self) -> bool { matches!(self.version, 3 | 5) }

    pub fn public_binding(&self) -> bool { self.public_key02() || self.version == 6 }

    /// KEY06 is a separate grant. A stage-capacity ID never delegates a
    /// scheduled successor, even on a node which has since activated GC2.
    pub fn check_mainnet_schedule(&self, params: &kaspa_consensus_core::config::params::Params, daa: u64) -> io::Result<()> {
        self.check_finite()?;
        if self.version != 6 || self.genesis != params.genesis.hash
            || !(self.not_before_daa..self.drain_until_daa).contains(&daa)
            || self.consensus_params != params.consensus_params_id()
            || self.consensus_schedule != params.consensus_schedule_id()
            || params.mainnet_tb1_generation_profile_at(self.not_before_daa)
                .is_none_or(|card| params.palw_tb1_stage_capacity_policy().is_none_or(|p| p.id() != card.stage_capacity.id()))
            || params.isolated_gc2_profile_at(self.not_before_daa).is_none_or(|p|
                p.public_activation_id() != Some(self.profile) || !p.public_activation().is_some_and(|a| a.is_mainnet()))
        {
            return Err(bad("KEY06 requires the pinned active Mainnet GC2 and funded ROLE generation"));
        }
        Ok(())
    }

    pub fn check_mainnet_generation(&self, params: &kaspa_consensus_core::config::params::Params, daa: u64) -> io::Result<()> {
        self.check_finite()?;
        if self.version != 5 || self.genesis != params.genesis.hash
            || !(self.not_before_daa..self.drain_until_daa).contains(&daa)
            || self.consensus_params != params.consensus_params_id()
            || self.consensus_schedule != params.consensus_schedule_id()
            || params.mainnet_tb1_generation_profile_at(self.not_before_daa)
                .is_none_or(|card| card.stage_capacity.id() != self.profile)
        {
            return Err(bad("public KEY02 mandate requires its active autonomous Mainnet generation and capacity policy"));
        }
        Ok(())
    }

    /// Used before opening signing keys and on the selected branch. A private
    /// mandate cannot authorize even another exercise with a different schedule.
    pub fn check_isolated_generation(&self, params: &kaspa_consensus_core::config::params::Params, daa: u64) -> io::Result<()> {
        use kaspa_consensus_core::network::{NetworkId, NetworkType};
        self.check_finite()?;
        if self.version != 4 || params.net != NetworkId::with_suffix(NetworkType::Devnet, 1)
            || !params.is_paid_devnet() || params.is_paid_rolling_court_v7()
            || params.isolated_gc2_profile().is_some() || params.palw_fast_final600.is_some()
            || params.palw_mad2_first.is_some()
            || params.genesis.hash != self.genesis
            || params.palw_tb1_generation.is_none_or(|r| r.genesis != self.genesis
                || r.activation_daa > self.not_before_daa || r.activation_daa > daa)
            || !params.palw_common_recovery_active_at(daa) || !params.palw_tb1_common_roles_active_at(daa)
            || !params.palw_common_admission_active_at(daa)
            || params.palw_tb1_stage_capacity_policy().is_none_or(|p| p.id() != self.profile)
            || self.consensus_params != params.consensus_params_id()
            || self.consensus_schedule != params.consensus_schedule_id()
        {
            return Err(bad("isolated duty requires the matching active paid devnet generation schedule"));
        }
        Ok(())
    }

    pub fn id(&self) -> io::Result<Hash64> {
        self.check_finite()?;
        Ok(authority_id(DUTY_KEY_ID_DOMAIN, &borsh::to_vec(self)?))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedDutyKeyPolicyV1 {
    pub terms: DutyKeyPolicyTermsV1,
    pub owner_key_hex: String,
    pub worker_key_hex: String,
    pub owner_signature_hex: String,
    pub worker_signature_hex: String,
}
impl SignedDutyKeyPolicyV1 {
    pub fn verify(&self) -> io::Result<[[u8; 2592]; 2]> {
        self.terms.check_finite()?;
        fn hex<const N: usize>(text: &str) -> io::Result<[u8; N]> {
            if text.len() != N * 2 { return Err(bad("duty key policy proof has an invalid width")); }
            let mut out = [0; N];
            faster_hex::hex_decode(text.as_bytes(), &mut out).map_err(bad)?;
            Ok(out)
        }
        let keys = [hex::<2592>(&self.owner_key_hex)?, hex::<2592>(&self.worker_key_hex)?];
        let message = borsh::to_vec(&self.terms)?;
        for (((key, identity), domain), proof) in keys.iter().zip([self.terms.owner, self.terms.worker])
            .zip([DUTY_KEY_OWNER_DOMAIN, DUTY_KEY_WORKER_DOMAIN])
            .zip([&self.owner_signature_hex, &self.worker_signature_hex])
        {
            if kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(key) != identity {
                return Err(bad("duty key policy signer differs from its explicit native identity"));
            }
            kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(&MLDSA87VerificationKey::new(*key), &message, domain,
                &MLDSA87Signature::new(hex::<4627>(proof)?)).map_err(|_| bad("invalid finite duty key policy signature"))?;
        }
        Ok(keys)
    }
}

#[cfg(test)]
mod tests;
