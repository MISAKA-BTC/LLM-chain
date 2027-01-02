//! Explicit prospective capacity on an existing isolated P2 profile.
//! The base manifest and every previously signed contract retain their bytes.
//! Values are adoption inputs; this module supplies no activation or capacity defaults.
use super::{commitment, profile::IsolatedGc2Manifest, public_activation::PublicServiceRulesV1};
use crate::{Hash64, config::params::Params, palw_state_v2::PalwChainStateV2};
use borsh::{BorshDeserialize, BorshSerialize};
use std::{io, path::Path};

pub const MAGIC: &[u8; 8] = b"MSKGC2Q1";
pub const VERSION: u16 = 1;
pub const SCHEDULE_RULES_VERSION: u64 = 2;
pub const MAX_BYTES: usize = 2_048;
const DOMAIN: &[u8] = b"MISAKA/isolated/GC2/prospective-capacity/v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapacityAnchorV1 {
    pub block: Hash64,
    pub daa_score: u64,
    pub blue_score: u64,
    pub palw_state: Hash64,
}

/// The first activated block must extend this exact audited parent. No
/// historical signature is retroactively moved into the new service scope.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct IsolatedCapacityV1 {
    pub version: u16,
    pub network: Hash64,
    pub genesis: Hash64,
    pub base_profile_id: Hash64,
    pub activation_daa: u64,
    pub adoption_anchor: CapacityAnchorV1,
    pub prior_params_id: kaspa_hashes::Hash,
    pub prior_schedule_id: kaspa_hashes::Hash,
    pub rules: PublicServiceRulesV1,
    pub period: u8,
    pub width: u64,
    pub funding_policy_id: Hash64,
}

fn invalid(why: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("invalid isolated prospective capacity: {why}"))
}

impl IsolatedCapacityV1 {
    pub fn validate(&self) -> io::Result<()> {
        let r = &self.rules;
        let s = &r.shared;
        let old = super::shared_court_schedule::SHARED_SUPPLY;
        if self.version != VERSION
            || r.version != VERSION
            || r.default_rules_version != SCHEDULE_RULES_VERSION
            || [
                self.network,
                self.genesis,
                self.base_profile_id,
                self.adoption_anchor.block,
                self.adoption_anchor.palw_state,
                self.funding_policy_id,
                r.first_assignment,
                r.predecessor_assignment,
            ]
            .contains(&Hash64::default())
            || self.prior_params_id == kaspa_hashes::Hash::default()
            || self.prior_schedule_id == kaspa_hashes::Hash::default()
            || r.first_assignment == r.predecessor_assignment
            || r.predecessor_generation == 0
            || r.predecessor_generation == u64::MAX
            || self.activation_daa == u64::MAX
            || self.adoption_anchor.daa_score >= self.activation_daa
            || self.adoption_anchor.blue_score == u64::MAX
            || r.court.from_daa != self.activation_daa
            || !r.court.valid()
        {
            return Err(invalid("version, identity, boundary or Court policy"));
        }
        // A multiple of the existing period permits exact refinement of every
        // old phase; it does not move an old phase or change its service clock.
        if !(super::shared_court_schedule::PERIOD * 2..=16).contains(&self.period)
            || !self.period.is_multiple_of(super::shared_court_schedule::PERIOD)
            || self.width != super::shared_court_schedule::UNIT_WIDTH
            || u64::from(self.period).checked_mul(self.width).and_then(|n| n.checked_add(1)) != Some(r.court.daa_per_service_unit)
            || self.width.checked_mul(u64::from(self.period)).is_none_or(|span| r.court.inclusion < span)
            || s.positions != old.positions
            || s.total != old.total
            || s.ordinary != old.ordinary
            || s.io_available != old.io_available
            || s.transport_available != old.transport_available
            || s.retained_bytes != r.court.network_stock_bytes
            || s.retained_bytes < old.retained_bytes
            || s.retained_bytes == u64::MAX
            || self.funding_policy_id == super::shared_court_schedule::predecessor_id()
            || self.funding_policy_id == super::shared_court_schedule::policy_id()
            || r.court.hard.checked_add(65).is_none_or(|n| n > r.court.material.min(r.court.liability))
        {
            return Err(invalid("shared supply, phase refinement or new retention horizon"));
        }
        Ok(())
    }

