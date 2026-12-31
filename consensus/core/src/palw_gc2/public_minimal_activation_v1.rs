//! Prospective public Minimal admission over an already active public P2 V2,
//! FastFinal cycle and I17 schedule. Installation changes no existing policy.
use super::{minimal_activation_v1::IsolatedMinimalActivationV1, public_activation::PublicActivationV1};
use crate::{
    Hash64, config::params::Params, palw_state_v2::PalwChainStateV2,
    palw_unified_carrier_and_eligibility_v1::schedule::NativeRateClockPolicy,
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::{io, ops::Deref};

const MAGIC: &[u8; 8] = b"MSKT12M1";
const DOMAIN: &[u8] = b"MISAKA/testnet-12/GC2/minimal-activation/v1";
pub const MAX_BYTES: usize = 65_536;

fn invalid(reason: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("invalid public Minimal GC2: {reason}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PublicMinimalActivationV1 {
    pub common: IsolatedMinimalActivationV1,
    pub prior_public_activation_id: Hash64,
}

impl Deref for PublicMinimalActivationV1 {
    type Target = IsolatedMinimalActivationV1;
    fn deref(&self) -> &Self::Target {
        &self.common
    }
}

impl PublicMinimalActivationV1 {
    pub fn validate(&self) -> io::Result<()> {
        self.profile.validate_native_activation().map_err(invalid)?;
        if self.version != 1
            || self.genesis != crate::config::genesis::PALW_T12_GENESIS.hash
            || [
                self.network,
                self.base_profile_id,
                self.adoption_anchor.block,
                self.adoption_anchor.palw_state,
                self.prior_public_activation_id,
            ]
            .contains(&Hash64::default())
            || [self.prior_params_id, self.prior_schedule_id, self.prior_identity_id].contains(&kaspa_hashes::Hash::default())
            || self.activation_daa == u64::MAX
            || self.adoption_anchor.daa_score >= self.activation_daa
            || self.adoption_anchor.blue_score == u64::MAX
            || self.profile.network != self.network
            || self.profile.activation_daa > self.adoption_anchor.daa_score
            || self.schedule.activation_daa > self.profile.activation_daa
            || self.profile.carrier_policy != Params::fast_final600_schedule_id(&self.schedule)
            || !matches!(self.schedule.rate_clock, NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms }
                if origin_ms == self.profile.origin_ms)
        {
            return Err(invalid("version, network, immutable policy or predecessor pins"));
        }
        self.check_child_daa(self.activation_daa)
    }

    pub fn check_child_daa(&self, child_daa: u64) -> io::Result<()> {
        let maximum = super::public_activation::PublicCalendarV2::RULES.width;
        let distance = child_daa.checked_sub(self.adoption_anchor.daa_score);
        if child_daa < self.activation_daa || !distance.is_some_and(|n| n > 0 && n <= maximum) {
            return Err(invalid("selected child outside the named V2 crossing"));
        }
        Ok(())
    }

    pub fn validate_for_public(&self, public: &PublicActivationV1) -> io::Result<()> {
        self.validate()?;
        let m = &public.manifest;
        if public.adoption_v2.is_none()
            || public.id().map_err(|e| invalid(format!("{e:?}")))? != self.prior_public_activation_id
            || m.network != self.network
            || m.genesis != self.genesis
            || m.contract_id().map_err(|e| invalid(format!("{e:?}")))? != self.base_profile_id
            || m.activation_daa > self.adoption_anchor.daa_score
            || self.activation_daa >= m.dealer.enroll_until_daa
        {
            return Err(invalid("exact public P2 V2 and original dealer lifetime required"));
        }
        crate::palw_state_v2::moe3_award::gc2_confirmation::validate_minimal_source_activation_v1(m, self.activation_daa)
    }

    fn check_existing_policies(&self, prior: &Params) -> Result<(), String> {
        if prior.palw_fast_final600 != Some(self.profile) || prior.palw_exec_schedule != Some(self.schedule) {
            return Err("public Minimal requires the identical original cycle and I17 schedule".into());
        }
        Ok(())
    }

    pub fn validate_against_params(&self, prior: &Params) -> Result<(), String> {
        let profile = prior.palw_public_gc2.ok_or("missing public P2")?;
        let public = profile.public_activation().ok_or("missing public P2 descriptor")?;
        self.validate_for_public(&public).map_err(|e| e.to_string())?;
        self.check_existing_policies(prior)?;
        if prior.is_paid_devnet()
            || prior.genesis.hash != self.genesis
            || profile.public_minimal_activation().is_some()
            || prior.consensus_params_id() != self.prior_params_id
            || prior.consensus_schedule_id() != self.prior_schedule_id
            || prior.consensus_identity_id() != self.prior_identity_id
            || !prior.palw_schedule_candidate_valid(&self.schedule)
            || prior.mergeset_size_limit_history().upper_bound() != public.calendar().1
        {
            return Err("public Minimal requires the identical already active cycle, I17 and public P2 predecessor".into());
        }
        self.profile.court.check_native_supply(prior, self.activation_daa).map_err(str::to_owned)
    }

    pub fn check_adoption_parent(&self, state: &PalwChainStateV2) -> io::Result<()> {
        let public = state.gc2_public_activation()?.ok_or_else(|| invalid("missing native public P2 descriptor"))?;
        self.validate_for_public(&public)?;
        let parent = state.last_point().ok_or_else(|| invalid("missing selected parent"))?;
        state
            .selected_rate_clock_ms()?
            .and_then(|elapsed| self.profile.origin_ms.checked_add(elapsed))
            .ok_or_else(|| invalid("selected parent lacks a representable native I17 clock"))?;
        let anchor = self.adoption_anchor;
        if (parent.block, parent.daa_score, parent.blue_score, state.state_root())
            != (anchor.block, anchor.daa_score, anchor.blue_score, anchor.palw_state)
            || state.gc2_protocol_manifest()? != Some(public.manifest)
        {
            return Err(invalid("selected parent, inner state root or native manifest mismatch"));
        }
        Ok(())
    }

    pub fn id(&self) -> io::Result<Hash64> {
        self.validate()?;
        super::commitment(DOMAIN, self).map_err(|e| invalid(format!("{e:?}")))
    }

    /// Human-readable, explicitly supplied inputs for offline assembly. Persistent
    /// override JSON uses the framed hexadecimal representation instead.
    pub fn from_fields_json(bytes: &[u8]) -> io::Result<Self> {
        #[derive(serde::Serialize, serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fields {
            common: IsolatedMinimalActivationV1,
            prior_public_activation_id: Hash64,
        }
        if bytes.is_empty() || bytes.len() > MAX_BYTES {
            return Err(invalid("JSON descriptor length"));
        }
        let fields: Fields = serde_json::from_slice(bytes).map_err(invalid)?;
        let raw = serde_json::from_slice(bytes).map_err(invalid)?;
        let canonical = serde_json::from_slice(&serde_json::to_vec(&fields).map_err(invalid)?).map_err(invalid)?;
        super::minimal_activation_v1::known_json_fields(&raw, &canonical)?;
        let value = Self { common: fields.common, prior_public_activation_id: fields.prior_public_activation_id };
        value.validate()?;
        Ok(value)
    }

    pub fn to_bytes(&self) -> io::Result<Vec<u8>> {
        self.validate()?;
        let mut bytes = MAGIC.to_vec();
        BorshSerialize::serialize(self, &mut bytes)?;
        if bytes.len() > MAX_BYTES {
            return Err(invalid("wire length"));
        }
        Ok(bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(invalid("wire length"));
        }
        let body = bytes.strip_prefix(MAGIC.as_slice()).ok_or_else(|| invalid("wire magic"))?;
        let value: Self = borsh::from_slice(body)?;
        value.validate()?;
        Ok(value)
    }

    pub fn view(&self) -> io::Result<serde_json::Value> {
        Ok(serde_json::json!({ "version":self.version,"activationId":self.id()?,
            "priorPublicActivationId":self.prior_public_activation_id,"activationDaa":self.activation_daa,
            "adoptionAnchor":self.adoption_anchor,"baseProfileId":self.base_profile_id,"cycleId":self.profile.id(),
            "priorParamsId":self.prior_params_id,"priorScheduleId":self.prior_schedule_id,"priorIdentityId":self.prior_identity_id }))
    }
}

