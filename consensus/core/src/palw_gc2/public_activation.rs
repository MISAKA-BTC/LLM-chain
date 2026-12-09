//! Explicit public testnet-12 adoption of the existing P2, KEY06 and PLAN6
//! contracts. This module supplies no deployment height, cohort or capacity.
//! The configured capability and its reversible native row use identical bytes.
use super::{
    commitment,
    profile::{Gc2Profile, IsolatedGc2Manifest, ProfileError},
};
use crate::{
    Hash64,
    config::{genesis::PALW_T12_GENESIS, params::Params},
    network::{NetworkId, NetworkType},
    palw_state_v2::{PalwChainStateV2, gc2_shared_calendar::SharedSupply},
    palw_tb1::winner_clock::Policy as CourtPolicy,
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

pub const MAGIC: &[u8; 8] = b"MSKT12G1";
pub const VERSION: u16 = 1;
pub const MAX_BYTES: usize = 4096;
const DOMAIN: &[u8] = b"MISAKA/testnet-12/TB1-GC2/public-activation/v1";

/// The first assignment and predecessor are selected, still unsigned native
/// facts. Subsequent assignments inherit KEY06 through their retained parent.
/// Court and shared supply are explicit adoption inputs, not isolated defaults.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct PublicServiceRulesV1 {
    pub version: u16,
    pub first_assignment: Hash64,
    pub predecessor_assignment: Hash64,
    pub predecessor_generation: u64,
    pub default_rules_version: u64,
    pub court: CourtPolicy,
    pub shared: SharedSupply,
}

/// Raw P2 manifest framing and IDs remain compatible with retained Originals.
/// The additional activation digest binds the public schedule and its first
/// cohort, and is committed by Params, native state and KEY06 consent.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct PublicActivationV1 {
    pub version: u16,
    pub manifest: IsolatedGc2Manifest,
    pub rules: PublicServiceRulesV1,
}

fn invalid(why: impl std::fmt::Debug) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("invalid public T12 GC2 activation: {why:?}"))
}

impl PublicActivationV1 {
    pub fn validate(&self) -> Result<(), ProfileError> {
        self.manifest.validate()?;
        let r = &self.rules;
        let s = &r.shared;
        if self.version != VERSION || r.version != VERSION || self.manifest.version != 2
            || r.default_rules_version != crate::palw_tb1::split_contract::default_schedule::RULES_VERSION
        {
            return Err(ProfileError::Version);
        }
        if self.manifest.genesis != PALW_T12_GENESIS.hash
            || self.manifest.network != crate::palw_attempt_v2::palw_network_domain_v2_for(
                NetworkId::with_suffix(NetworkType::Testnet, 12).to_string().as_bytes(), Some(PALW_T12_GENESIS.hash))
        {
            return Err(ProfileError::Network);
        }
        if r.first_assignment == Hash64::default() || r.predecessor_assignment == Hash64::default()
            || r.first_assignment == r.predecessor_assignment || r.predecessor_generation == 0
            || r.predecessor_generation == u64::MAX
        {
            return Err(ProfileError::Bootstrap);
        }
        if self.manifest.dealer.from_daa != self.manifest.activation_daa
            || r.court.from_daa != self.manifest.activation_daa
            || self.manifest.maturity.is_some_and(|x| x.from_daa < self.manifest.activation_daa)
            || self.manifest.forfeiture.is_some_and(|x| x.from_daa < self.manifest.activation_daa)
        {
            return Err(ProfileError::Boundary);
        }
        let minimum_positions: u32 = crate::palw_tb1::stage_capacity::gc2_dealer_carrier_minima()
            .into_iter().map(|(units, _, _)| u32::from(units)).sum();
        if !r.court.valid()
            || s.positions == 0 || u32::from(s.positions) < minimum_positions
            || s.positions > super::shared_court_schedule::UNIT_LIMIT
            || s.total[0] != 1 || s.ordinary[0] != 0
            || s.total.iter().any(|v| *v == 0 || *v == u64::MAX)
            || s.ordinary[1..].iter().any(|v| *v == 0 || *v == u64::MAX)
            || s.ordinary.iter().zip(s.total).any(|(ordinary, total)| *ordinary >= total)
            || [s.retained_bytes, s.io_available, s.transport_available].iter().any(|v| *v == 0 || *v == u64::MAX)
            || s.retained_bytes != r.court.network_stock_bytes
            || s.total[1] > s.total[3] / crate::constants::TRANSIENT_BYTE_TO_MASS_FACTOR
            || s.ordinary[1] > s.ordinary[3] / crate::constants::TRANSIENT_BYTE_TO_MASS_FACTOR
        {
            return Err(ProfileError::Limits);
        }
        Ok(())
    }