    pub fn validate_for_profile(&self, manifest: &IsolatedGc2Manifest) -> io::Result<()> {
        self.validate()?;
        manifest.validate().map_err(|e| invalid(format!("{e:?}")))?;
        if manifest.version != 2
            || manifest.genesis != self.genesis
            || manifest.network != self.network
            || manifest.contract_id().map_err(|e| invalid(format!("{e:?}")))? != self.base_profile_id
            || manifest.genesis == crate::config::genesis::PALW_T12_GENESIS.hash
            || self.adoption_anchor.daa_score < manifest.activation_daa
            || self.activation_daa >= manifest.dealer.enroll_until_daa
        {
            return Err(invalid("base profile, network or original dealer lifetime"));
        }
        Ok(())
    }

    /// Validate the exact pre-capacity configuration. Only this descriptor is
    /// added; target, confirmation thresholds, fees, raw service and old clocks
    /// continue to be committed by these predecessor fingerprints.
    pub fn validate_against_params(&self, base: &Params) -> Result<(), String> {
        let profile = base.isolated_gc2_profile().ok_or("capacity requires an installed base P2 profile")?;
        self.validate_for_profile(profile.manifest()).map_err(|e| e.to_string())?;
        if !base.is_paid_devnet()
            || profile.public_activation().is_some()
            || profile.capacity().is_some()
            || base.genesis.hash != self.genesis
            || base.consensus_params_id() != self.prior_params_id
            || base.consensus_schedule_id() != self.prior_schedule_id
            || base.mergeset_size_limit_history().upper_bound() != self.width
            || self.activation_daa - self.adoption_anchor.daa_score > self.width
            || !super::court_schedule::active(profile, self.adoption_anchor.daa_score)
            || self.rules.shared.total[2..=4].iter().any(|v| *v > base.max_block_mass)
        {
            return Err("capacity differs from its exact isolated predecessor or activation parent".into());
        }
        let old = super::court_schedule::revised_for_profile(
            profile,
            base.palw_winner_court_clock.ok_or("capacity predecessor lacks Court policy")?,
        )
        .map_err(str::to_owned)?;
        let new = self.rules.court;
        let same = (new.notice, new.evidence_bytes, new.source_body_bytes, new.max_position_tiles)
            == (old.notice, old.evidence_bytes, old.source_body_bytes, old.max_position_tiles);
        let stages_cover = [(new.data, old.data), (new.filing, old.filing), (new.adjudication, old.adjudication)]
            .into_iter()
            .all(|(next, prior)| next >= prior && next / new.daa_per_service_unit >= prior / old.daa_per_service_unit);
        if !same
            || !stages_cover
            || new.inclusion < old.inclusion
            || new.inclusion < u64::from(self.period) * self.width
            || new.reexecution < old.reexecution
            || new.replay_units_per_daa > old.replay_units_per_daa
            || u128::from(new.reexecution) * u128::from(new.replay_units_per_daa)
                < u128::from(old.reexecution) * u128::from(old.replay_units_per_daa)
            || new.hard < old.hard
            || new.material < old.material
            || new.liability < old.liability
            || new.unallocated_service_daa() < old.unallocated_service_daa()
        {
            return Err("capacity reduces an original service budget or changes protected Court terms".into());
        }
        Ok(())
    }

    pub fn id(&self) -> io::Result<Hash64> {
        self.validate()?;
        commitment(DOMAIN, self).map_err(|e| invalid(format!("{e:?}")))
    }