impl serde::Serialize for PublicMinimalActivationV1 {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&faster_hex::hex_string(&self.to_bytes().map_err(serde::ser::Error::custom)?))
    }
}

impl<'de> serde::Deserialize<'de> for PublicMinimalActivationV1 {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let hex = <String as serde::Deserialize>::deserialize(deserializer)?;
        if hex.len() > 2 * MAX_BYTES || hex.len() % 2 != 0 {
            return Err(serde::de::Error::custom("invalid public Minimal hex length"));
        }
        let mut bytes = vec![0; hex.len() / 2];
        faster_hex::hex_decode(hex.as_bytes(), &mut bytes).map_err(serde::de::Error::custom)?;
        Self::from_bytes(&bytes).map_err(serde::de::Error::custom)
    }
}

impl Params {
    pub fn public_minimal_predecessor(&self) -> Option<Self> {
        let profile = self.palw_public_gc2?;
        profile.public_minimal_activation()?;
        let mut prior = self.clone();
        prior.palw_public_gc2 = Some(profile.without_public_minimal_activation());
        Some(prior)
    }

    pub fn install_public_minimal_activation(&mut self, value: PublicMinimalActivationV1) -> Result<(), String> {
        let base = self.palw_public_gc2.ok_or("public Minimal requires public P2 V2")?;
        if let Some(old) = base.public_minimal_activation() {
            if old != value {
                return Err("existing public Minimal activation cannot be replaced".into());
            }
            return self.validate_palw_v2().map_err(|e| e.to_string());
        }
        self.validate_palw_v2().map_err(|e| format!("invalid public Minimal predecessor: {e}"))?;
        value.validate_against_params(self)?;
        let mut configured = self.clone();
        configured.palw_public_gc2 = Some(base.with_public_minimal_activation(value).map_err(|e| e.to_string())?);
        configured.validate_palw_v2().map_err(|e| e.to_string())?;
        *self = configured;
        Ok(())
    }
}