    /// The caller supplies the exact audited predecessor Params, with this
    /// prospective capability removed. Never infer a different predecessor
    /// by silently clearing unrelated future schedules or trying fallback IDs.
    pub fn validate_against_base(&self, base: &Params) -> Result<(), ProfileError> {
        self.validate()?;
        if base.net != NetworkId::with_suffix(NetworkType::Testnet, 12)
            || base.genesis.hash != self.manifest.genesis || base.is_paid_devnet()
        {
            return Err(ProfileError::Network);
        }
        if base.isolated_gc2_profile().is_some()
            || base.consensus_identity_id() != self.manifest.bootstrap.legacy_identity
            || base.consensus_schedule_id() != self.manifest.bootstrap.legacy_schedule
        {
            return Err(ProfileError::LegacyRules);
        }
        let at = self.manifest.activation_daa;
        let old = base.palw_winner_court_clock.ok_or(ProfileError::Limits)?;
        let new = self.rules.court;
        let extra = new.reexecution.checked_sub(old.reexecution).ok_or(ProfileError::Limits)?;
        let hard = old.hard.checked_add(extra).ok_or(ProfileError::Limits)?;
        let expected = CourtPolicy { from_daa: at, hard, reexecution: new.reexecution,
            replay_units_per_daa: new.replay_units_per_daa, network_stock_bytes: new.network_stock_bytes, ..old };
        if !old.valid() || old.from_daa > self.manifest.bootstrap.daa_score || expected != new
            || u128::from(new.reexecution) * u128::from(new.replay_units_per_daa)
                < u128::from(old.reexecution) * u128::from(old.replay_units_per_daa)
            || new.hard.checked_add(64).and_then(|n| n.checked_add(1))
                .is_none_or(|n| n > old.material.min(old.liability))
        {
            return Err(ProfileError::Limits);
        }
        Ok(())
    }

    /// Validate the prospective configuration separately from its exact
    /// historical preimage. It must retain the old Court policy for old contracts.
    pub fn validate_current(&self, current: &Params) -> Result<(), ProfileError> {
        self.validate()?;
        let base = current.public_gc2_predecessor().ok_or(ProfileError::LegacyRules)?;
        self.validate_against_base(base)?;
        let at = self.manifest.activation_daa;
        let schedule_transition = match (base.palw_exec_schedule, current.palw_exec_schedule) {
            (old, new) if old == new => true,
            (None, Some(next)) => next.activation_daa > self.manifest.bootstrap.daa_score
                && current.palw_winner_schedule_policy() == Some(next),
            _ => false,
        };
        // This clone is only an explicit allowlist comparison. The native
        // predecessor remains the exact retained object and is never inferred
        // by clearing prospective fields from the running configuration.
        let mut preserved = current.clone();
        preserved.palw_public_gc2 = None;
        preserved.palw_public_gc2_predecessor = None;
        preserved.palw_exec_schedule = base.palw_exec_schedule;
        if !schedule_transition
            || current.consensus_identity_id() != base.consensus_identity_id()
            || preserved.consensus_params_id() != base.consensus_params_id()
            || preserved.consensus_schedule_id() != base.consensus_schedule_id()
        {
            return Err(ProfileError::LegacyRules);
        }
        if current.net != base.net || current.genesis.hash != base.genesis.hash || current.is_paid_devnet()
            || current.palw_winner_court_clock != base.palw_winner_court_clock
            || !current.palw_tb1_common_roles_active_at(at) || !current.palw_common_recovery_active_at(at)
            || current.palw_tb1_stage_capacity_policy().is_none()
            || current.mergeset_size_limit_history().upper_bound() != super::shared_court_schedule::UNIT_WIDTH
            || self.rules.shared.total[2..=4].iter().any(|value| *value > current.max_block_mass)
        {
            return Err(ProfileError::Limits);
        }
        Ok(())
    }