    pub fn to_bytes(&self) -> io::Result<Vec<u8>> {
        self.validate()?;
        let mut bytes = MAGIC.to_vec();
        bytes.extend(borsh::to_vec(self)?);
        if bytes.len() > MAX_BYTES {
            return Err(invalid("descriptor exceeds its bound"));
        }
        Ok(bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() > MAX_BYTES || !bytes.starts_with(MAGIC) {
            return Err(invalid("wrong framing or excessive descriptor"));
        }
        let value: Self = borsh::from_slice(&bytes[MAGIC.len()..])?;
        value.validate()?;
        Ok(value)
    }

    pub fn load_pinned(path: &Path, sha256: &str) -> Result<Self, String> {
        let bytes = crate::config::gc2_input::read_pinned_bytes(path, sha256, MAX_BYTES)?;
        Self::from_bytes(&bytes).map_err(|e| e.to_string())
    }

    /// Native activation is tied to one exact parent and its real unsigned ROLE
    /// selection. Loading a JSON file or observing a later DAA grants no scope.
    pub fn check_adoption_parent(&self, state: &PalwChainStateV2) -> io::Result<()> {
        self.validate()?;
        let at = state.last_point().ok_or_else(|| invalid("missing adoption parent"))?;
        if (at.block, at.daa_score, at.blue_score, state.state_root())
            != (
                self.adoption_anchor.block,
                self.adoption_anchor.daa_score,
                self.adoption_anchor.blue_score,
                self.adoption_anchor.palw_state,
            )
            || state.gc2_capacity()?.is_some()
        {
            return Err(invalid("selected activation parent differs from audited commitment"));
        }
        let manifest = state.gc2_protocol_manifest()?.ok_or_else(|| invalid("missing base profile row"))?;
        self.validate_for_profile(&manifest)?;
        let round = state.tb1_current_common_handover()?.ok_or_else(|| invalid("missing predecessor cohort"))?;
        let prior = state.tb1_common_handover(round)?.ok_or_else(|| invalid("missing predecessor contract"))?;
        let freeze = state.tb1_common_role_freeze(round)?.ok_or_else(|| invalid("missing ROLE freeze"))?;
        let selected = state.tb1_common_role_assignment(round)?.ok_or_else(|| invalid("missing ROLE selection"))?;
        if prior.assignment != self.rules.predecessor_assignment
            || prior.epoch_number != self.rules.predecessor_generation
            || prior.round() != round
            || freeze.round != round
            || selected.round != round
            || selected.freeze != self.rules.first_assignment
            || freeze.id() != self.rules.first_assignment
            || !state.tb1_successor_is_unsigned(self.rules.first_assignment)?
        {
            return Err(invalid("first capacity successor is not the original unsigned ROLE selection"));
        }
        Ok(())
    }

    pub fn view(&self) -> io::Result<serde_json::Value> {
        Ok(serde_json::json!({
            "version": self.version, "capacityId": self.id()?, "network": self.network,
            "genesis": self.genesis, "protocolProfile": self.base_profile_id,
            "activationDaa": self.activation_daa, "adoptionParent": self.adoption_anchor.block,
            "adoptionParentDaa": self.adoption_anchor.daa_score, "adoptionParentBlue": self.adoption_anchor.blue_score,
            "adoptionParentState": self.adoption_anchor.palw_state,
            "adoptionParentStateDomain": "PalwChainStateV2::state_root",
            "priorParamsId": self.prior_params_id, "priorScheduleId": self.prior_schedule_id,
            "firstAssignment": self.rules.first_assignment, "predecessorAssignment": self.rules.predecessor_assignment,
            "predecessorGeneration": self.rules.predecessor_generation, "rulesVersion": self.rules.default_rules_version,
            "period": self.period, "width": self.width, "capacityPolicy": self.funding_policy_id,
            "court": self.rules.court, "retainedBytes": self.rules.shared.retained_bytes,
            "total": self.rules.shared.total, "ordinary": self.rules.shared.ordinary,
            "canonicalHex": faster_hex::hex_string(&self.to_bytes()?),
            "scope": "explicit isolated prospective capacity; base profile and signed prior contracts unchanged"
        }))
    }
}

impl serde::Serialize for IsolatedCapacityV1 {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&faster_hex::hex_string(&self.to_bytes().map_err(serde::ser::Error::custom)?))
    }
}
impl<'de> serde::Deserialize<'de> for IsolatedCapacityV1 {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = <String as serde::Deserialize>::deserialize(deserializer)?;
        if value.len() > 2 * MAX_BYTES || value.len() % 2 != 0 {
            return Err(serde::de::Error::custom("isolated capacity hex exceeds its bound"));
        }
        let mut bytes = vec![0; value.len() / 2];
        faster_hex::hex_decode(value.as_bytes(), &mut bytes).map_err(serde::de::Error::custom)?;
        Self::from_bytes(&bytes).map_err(serde::de::Error::custom)
    }
}