crate::palw_native_resource_v1::native_struct!(PublicMinimalActivationV1; common, prior_public_activation_id);

#[cfg(test)]
pub(crate) fn fixture() -> (PublicActivationV1, PublicMinimalActivationV1) {
    let (_, mut public) = super::public_activation::fixture_v2();
    let (_, mut common) = super::minimal_activation_v1::fixture();
    let cut = public.manifest.activation_daa;
    public.manifest.confirmation_depth = 1;
    public.manifest.maturity =
        Some(super::profile::MaturityRules { from_daa: cut, max_original_depth: 1, max_custody_bytes: 5921, max_progress_bytes: 366 });
    common.genesis = public.manifest.genesis;
    common.network = public.manifest.network;
    common.base_profile_id = public.manifest.contract_id().unwrap();
    common.profile.network = common.network;
    common.profile.activation_daa = cut;
    common.schedule.activation_daa = cut;
    common.profile.carrier_policy = Params::fast_final600_schedule_id(&common.schedule);
    common.profile.review.as_mut().unwrap().clock_policy = common.profile.carrier_policy;
    common.profile.retarget.as_mut().unwrap().clock_policy = common.profile.carrier_policy;
    common.adoption_anchor.daa_score = cut + 1;
    common.adoption_anchor.blue_score = public.manifest.bootstrap.blue_score + 2;
    common.activation_daa = cut + 2;
    let value = PublicMinimalActivationV1 { common, prior_public_activation_id: public.id().unwrap() };
    value.validate_for_public(&public).unwrap();
    (public, value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::params::{OverrideParams, palw_t12_shipped_params};

    #[test]
    fn public_wire_predecessor_and_boundary_are_immutable() {
        let (public, value) = fixture();
        let bytes = value.to_bytes().unwrap();
        assert_eq!(PublicMinimalActivationV1::from_bytes(&bytes).unwrap(), value);
        let fields = serde_json::json!({"common":value.common,"prior_public_activation_id":value.prior_public_activation_id});
        assert_eq!(PublicMinimalActivationV1::from_fields_json(&serde_json::to_vec(&fields).unwrap()).unwrap(), value);
        let mut unknown = fields;
        unknown["common"]["schedule"]["unsupported"] = serde_json::Value::Bool(true);
        assert!(PublicMinimalActivationV1::from_fields_json(&serde_json::to_vec(&unknown).unwrap()).is_err());
        let body = borsh::to_vec(&value.common).unwrap();
        let mut expected = MAGIC.to_vec();
        expected.extend_from_slice(&body);
        expected.extend_from_slice(value.prior_public_activation_id.as_byte_slice());
        assert_eq!(bytes, expected);
        use sha3::{Digest, Sha3_512};
        let digest = Sha3_512::new().chain_update(DOMAIN).chain_update(&bytes[MAGIC.len()..]).finalize();
        assert_eq!(value.id().unwrap().as_byte_slice(), digest.as_slice());
        assert_eq!(serde_json::from_slice::<PublicMinimalActivationV1>(&serde_json::to_vec(&value).unwrap()).unwrap(), value);
        assert!(PublicMinimalActivationV1::from_bytes(&body).is_err());
        assert!(PublicMinimalActivationV1::from_bytes(&[bytes.as_slice(), &[0]].concat()).is_err());
        assert!(PublicMinimalActivationV1::from_bytes(&bytes[..bytes.len() - 1]).is_err());
        assert!(value.check_child_daa(value.activation_daa - 1).is_err());
        assert!(value.check_child_daa(value.adoption_anchor.daa_score + 180).is_ok());
        assert!(value.check_child_daa(value.adoption_anchor.daa_score + 181).is_err());
        let mut wrong = value;
        wrong.prior_public_activation_id = Hash64::from_u64_word(72);
        assert!(wrong.validate_for_public(&public).is_err());
        assert!(value.validate_for_public(&super::super::public_activation::fixture().1).is_err());
        assert!(value.common.validate().is_err());
    }

    #[test]
    fn predecessor_policy_equality_is_byte_exact_and_explicit() {
        let (_, value) = fixture();
        let mut prior = palw_t12_shipped_params();
        assert!(value.check_existing_policies(&prior).is_err());
        prior.palw_exec_schedule = Some(value.schedule);
        assert!(value.check_existing_policies(&prior).is_err());
        prior.palw_exec_schedule = None;
        prior.palw_fast_final600 = Some(value.profile);
        assert!(value.check_existing_policies(&prior).is_err());
        prior.palw_exec_schedule = Some(value.schedule);
        value.check_existing_policies(&prior).unwrap();
        prior.palw_exec_schedule.as_mut().unwrap().generation += 1;
        assert!(value.check_existing_policies(&prior).is_err());
        prior.palw_fast_final600.as_mut().unwrap().max_jobs_per_cycle += 1;
        assert!(value.check_existing_policies(&prior).is_err());
        prior.palw_exec_schedule = Some(value.schedule);
        assert!(value.check_existing_policies(&prior).is_err());
    }

    #[test]
    fn synthetic_public_predecessor_checks_each_descriptor_and_parameter_pin() {
        let (historical, _) = super::super::public_activation::fixture_v2();
        let (public, mut value) = fixture();
        let mut prior = historical.clone();
        prior.install_public_gc2_profile(public, historical).unwrap();
        // Model an already provisioned predecessor for the descriptor predicate.
        // No published preset or startup override supplies these synthetic terms.
        let origin_ms = prior.genesis.timestamp - 2 * crate::palw_unified_carrier_and_eligibility_v1::UAI1_CARRIER_SLOT_MS_V1;
        value.common.profile.origin_ms = origin_ms;
        value.common.schedule.rate_clock = NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms };
        let clock_id = Params::fast_final600_schedule_id(&value.schedule);
        value.common.profile.carrier_policy = clock_id;
        value.common.profile.review.as_mut().unwrap().clock_policy = clock_id;
        value.common.profile.retarget.as_mut().unwrap().clock_policy = clock_id;
        prior.max_block_mass = 1 << 26;
        prior.palw_winner_service_capacity = Some(value.profile.court.aggregate_per_interval);
        prior.palw_fast_final600 = Some(value.profile);
        prior.palw_exec_schedule = Some(value.schedule);
        value.common.prior_params_id = prior.consensus_params_id();
        value.common.prior_schedule_id = prior.consensus_schedule_id();
        value.common.prior_identity_id = prior.consensus_identity_id();
        value.validate_against_params(&prior).unwrap();
        let mut configured = OverrideParams::from(prior.clone());
        configured.palw_public_minimal_gc2 = Some(value);
        let decoded: OverrideParams = serde_json::from_slice(&serde_json::to_vec(&configured).unwrap()).unwrap();
        assert_eq!(decoded.palw_public_minimal_gc2, Some(value));
        for field in ["version", "network", "genesis", "public activation", "base profile", "params", "schedule", "identity"] {
            let mut changed = value;
            let other = Hash64::from_u64_word(987);
            let pin = kaspa_hashes::Hash::from_bytes([0xcf; 32]);
            match field {
                "version" => changed.common.version += 1,
                "network" => {
                    changed.common.network = other;
                    changed.common.profile.network = other;
                }
                "genesis" => changed.common.genesis = other,
                "public activation" => changed.prior_public_activation_id = other,
                "base profile" => changed.common.base_profile_id = other,
                "params" => changed.common.prior_params_id = pin,
                "schedule" => changed.common.prior_schedule_id = pin,
                "identity" => changed.common.prior_identity_id = pin,
                _ => unreachable!(),
            }
            assert!(changed.validate_against_params(&prior).is_err(), "{field}");
        }
        let isolated = super::super::profile::fixture_minimal_profile(Hash64::from_u64_word(41));
        assert!(isolated.with_public_minimal_activation(value).is_err());
    }

    #[test]
    fn prospective_fence_and_id_preserve_the_old_profile() {
        let (public, value) = fixture();
        let base = super::super::profile::Gc2Profile::from_public_activation(public).unwrap();
        let mut params = palw_t12_shipped_params();
        params.palw_public_gc2 = Some(base);
        let ids = (params.consensus_params_id(), params.consensus_schedule_id(), params.consensus_identity_id());
        let successor = base.with_public_minimal_activation(value).unwrap();
        assert_eq!(successor.id(), base.id());
        assert_eq!(successor.with_public_minimal_activation(value).unwrap(), successor);
        let mut replacement = value;
        replacement.common.activation_daa += 1;
        replacement.validate_for_public(&public).unwrap();
        assert!(successor.with_public_minimal_activation(replacement).is_err());
        assert_eq!(successor.public_minimal_activation_at(value.activation_daa - 1), None);
        assert_eq!(successor.public_minimal_activation_at(value.activation_daa), Some(value));
        params.palw_public_gc2 = Some(successor);
        assert_ne!(params.consensus_params_id(), ids.0);
        assert_ne!(params.consensus_schedule_id(), ids.1);
        assert_eq!(params.consensus_identity_id(), ids.2);
        assert!(crate::fork_id_v1::fork_id_gate_fences_v1(&params).contains(&value.activation_daa));
        assert_eq!(params.public_minimal_predecessor().unwrap().consensus_params_id(), ids.0);
    }

    #[test]
    fn unconfigured_presets_offer_no_public_minimal_contract() {
        use crate::config::params::*;
        let presets: &[fn() -> Params] = &[
            || MAINNET_PARAMS,
            || TESTNET_PARAMS,
            || TESTNET11_PARAMS,
            || DEVNET_PARAMS,
            || SIMNET_PARAMS,
            mainnet_shipped_params,
            devnet_shipped_params,
            palw_rc_base_params,
            palw_rc_shipped_params,
            palw_t12_base_params,
            palw_t12_shipped_params,
            palw_t12_pre_model_panel_one_params_v1,
            palw_t12_launch_params_v1,
            palw_t12_release_v1_params,
            palw_t12_release_v2_params,
            palw_t12_release_v3_params,
            palw_t12_release_v4_params,
            palw_t12_release_v5_params,
            palw_t12_release_v6_params,
        ];
        for preset in presets {
            let params = preset();
            assert!(params.palw_public_gc2.and_then(|p| p.public_minimal_activation()).is_none());
            assert!(OverrideParams::from(params).palw_public_minimal_gc2.is_none());
        }
    }

    #[test]
    fn ordinary_configuration_never_creates_missing_native_cycle_or_i17() {
        let (public, value) = fixture();
        let mut params = palw_t12_shipped_params();
        assert!(params.install_public_minimal_activation(value).is_err());
        let (prior, _) = super::super::public_activation::fixture_v2();
        params = prior.clone();
        params.install_public_gc2_profile(public, prior).unwrap();
        let before = (params.consensus_params_id(), params.consensus_schedule_id(), params.consensus_identity_id());
        assert!(params.install_public_minimal_activation(value).is_err());
        assert_eq!(before, (params.consensus_params_id(), params.consensus_schedule_id(), params.consensus_identity_id()));
        assert!(params.public_minimal_predecessor().is_none());
        let mut overrides = OverrideParams::from(params.clone());
        assert!(overrides.palw_public_minimal_gc2.is_none());
        overrides.palw_public_minimal_gc2 = Some(value);
        assert!(params.override_params(overrides).is_err());
    }
}