    pub fn adopt(&self, base: &Params) -> Result<Gc2Profile, ProfileError> {
        self.validate_against_base(base)?;
        Gc2Profile::from_public_activation(*self)
    }

    pub fn id(&self) -> Result<Hash64, ProfileError> {
        self.validate()?;
        Ok(commitment(DOMAIN, self)?)
    }

    pub fn to_bytes(&self) -> io::Result<Vec<u8>> {
        self.validate().map_err(invalid)?;
        let mut bytes = MAGIC.to_vec();
        bytes.extend(borsh::to_vec(self)?);
        if bytes.len() > MAX_BYTES { return Err(invalid("activation exceeds its wire bound")); }
        Ok(bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() > MAX_BYTES || !bytes.starts_with(MAGIC) {
            return Err(invalid("wrong framing or excessive activation bytes"));
        }
        let value: Self = borsh::from_slice(&bytes[MAGIC.len()..])?;
        value.validate().map_err(invalid)?;
        Ok(value)
    }

    /// This is an audit of executed native state, never an authorization from a
    /// user-supplied report. The normal four-DB bootstrap owner calls it.
    pub fn check_bootstrap_state(&self, state: &PalwChainStateV2) -> io::Result<()> {
        self.validate().map_err(invalid)?;
        let expected = self.manifest.bootstrap;
        if state.last_point().is_none_or(|p|
            (p.block, p.daa_score, p.blue_score) != (expected.block, expected.daa_score, expected.blue_score))
            || state.gc2_protocol_manifest()?.is_some()
        {
            return Err(invalid("bootstrap point or predecessor protocol differs"));
        }
        let round = state.tb1_current_common_handover()?.ok_or_else(|| invalid("missing predecessor cohort"))?;
        let parent = state.tb1_common_handover(round)?.ok_or_else(|| invalid("missing predecessor opening"))?;
        let freeze = state.tb1_common_role_freeze(round)?.ok_or_else(|| invalid("missing selected ROLE freeze"))?;
        let selected = state.tb1_common_role_assignment(round)?.ok_or_else(|| invalid("missing selected ROLE result"))?;
        if parent.assignment != self.rules.predecessor_assignment
            || parent.epoch_number != self.rules.predecessor_generation
            || parent.round() != round || freeze.round != round || selected.round != round
            || selected.freeze != self.rules.first_assignment || freeze.id() != self.rules.first_assignment
            || !state.tb1_successor_is_unsigned(self.rules.first_assignment)?
        {
            return Err(invalid("first public successor is not the audited unsigned selection"));
        }
        Ok(())
    }

    pub fn view(&self) -> io::Result<serde_json::Value> {
        let bytes = self.to_bytes()?;
        Ok(serde_json::json!({
            "version": self.version,
            "activationId": self.id().map_err(invalid)?,
            "protocolProfile": self.manifest.contract_id().map_err(invalid)?,
            "network": self.manifest.network, "genesis": self.manifest.genesis,
            "activationDaa": self.manifest.activation_daa,
            "historyAnchor": self.manifest.bootstrap.block,
            "firstAssignment": self.rules.first_assignment,
            "predecessorAssignment": self.rules.predecessor_assignment,
            "predecessorGeneration": self.rules.predecessor_generation,
            "defaultRulesVersion": self.rules.default_rules_version,
            "capacityPolicy": self.manifest.dealer.capacity_policy,
            "court": self.rules.court,
            "shared": {
                "positions": self.rules.shared.positions, "total": self.rules.shared.total,
                "ordinary": self.rules.shared.ordinary, "retainedBytes": self.rules.shared.retained_bytes,
                "ioAvailable": self.rules.shared.io_available, "transportAvailable": self.rules.shared.transport_available,
            },
            "canonicalHex": faster_hex::hex_string(&bytes),
            "scope": "public testnet-12 P2/KEY06/PLAN6; explicit activation; original contracts retain their signed terms",
        }))
    }
}

// The existing normal override file carries one typed, bounded canonical value.
// It does not read an ambient file, environment variable or private-node flag.
impl serde::Serialize for PublicActivationV1 {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let bytes = self.to_bytes().map_err(serde::ser::Error::custom)?;
        serializer.serialize_str(&faster_hex::hex_string(&bytes))
    }
}
impl<'de> serde::Deserialize<'de> for PublicActivationV1 {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = <String as serde::Deserialize>::deserialize(deserializer)?;
        if value.len() > 2 * MAX_BYTES || value.len() % 2 != 0 {
            return Err(serde::de::Error::custom("public T12 activation hex exceeds its bound"));
        }
        let mut bytes = vec![0; value.len() / 2];
        faster_hex::hex_decode(value.as_bytes(), &mut bytes).map_err(serde::de::Error::custom)?;
        Self::from_bytes(&bytes).map_err(serde::de::Error::custom)
    }
}