/// Read-only preparation from the native poststate consumed by the next
/// candidate. A header's committed selected-parent prestate cannot be relabelled
/// as this current point. This result is never a replacement for the fold.
pub fn review_adoption_parent_v1(
    state: &PalwChainStateV2,
    expected_parent: Hash64,
    next_candidate_daa: u64,
    candidate: Option<&IsolatedCapacityV1>,
) -> io::Result<serde_json::Value> {
    let at = state
        .last_point()
        .filter(|at| at.block == expected_parent && expected_parent != Hash64::default())
        .ok_or_else(|| invalid("review state is not the requested actual selected parent"))?;
    if state.gc2_capacity()?.is_some() || state.gc2_public_activation()?.is_some() {
        return Err(invalid("review requires the unextended isolated P2 state"));
    }
    let manifest = state.gc2_protocol_manifest()?.ok_or_else(|| invalid("missing base profile row"))?;
    manifest.validate().map_err(|e| invalid(format!("{e:?}")))?;
    if manifest.version != 2 || manifest.genesis == crate::config::genesis::PALW_T12_GENESIS.hash {
        return Err(invalid("review is outside isolated P2"));
    }
    let round = state.tb1_current_common_handover()?.ok_or_else(|| invalid("missing predecessor cohort"))?;
    let prior = state.tb1_common_handover(round)?.ok_or_else(|| invalid("missing predecessor contract"))?;
    let freeze = state.tb1_common_role_freeze(round)?.ok_or_else(|| invalid("missing current ROLE freeze"))?;
    let selected = state.tb1_common_role_assignment(round)?.ok_or_else(|| invalid("missing current ROLE selection"))?;
    if prior.round() != round || freeze.round != round || selected.round != round || selected.freeze != freeze.id() {
        return Err(invalid("review ROLE selection differs from its predecessor and freeze"));
    }
    let unsigned = state.tb1_successor_is_unsigned(selected.freeze)?;
    let width = super::shared_court_schedule::UNIT_WIDTH;
    let within_window = next_candidate_daa.checked_sub(at.daa_score).is_some_and(|gap| (1..=width).contains(&gap))
        && next_candidate_daa < manifest.dealer.enroll_until_daa;
    let mut checked_id = None;
    if let Some(capacity) = candidate {
        if !within_window || capacity.activation_daa != next_candidate_daa {
            return Err(invalid("activation must equal the actual next candidate DAA within the original adoption window"));
        }
        // The same native predicate is used by fold_capacity. This reviewer
        // neither substitutes its own unsigned rule nor changes any state.
        capacity.check_adoption_parent(state)?;
        checked_id = Some(capacity.id()?);
    }
    Ok(serde_json::json!({
        "sourceStateDomain": "PalwChainStateV2::state_root",
        "sourceKind": "actual-selected-parent-poststate-for-next-candidate",
        "adoptionAnchor": {
            "block": at.block, "daaScore": at.daa_score, "blueScore": at.blue_score,
            "palwState": state.state_root()
        },
        "baseProtocolProfile": manifest.contract_id().map_err(|e| invalid(format!("{e:?}")))?,
        "predecessorAssignment": prior.assignment,
        "predecessorGeneration": prior.epoch_number,
        "predecessorRound": round,
        "roleFreezeBlock": freeze.block,
        "roleSelectionBlock": selected.block,
        "firstAssignment": selected.freeze,
        "successorUnsigned": unsigned,
        "nextCandidateDaa": next_candidate_daa,
        "activationWithinNativeWindow": within_window,
        "nativeAdoptionParentChecked": checked_id.is_some(),
        "checkedCapacityId": checked_id,
        "permissionToActivate": false
    }))
}

crate::palw_native_resource_v1::native_struct!(CapacityAnchorV1; block, daa_score, blue_score, palw_state);
crate::palw_native_resource_v1::native_struct!(IsolatedCapacityV1; version, network, genesis, base_profile_id,
    activation_daa, adoption_anchor, prior_params_id, prior_schedule_id, rules, period, width, funding_policy_id);