crate::palw_native_resource_v1::native_struct!(CourtPolicy; from_daa, notice, hard, material, liability,
    data, reexecution, filing, adjudication, inclusion, daa_per_service_unit, replay_units_per_daa,
    network_stock_bytes, evidence_bytes, source_body_bytes, max_position_tiles);
crate::palw_native_resource_v1::native_struct!(PublicServiceRulesV1; version, first_assignment,
    predecessor_assignment, predecessor_generation, default_rules_version, court, shared);
crate::palw_native_resource_v1::native_struct!(PublicActivationV1; version, manifest, rules);

/// Synthetic prior configuration and public descriptor for normal-path tests.
/// These identifiers and coordinates cannot audit a real four-node checkpoint.
#[cfg(test)]
pub(crate) fn fixture() -> (Params, PublicActivationV1) {
    use crate::config::params::{OverrideParams, palw_t12_shipped_params};
    let shipped = palw_t12_shipped_params();
    let full = shipped.palw_full_protocol_v1_fence().unwrap().daa_score();
    let cut = full + 10_000;
    let mut duty = crate::config::params::current_protocol_config_tests::funded_court_fixture(cut);
    duty.court_clock.material = 200;
    duty.court_clock.liability = 201;
    duty.model_governance = Some(crate::palw_tb1::mad2_profile::test_profile(cut, full));
    let mut overrides = OverrideParams::from(shipped.clone());
    overrides.palw_common_duty = Some(duty);
    let prior = shipped.override_params(overrides).unwrap();
    let mut manifest = *super::profile::fixture_profile_p2(Hash64::from_u64_word(900)).manifest();
    manifest.genesis = prior.genesis.hash;
    manifest.network = crate::palw_attempt_v2::palw_network_domain_v2_for(prior.net.to_string().as_bytes(), Some(prior.genesis.hash));
    manifest.bootstrap.daa_score = cut + 1_000;
    manifest.bootstrap.blue_score = 2_000;
    manifest.bootstrap.legacy_identity = prior.consensus_identity_id();
    manifest.bootstrap.legacy_schedule = prior.consensus_schedule_id();
    manifest.activation_daa = cut + 2_000;
    manifest.dealer.from_daa = manifest.activation_daa;
    manifest.dealer.enroll_until_daa = manifest.activation_daa + 10_000;
    let mut shared = super::shared_court_schedule::SHARED_SUPPLY;
    shared.retained_bytes = duty.court_clock.network_stock_bytes;
    let activation = PublicActivationV1 { version: VERSION, manifest,
        rules: PublicServiceRulesV1 { version: VERSION, first_assignment: Hash64::from_u64_word(902),
            predecessor_assignment: Hash64::from_u64_word(901), predecessor_generation: 2,
            default_rules_version: crate::palw_tb1::split_contract::default_schedule::RULES_VERSION,
            court: CourtPolicy { from_daa: manifest.activation_daa, ..duty.court_clock }, shared } };
    activation.validate_against_base(&prior).unwrap();
    (prior, activation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_descriptor_is_explicit_bounded_and_cannot_cross_networks() {
        let (prior, activation) = fixture();
        let bytes = activation.to_bytes().unwrap();
        assert_eq!(PublicActivationV1::from_bytes(&bytes).unwrap(), activation);
        assert_eq!(serde_json::from_slice::<PublicActivationV1>(&serde_json::to_vec(&activation).unwrap()).unwrap(), activation);
        let mut tail = bytes.clone(); tail.push(0);
        assert!(PublicActivationV1::from_bytes(&tail).is_err());
        assert!(PublicActivationV1::from_bytes(&vec![0; MAX_BYTES + 1]).is_err());
        for changed in [
            PublicActivationV1 { version: VERSION + 1, ..activation },
            PublicActivationV1 { manifest: IsolatedGc2Manifest { genesis: Hash64::from_u64_word(88), ..activation.manifest }, ..activation },
            PublicActivationV1 { manifest: IsolatedGc2Manifest { activation_daa: activation.manifest.bootstrap.daa_score, ..activation.manifest }, ..activation },
            PublicActivationV1 { rules: PublicServiceRulesV1 { first_assignment: Hash64::default(), ..activation.rules }, ..activation },
        ] { assert!(changed.adopt(&prior).is_err()); }
        let mut wrong = prior.clone(); wrong.genesis.hash = Hash64::from_u64_word(99);
        assert!(activation.adopt(&wrong).is_err());
        let profile = activation.adopt(&prior).unwrap();
        assert_eq!(profile.public_activation(), Some(activation));
        assert_eq!(profile.public_activation_id(), Some(activation.id().unwrap()));
        assert!(super::super::profile::fixture_profile_p2(Hash64::from_u64_word(1)).public_activation_id().is_none());
    }

    #[test]
    fn public_schedule_and_policy_are_part_of_the_capability_not_legacy_profile_bytes() {
        let (prior, activation) = fixture();
        let mut other = activation;
        other.rules.first_assignment = Hash64::from_u64_word(903);
        let a = activation.adopt(&prior).unwrap();
        let b = other.adopt(&prior).unwrap();
        assert_eq!(a.id(), b.id());
        assert_eq!(a.manifest().to_bytes().unwrap(), b.manifest().to_bytes().unwrap());
        assert_ne!(a.public_activation_id(), b.public_activation_id());
        assert_ne!(crate::palw_tb1::split_contract::family_for_profile(a), crate::palw_tb1::split_contract::family_for_profile(b));
        assert_ne!(crate::palw_tb1::split_contract::default_schedule::rules_id_for_scope(Some(activation)).unwrap(),
            crate::palw_tb1::split_contract::default_schedule::rules_id_for_scope(Some(other)).unwrap());
        assert!(activation.check_bootstrap_state(&PalwChainStateV2::genesis()).is_err());
    }

    #[test]
    fn public_transition_rejects_changes_to_native_and_prior_common_rules() {
        let (prior, activation) = fixture();
        let mut current = prior.clone();
        current.install_public_gc2_profile(activation, prior.clone()).unwrap();
        activation.validate_current(&current).unwrap();
        let mut native = current.clone();
        native.mass_per_tx_byte = native.mass_per_tx_byte.checked_add(1).unwrap();
        assert_eq!(activation.validate_current(&native), Err(ProfileError::LegacyRules));
        let mut common = current.clone();
        let (_, target) = common.palw_winner_difficulty.unwrap();
        common.palw_winner_difficulty = Some((Hash64::from_u64_word(987), target));
        assert_eq!(activation.validate_current(&common), Err(ProfileError::LegacyRules));
    }

}