#[cfg(test)]
pub(crate) fn fixture() -> (super::profile::Gc2Profile, IsolatedCapacityV1) {
    let profile = super::profile::fixture_profile_p2(Hash64::from_u64_word(41));
    let mut shared = super::shared_court_schedule::SHARED_SUPPLY;
    shared.retained_bytes = 1 << 30;
    let capacity = IsolatedCapacityV1 {
        version: VERSION,
        network: profile.manifest().network,
        genesis: profile.manifest().genesis,
        base_profile_id: profile.id(),
        activation_daa: 101,
        adoption_anchor: CapacityAnchorV1 {
            block: Hash64::from_u64_word(50),
            daa_score: 100,
            blue_score: 100,
            palw_state: Hash64::from_u64_word(51),
        },
        prior_params_id: kaspa_hashes::Hash::from_bytes([1; 32]),
        prior_schedule_id: kaspa_hashes::Hash::from_bytes([2; 32]),
        rules: PublicServiceRulesV1 {
            version: VERSION,
            first_assignment: Hash64::from_u64_word(53),
            predecessor_assignment: Hash64::from_u64_word(52),
            predecessor_generation: 5,
            default_rules_version: SCHEDULE_RULES_VERSION,
            court: crate::palw_tb1::winner_clock::Policy {
                from_daa: 101,
                notice: 320,
                hard: 336_354,
                material: 336_476,
                liability: 336_476,
                data: 278_478,
                reexecution: 10_240,
                filing: 46_494,
                adjudication: 486,
                inclusion: 80,
                daa_per_service_unit: 81,
                replay_units_per_daa: 1_716_734_575,
                network_stock_bytes: shared.retained_bytes,
                evidence_bytes: 9_939_228,
                source_body_bytes: 500_000,
                max_position_tiles: 20_800,
            },
            shared,
        },
        period: 8,
        width: 10,
        funding_policy_id: Hash64::from_u64_word(54),
    };
    (profile, capacity)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_has_exact_framing_and_rejects_changed_protected_axes() {
        let (_, value) = fixture();
        value.validate().unwrap();
        let raw = value.to_bytes().unwrap();
        assert_eq!(IsolatedCapacityV1::from_bytes(&raw).unwrap(), value);
        assert_eq!(serde_json::from_slice::<IsolatedCapacityV1>(&serde_json::to_vec(&value).unwrap()).unwrap(), value);
        assert!(IsolatedCapacityV1::from_bytes(&raw[..raw.len() - 1]).is_err());
        let mut trailing = raw.clone();
        trailing.push(0);
        assert!(IsolatedCapacityV1::from_bytes(&trailing).is_err());
        for axis in 0..6 {
            let mut changed = value;
            changed.rules.shared.total[axis] += 1;
            assert!(changed.validate().is_err());
            let mut changed = value;
            changed.rules.shared.ordinary[axis] += 1;
            assert!(changed.validate().is_err());
        }
        let mut bad = value;
        bad.activation_daa = bad.adoption_anchor.daa_score;
        assert!(bad.validate().is_err());
        let mut bad = value;
        bad.period = 6;
        assert!(bad.validate().is_err());
        let mut bad = value;
        bad.period = 4;
        bad.rules.court.daa_per_service_unit = 41;
        assert!(bad.validate().is_err());
        let mut bad = value;
        bad.rules.court.daa_per_service_unit = 41;
        assert!(bad.validate().is_err());
        let mut bad = value;
        bad.rules.court.inclusion = 79;
        assert!(bad.validate().is_err());
        let mut bad = value;
        bad.rules.court.material = bad.rules.court.hard + 64;
        assert!(bad.validate().is_err());
    }

    #[test]
    fn sixteen_phase_follow_on_contract_keeps_the_original_replay_budget() {
        let (_, mut capacity) = fixture();
        let previous = capacity.rules.court;
        capacity.period = 16;
        capacity.rules.court = crate::palw_tb1::winner_clock::Policy {
            data: 553_518,
            reexecution: 32_768,
            filing: 92_414,
            adjudication: 966,
            inclusion: 160,
            daa_per_service_unit: 161,
            replay_units_per_daa: 536_479_555,
            hard: 680_402,
            material: 680_524,
            liability: 680_524,
            ..previous
        };
        capacity.validate().unwrap();
        let next = capacity.rules.court;
        assert_eq!(next.unallocated_service_daa(), previous.unallocated_service_daa());
        assert!(
            u128::from(next.reexecution) * u128::from(next.replay_units_per_daa)
                >= u128::from(previous.reexecution) * u128::from(previous.replay_units_per_daa)
        );
        assert_eq!(next.network_stock_bytes, previous.network_stock_bytes);
        let decoded = IsolatedCapacityV1::from_bytes(&capacity.to_bytes().unwrap()).unwrap();
        assert_eq!(decoded, capacity);
    }

    #[test]
    fn capacity_identity_does_not_change_base_manifest_and_requires_real_parent() {
        let (profile, value) = fixture();
        let configured = profile.with_capacity(value).unwrap();
        assert_eq!(configured.id(), profile.id());
        assert_eq!(configured.dealer_id(), profile.dealer_id());
        assert_eq!(configured.manifest().to_bytes().unwrap(), profile.manifest().to_bytes().unwrap());
        assert_eq!(configured.capacity_at(value.activation_daa - 1), None);
        assert_eq!(configured.capacity_at(value.activation_daa), Some(value));
        assert_eq!(configured.without_capacity(), profile);
        assert!(value.check_adoption_parent(&PalwChainStateV2::genesis()).is_err());
        let mut different = value;
        different.rules.first_assignment = Hash64::from_u64_word(99);
        assert_ne!(value.id().unwrap(), different.id().unwrap());
    }
    #[test]
    fn shipped_profiles_and_ordinary_config_never_implicitly_adopt_capacity() {
        use crate::config::params::{OverrideParams, palw_t12_shipped_params};
        let (_, capacity) = fixture();
        let mut params = palw_t12_shipped_params();
        assert_eq!(OverrideParams::from(params.clone()).palw_gc2_capacity, None);
        assert_eq!(serde_json::from_str::<OverrideParams>("{}").unwrap().palw_gc2_capacity, None);
        assert!(params.install_gc2_capacity(capacity).is_err());
        let mut overrides = OverrideParams::from(params.clone());
        overrides.palw_gc2_capacity = Some(capacity);
        let raw = serde_json::to_vec(&overrides).unwrap();
        assert_eq!(serde_json::from_slice::<OverrideParams>(&raw).unwrap().palw_gc2_capacity, Some(capacity));
        assert!(params.override_params(overrides).is_err());
    }

    #[cfg(feature = "private-integration-config")]
    #[test]
    fn explicit_capacity_is_a_schedule_fence_and_preserves_the_prior_identity() {
        use crate::config::params::{DEVNET_PARAMS, OverrideParams};
        let (profile, capacity) = fixture();
        // This tests only fingerprint framing, using a synthetic capability.
        // Installation validation and native adoption have independent checks.
        let mut prior = DEVNET_PARAMS;
        prior.isolated_gc2 = Some(profile);
        let mut current = prior.clone();
        current.isolated_gc2 = Some(profile.with_capacity(capacity).unwrap());
        assert_eq!(current.consensus_identity_id(), prior.consensus_identity_id());
        assert_ne!(current.consensus_schedule_id(), prior.consensus_schedule_id());
        assert_ne!(current.consensus_params_id(), prior.consensus_params_id());
        assert_eq!(OverrideParams::from(current.clone()).palw_gc2_capacity, Some(capacity));
        assert!(current.palw_fences_v1().iter().any(|(name, at)| *name == "palw_gc2_capacity_v1"
            && *at == Some(crate::config::params::ForkActivation::new(capacity.activation_daa))));
        let mut changed = capacity;
        changed.rules.first_assignment = Hash64::from_u64_word(98);
        let mut other = prior.clone();
        other.isolated_gc2 = Some(profile.with_capacity(changed).unwrap());
        assert_ne!(current.consensus_schedule_id(), other.consensus_schedule_id());
        assert_ne!(current.consensus_params_id(), other.consensus_params_id());
    }
}
