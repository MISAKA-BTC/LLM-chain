//! Versioned public adoption of the existing P2, KEY06 and PLAN6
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
use crate::palw_state_v2::moe3_order::batch::mdc::history;

pub const MAGIC: &[u8; 8] = b"MSKT12G1";
pub const VERSION: u16 = 1;
pub const VERSION_V2: u16 = 2;
pub const MAINNET_VERSION: u16 = 3;
pub const MAINNET_MDC_VERSION: u16 = 4;
const MDC_MAGIC: &[u8; 8] = b"MSKMNG04";
const MDC_DOMAIN: &[u8] = b"MISAKA/mainnet/TB1-GC2/public-activation/v4";
const MAINNET_MAGIC: &[u8; 8] = b"MSKMNG03";
const MAINNET_DOMAIN: &[u8] = b"MISAKA/mainnet/TB1-GC2/public-activation/v3";

/// Select only the domain for this descriptor version. The caller still
/// authenticates the full release (including the header and predecessor).
pub fn genesis_contract_network(genesis: Hash64) -> NetworkId {
    use crate::config::params::t13;
    if t13::owns_genesis(genesis) { t13::NETWORK } else { NetworkId::new(NetworkType::Mainnet) }
}

/// The full network and authenticated Genesis are checked again against Params.
/// No suffix, rehearsal Genesis or legacy T12 identifier selects this contract.
pub(crate) fn mainnet_scope(network: Hash64, genesis: Hash64) -> bool {
    genesis != Hash64::default() && genesis != PALW_T12_GENESIS.hash
        && network == crate::palw_attempt_v2::palw_network_domain_v2_for(
            genesis_contract_network(genesis).to_string().as_bytes(), Some(genesis))
}

const MAGIC_V2: &[u8; 8] = b"MSKT12G2";
const DOMAIN_V2: &[u8] = b"MISAKA/testnet-12/TB1-GC2/public-activation/v2";

/// The grid has a separate identity from any adoption parent or funding opening.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicCalendarV2 {
    pub origin_daa: u64,
    pub width: u64,
    pub period: u8,
    pub max_phase_work: u32,
    pub max_selected_edges: u32,
    pub max_positions: u16,
}

impl PublicCalendarV2 {
    pub const RULES: Self = Self {
        origin_daa: 0, width: 180, period: 4,
        max_phase_work: 65_536, max_selected_edges: 65_536, max_positions: 128,
    };

    pub fn id(&self) -> Result<Hash64, ProfileError> {
        if *self != Self::RULES { return Err(ProfileError::Limits); }
        Ok(commitment(b"MISAKA/testnet-12/GC2/calendar/v2", self)?)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicAdoptionV2 {
    pub calendar: PublicCalendarV2,
    pub prior_params_id: kaspa_hashes::Hash,
    pub adoption_parent: super::capacity_v1::CapacityAnchorV1,
    pub funding_calendar_id: Hash64,
}

impl PublicAdoptionV2 {
    pub fn mainnet_funding_calendar_id(
        calendar: PublicCalendarV2, original_policy: Hash64, network: Hash64, genesis: Hash64,
    ) -> Result<Hash64, ProfileError> {
        if !mainnet_scope(network, genesis) { return Err(ProfileError::Network); }
        commitment(b"MISAKA/mainnet/GC2/funding-calendar/v3", &(network, genesis, calendar.id()?, original_policy))
            .map_err(Into::into)
    }

    /// Court fixes the market limits before the last pre-cut block exists.
    /// P2 binds the full opening to that block without changing the old calendar.
    pub fn mainnet_mdc_funding_calendar_id(
        calendar: PublicCalendarV2, original_policy: Hash64, network: Hash64, genesis: Hash64,
        parent: super::capacity_v1::CapacityAnchorV1, activation_daa: u64,
    ) -> Result<Hash64, ProfileError> {
        let base = Self::mainnet_funding_calendar_id(calendar, original_policy, network, genesis)?;
        let digest = history::approved_opening(network, parent.block, parent.palw_state, activation_daa)
            .map_err(|_| ProfileError::Bootstrap)?;
        Ok(commitment(b"MISAKA/mainnet/GC2/funding-calendar/v4", &(base, digest))?)
    }

    /// Bind the existing raw funding-policy ID to the named public grid without
    /// altering the underlying fee, carrier, or retained V1 policy bytes.
    pub fn funding_calendar_id(calendar: PublicCalendarV2, original_policy: Hash64) -> Result<Hash64, ProfileError> {
        Ok(commitment(b"MISAKA/testnet-12/GC2/funding-calendar/v2", &(calendar.id()?, original_policy))?)
    }
}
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
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicActivationV1 {
    pub version: u16,
    pub manifest: IsolatedGc2Manifest,
    pub rules: PublicServiceRulesV1,
    pub adoption_v2: Option<PublicAdoptionV2>,
}

// V1 has no extension byte, including no Option tag. Select the layout from
// the version already present in every persisted row and every canonical body.
impl BorshSerialize for PublicActivationV1 {
    fn serialize<W: io::Write>(&self, writer: &mut W) -> io::Result<()> {
        (self.version, self.manifest, self.rules).serialize(writer)?;
        match (self.version, self.adoption_v2) {
            (VERSION, None) => Ok(()),
            (VERSION_V2 | MAINNET_VERSION | MAINNET_MDC_VERSION, Some(adoption)) => adoption.serialize(writer),
            _ => Err(invalid("version and calendar extension differ")),
        }
    }
}

impl BorshDeserialize for PublicActivationV1 {
    fn deserialize_reader<R: io::Read>(reader: &mut R) -> io::Result<Self> {
        let version = u16::deserialize_reader(reader)?;
        if !matches!(version, VERSION | VERSION_V2 | MAINNET_VERSION | MAINNET_MDC_VERSION) { return Err(invalid("unknown version")); }
        let manifest = IsolatedGc2Manifest::deserialize_reader(reader)?;
        let rules = PublicServiceRulesV1::deserialize_reader(reader)?;
        let adoption_v2 = if version != VERSION { Some(PublicAdoptionV2::deserialize_reader(reader)?) } else { None };
        Ok(Self { version, manifest, rules, adoption_v2 })
    }
}

fn invalid(why: impl std::fmt::Debug) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("invalid public GC2 activation: {why:?}"))
}

impl PublicActivationV1 {
    pub fn is_mainnet(&self) -> bool {
        matches!(self.version, MAINNET_VERSION | MAINNET_MDC_VERSION) && mainnet_scope(self.manifest.network, self.manifest.genesis)
    }

    fn magic(&self) -> &'static [u8; 8] {
        match self.version {
            MAINNET_MDC_VERSION => MDC_MAGIC,
            MAINNET_VERSION => MAINNET_MAGIC,
            VERSION_V2 => MAGIC_V2,
            _ => MAGIC,
        }
    }

    pub fn calendar(&self) -> (u8, u64) {
        match self.adoption_v2 {
            Some(adoption) => (adoption.calendar.period, adoption.calendar.width),
            None => (super::shared_court_schedule::PERIOD, super::shared_court_schedule::UNIT_WIDTH),
        }
    }

    pub fn validate(&self) -> Result<(), ProfileError> {
        self.manifest.validate()?;
        let r = &self.rules;
        let s = &r.shared;
        if !matches!(self.version, VERSION | VERSION_V2 | MAINNET_VERSION | MAINNET_MDC_VERSION) || r.version != self.version || self.manifest.version != 2 || self.manifest.exec_annex.is_some()
            || r.default_rules_version != crate::palw_tb1::split_contract::default_schedule::RULES_VERSION
        {
            return Err(ProfileError::Version);
        }
        match (self.version, self.adoption_v2) {
            (VERSION, None) => (),
            (VERSION_V2 | MAINNET_VERSION | MAINNET_MDC_VERSION, Some(a)) => {
                let anchor = a.adoption_parent;
                let funding = if self.version == MAINNET_MDC_VERSION {
                    PublicAdoptionV2::mainnet_mdc_funding_calendar_id(a.calendar, self.manifest.dealer.capacity_policy,
                        self.manifest.network, self.manifest.genesis, anchor, self.manifest.activation_daa)?
                } else if self.version == MAINNET_VERSION {
                    PublicAdoptionV2::mainnet_funding_calendar_id(a.calendar, self.manifest.dealer.capacity_policy,
                        self.manifest.network, self.manifest.genesis)?
                } else {
                    PublicAdoptionV2::funding_calendar_id(a.calendar, self.manifest.dealer.capacity_policy)?
                };
                if a.funding_calendar_id != funding
                    || s.positions > a.calendar.max_positions
                {
                    return Err(ProfileError::Limits);
                }
                if a.prior_params_id == kaspa_hashes::Hash::default() || anchor.block == Hash64::default()
                    || anchor.palw_state == Hash64::default() || anchor.daa_score < self.manifest.bootstrap.daa_score
                    || anchor.daa_score >= self.manifest.activation_daa || anchor.blue_score < self.manifest.bootstrap.blue_score
                {
                    return Err(ProfileError::Bootstrap);
                }
            }
            _ => return Err(ProfileError::Version),
        }
        if matches!(self.version, MAINNET_VERSION | MAINNET_MDC_VERSION) {
            if !self.is_mainnet() { return Err(ProfileError::Network); }
        } else if self.manifest.genesis != PALW_T12_GENESIS.hash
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
        Self::validate_supply(r.court, s)
    }

    pub(super) fn validate_supply(court: CourtPolicy, s: &SharedSupply) -> Result<(), ProfileError> {
        if !court.valid() || s.retained_bytes != court.network_stock_bytes {
            return Err(ProfileError::Limits);
        }
        Self::validate_shared_limits(s)
    }

    /// Validate physical bounds for offline diagnostics. Admission also
    /// requires a valid matching Court policy and the selected liabilities.
    pub fn validate_shared_limits(s: &SharedSupply) -> Result<(), ProfileError> {
        let minimum_positions: u32 = crate::palw_tb1::stage_capacity::gc2_dealer_carrier_minima()
            .into_iter().map(|(units, _, _)| u32::from(units)).sum();
        if s.positions == 0 || u32::from(s.positions) < minimum_positions
            || s.positions > super::shared_court_schedule::UNIT_LIMIT
            || s.total[0] != 1 || s.ordinary[0] != 0
            || s.total.iter().any(|v| *v == 0 || *v == u64::MAX)
            || s.ordinary[1..].iter().any(|v| *v == 0 || *v == u64::MAX)
            || s.ordinary.iter().zip(s.total).any(|(ordinary, total)| *ordinary >= total)
            || [s.retained_bytes, s.io_available, s.transport_available].iter().any(|v| *v == 0 || *v == u64::MAX)
            || s.total[1] > s.total[3] / crate::constants::TRANSIENT_BYTE_TO_MASS_FACTOR
            || s.ordinary[1] > s.ordinary[3] / crate::constants::TRANSIENT_BYTE_TO_MASS_FACTOR
        {
            return Err(ProfileError::Limits);
        }
        Ok(())
    }

    /// Compare two independently validated descriptors. This relationship is
    /// identical in configured admission, native adoption and snapshot import.
    pub(super) fn matches_mdc_stage(&self, stage: &super::public_court_activation_v1::PublicCourtActivationV1) -> bool {
        let mdc = self.version == MAINNET_MDC_VERSION;
        if mdc != (stage.version == super::public_court_activation_v1::MAINNET_MDC_VERSION) {
            return false;
        }
        if !mdc {
            return stage.market.is_none_or(|market| market.book.mdc.is_none());
        }
        let (Some(market), Some(adoption)) = (stage.market, self.adoption_v2) else { return false };
        let parent = adoption.adoption_parent;
        stage.network == self.manifest.network
            && market.book.mdc == Some(crate::palw_state_v2::moe3_order::batch::mdc::Trial::MAINNET_V4)
            && market.book.activation_daa == self.manifest.activation_daa
            && matches!(history::migration(stage.network, market.book), Ok(true))
            && history::approved_opening(stage.network, parent.block, parent.palw_state, self.manifest.activation_daa).is_ok()
    }

    pub(crate) fn validate_court_stage(
        &self, stage: &super::public_court_activation_v1::PublicCourtActivationV1,
    ) -> Result<(), ProfileError> {
        let parent = self.adoption_v2.ok_or(ProfileError::Version)?.adoption_parent;
        let at = self.manifest.activation_daa;
        if !self.matches_mdc_stage(stage) || stage.is_mainnet() != self.is_mainnet() || stage.network != self.manifest.network || stage.genesis != self.manifest.genesis
            || stage.profile.activation_daa != at || parent.daa_score < stage.activation_daa
            || self.manifest.bootstrap.daa_score < stage.activation_daa
            || self.rules.shared != stage.shared || self.rules.court != (CourtPolicy { from_daa: at, ..stage.court })
        {
            return Err(ProfileError::LegacyRules);
        }
        crate::palw_state_v2::moe3_award::gc2_confirmation::validate_minimal_source_activation_v1(&self.manifest, at)
            .map_err(|_| ProfileError::Limits)
    }

    /// The caller supplies the exact audited predecessor Params, with this
    /// prospective capability removed. Never infer a different predecessor
    /// by silently clearing unrelated future schedules or trying fallback IDs.
    pub fn validate_against_base(&self, base: &Params) -> Result<(), ProfileError> {
        self.validate()?;
        let network = if self.is_mainnet() { genesis_contract_network(self.manifest.genesis) } else { NetworkId::with_suffix(NetworkType::Testnet, 12) };
        if base.net != network
            || (self.is_mainnet() && (base.palw_public_court.is_none()
                || base.mainnet_tb1_generation_profile_at(self.manifest.bootstrap.daa_score).is_none()))
            || base.genesis.hash != self.manifest.genesis || base.is_paid_devnet()
        {
            return Err(ProfileError::Network);
        }
        if self.adoption_v2.is_some_and(|a| a.prior_params_id != base.consensus_params_id())
            || base.isolated_gc2_profile().is_some()
            || base.consensus_identity_id() != self.manifest.bootstrap.legacy_identity
            || base.consensus_schedule_id() != self.manifest.bootstrap.legacy_schedule
        {
            return Err(ProfileError::LegacyRules);
        }
        let at = self.manifest.activation_daa;
        // The independent Court contract owns the prospective windows only.
        // A P2 adoption still runs the original V2 checks below and must carry
        // exactly the approved supply at its own opening boundary.
        let old = if let Some(stage) = base.palw_public_court {
            let prior = base.public_court_predecessor().ok_or(ProfileError::LegacyRules)?;
            stage.validate_against_params(prior).map_err(|_| ProfileError::LegacyRules)?;
            self.validate_court_stage(&stage)?;
            if base.palw_fast_final600.is_some() || base.palw_exec_schedule.is_some()
                || base.palw_winner_court_clock != prior.palw_winner_court_clock
            {
                return Err(ProfileError::LegacyRules);
            }
            stage.court
        } else {
            base.palw_winner_court_clock.ok_or(ProfileError::Limits)?
        };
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
        if self.adoption_v2.is_some() {
            crate::palw_tb1::exec_registration::check_public_court_calendar(base, new, self.calendar())
                .map_err(|_| ProfileError::Limits)?;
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
        if let Some(at) = current.palw_certified_successor_v4 {
            if !self.is_mainnet() || base.palw_certified_successor_v4.is_some()
                || !current.certified_successor_v4_active_at(at)
            {
                return Err(ProfileError::LegacyRules);
            }
            preserved.palw_certified_successor_v4 = None;
        }
        // The four-DB audit calls this directly. Admit the later ROLE fence
        // only if it authenticates this exact installed GC2 configuration.
        if let Some(release) = preserved.palw_common_role_release_v2.take() {
            release.validate_predecessor(&preserved).map_err(|_| ProfileError::LegacyRules)?;
        }
        preserved.palw_public_gc2 = None;
        preserved.palw_public_gc2_predecessor = None;
        if let Some(stage) = base.palw_public_court {
            if current.palw_fast_final600 != Some(stage.profile) || current.palw_exec_schedule != Some(stage.schedule) {
                return Err(ProfileError::LegacyRules);
            }
            if self.is_mainnet() {
                if current.palw_resident_service_v3 != Some(stage.profile.activation_daa)
                    || current.palw_genesis_work_v1 != base.mainnet_genesis_work_inventory()
                    || base.palw_resident_service_v3.is_some() || base.palw_genesis_work_v1.is_some()
                {
                    return Err(ProfileError::LegacyRules);
                }
                if let Some(market) = stage.market {
                    if !market.matches(current) || base.palw_tx_profile.is_some() || base.palw_batch_auction.is_some()
                        || base.palw_moe3_market_burn_v2.is_some() || base.palw_moe3_burn_only.is_some()
                    {
                        return Err(ProfileError::LegacyRules);
                    }
                    preserved.palw_tx_profile = None;
                    preserved.palw_batch_auction = None;
                    preserved.palw_moe3_market_burn_v2 = None;
                    preserved.palw_moe3_burn_only = None;
                }
                preserved.palw_resident_service_v3 = None;
                preserved.palw_genesis_work_v1 = None;
            }
            preserved.palw_fast_final600 = base.palw_fast_final600;
        }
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
            || current.mergeset_size_limit_history().upper_bound() != self.calendar().1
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
        Ok(commitment(match self.version { MAINNET_MDC_VERSION => MDC_DOMAIN, MAINNET_VERSION => MAINNET_DOMAIN, VERSION_V2 => DOMAIN_V2, _ => DOMAIN }, self)?)
    }

    pub fn to_bytes(&self) -> io::Result<Vec<u8>> {
        self.validate().map_err(invalid)?;
        let mut bytes = self.magic().to_vec();
        bytes.extend(borsh::to_vec(self)?);
        if bytes.len() > MAX_BYTES { return Err(invalid("activation exceeds its wire bound")); }
        Ok(bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() > MAX_BYTES || !(bytes.starts_with(MAGIC) || bytes.starts_with(MAGIC_V2) || bytes.starts_with(MAINNET_MAGIC) || bytes.starts_with(MDC_MAGIC)) {
            return Err(invalid("wrong framing or excessive activation bytes"));
        }
        let value: Self = borsh::from_slice(&bytes[MAGIC.len()..])?;
        value.validate().map_err(|why| match (value.version, why) {
            (MAINNET_MDC_VERSION, ProfileError::Bootstrap) => io::Error::new(
                io::ErrorKind::InvalidData,
                "Mainnet P2 v4 bootstrap mismatch. Check the approved MDC-24 issuance and debt history, network, selected parent, state root and activation DAA before enabling the market and Court split",
            ),
            _ => invalid(why),
        })?;
        if !bytes.starts_with(value.magic()) { return Err(invalid("framing and body version differ")); }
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
        self.check_unsigned_successor(state)
    }

    pub fn check_adoption_parent(&self, state: &PalwChainStateV2) -> io::Result<()> {
        let a = self.adoption_v2.ok_or_else(|| invalid("missing V2 adoption anchor"))?.adoption_parent;
        if state.last_point().map(|p| (p.block, p.daa_score, p.blue_score)) != Some((a.block, a.daa_score, a.blue_score))
            || state.state_root() != a.palw_state || state.gc2_protocol_manifest()?.is_some()
        {
            return Err(invalid("selected parent differs from public adoption anchor"));
        }
        if self.version == MAINNET_MDC_VERSION {
            self.validate().map_err(invalid)?;
            history::check_adoption_parent(state, self.manifest.activation_daa).map_err(invalid)?;
        }
        self.check_unsigned_successor(state)
    }

    fn check_unsigned_successor(&self, state: &PalwChainStateV2) -> io::Result<()> {
        if let Some(stage) = state.gc2_public_court()? {
            self.validate_court_stage(&stage).map_err(invalid)?;
        } else if self.is_mainnet() {
            return Err(invalid("Mainnet P2 requires its selected Court predecessor"));
        }
        let (assignment, generation, successor) = unsigned_successor(state)?;
        if (assignment, generation, successor) != (self.rules.predecessor_assignment, self.rules.predecessor_generation, self.rules.first_assignment) {
            return Err(invalid("first public successor differs from the audited unsigned selection"));
        }
        Ok(())
    }

    pub fn view(&self) -> io::Result<serde_json::Value> {
        let bytes = self.to_bytes()?;
        let mut view = serde_json::json!({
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
            "scope": if self.is_mainnet() { "Mainnet P2/KEY06/PLAN6 with selected Court" }
                else { "public testnet-12 P2/KEY06/PLAN6; explicit activation; original contracts retain their signed terms" },
        });
        if let Some(adoption) = self.adoption_v2 {
            if self.version == MAINNET_MDC_VERSION {
                let parent = adoption.adoption_parent;
                let digest = history::approved_opening(self.manifest.network, parent.block, parent.palw_state,
                    self.manifest.activation_daa).map_err(invalid)?;
                view["mdcOpeningId"] = serde_json::json!(digest);
            }
            view["adoptionV2"] = serde_json::to_value(adoption).map_err(invalid)?;
            view["calendarId"] = serde_json::json!(adoption.calendar.id().map_err(invalid)?);
        }
        Ok(view)
    }
}

pub(super) fn unsigned_successor(state: &PalwChainStateV2) -> io::Result<(Hash64, u64, Hash64)> {
    let round = state.tb1_current_common_handover()?.ok_or_else(|| invalid("missing predecessor cohort"))?;
    let parent = state.tb1_common_handover(round)?.ok_or_else(|| invalid("missing predecessor opening"))?;
    let freeze = state.tb1_common_role_freeze(round)?.ok_or_else(|| invalid("missing selected ROLE freeze"))?;
    let selected = state.tb1_common_role_assignment(round)?.ok_or_else(|| invalid("missing selected ROLE result"))?;
    if parent.round() != round || freeze.round != round || selected.round != round
        || selected.freeze != freeze.id() || !state.tb1_successor_is_unsigned(selected.freeze)?
    {
        return Err(invalid("first public successor is not the audited unsigned selection"));
    }
    Ok((parent.assignment, parent.epoch_number, selected.freeze))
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
            return Err(serde::de::Error::custom("public GC2 activation hex exceeds its bound or has odd length"));
        }
        let mut bytes = vec![0; value.len() / 2];
        faster_hex::hex_decode(value.as_bytes(), &mut bytes).map_err(serde::de::Error::custom)?;
        Self::from_bytes(&bytes).map_err(serde::de::Error::custom)
    }
}

crate::palw_native_resource_v1::native_struct!(PublicServiceRulesV1; version, first_assignment,
    predecessor_assignment, predecessor_generation, default_rules_version, court, shared);
crate::palw_native_resource_v1::native_struct!(PublicCalendarV2; origin_daa, width, period, max_phase_work, max_selected_edges, max_positions);
crate::palw_native_resource_v1::native_struct!(PublicAdoptionV2; calendar, prior_params_id, adoption_parent, funding_calendar_id);
crate::palw_native_resource_v1::native_struct!(PublicActivationV1; version, manifest, rules, adoption_v2);

/// Synthetic prior configuration and public descriptor for normal-path tests.
/// These identifiers and coordinates cannot audit a real four-node checkpoint.
#[cfg(test)]
pub(crate) fn fixture() -> (Params, PublicActivationV1) {
    fixture_with_public_clock(false)
}

#[cfg(test)]
fn fixture_with_public_clock(public_grid: bool) -> (Params, PublicActivationV1) {
    use crate::config::params::{OverrideParams, palw_t12_shipped_params};
    let shipped = palw_t12_shipped_params();
    let full = shipped.palw_full_protocol_v1_fence().unwrap().daa_score();
    let cut = full + 10_000;
    let mut duty = crate::config::params::current_protocol_config_tests::funded_court_fixture(cut);
    duty.court_clock.material = 200;
    duty.court_clock.liability = 201;
    if public_grid {
        // Local and split terms reserve 2 acquisition, 4 filing, 2 decision
        // markers. Each window covers count * 720 + 179, whichever phase wins.
        duty.court_clock = CourtPolicy {
            notice: 900, hard: 10_000, material: 10_100, liability: 10_101,
            data: 1_619, reexecution: 721, filing: 3_059, adjudication: 1_619,
            inclusion: 720, daa_per_service_unit: 721, ..duty.court_clock
        };
        duty.post_final.as_mut().unwrap().notice_width_daa = 720;
    }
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
    let activation = PublicActivationV1 { version: VERSION, manifest, adoption_v2: None,
        rules: PublicServiceRulesV1 { version: VERSION, first_assignment: Hash64::from_u64_word(902),
            predecessor_assignment: Hash64::from_u64_word(901), predecessor_generation: 2,
            default_rules_version: crate::palw_tb1::split_contract::default_schedule::RULES_VERSION,
            court: CourtPolicy { from_daa: manifest.activation_daa, ..duty.court_clock }, shared } };
    activation.validate_against_base(&prior).unwrap();
    (prior, activation)
}

#[cfg(test)]
pub(crate) fn fixture_v2() -> (Params, PublicActivationV1) {
    let (prior, mut activation) = fixture_with_public_clock(true);
    activation.version = VERSION_V2;
    activation.rules.version = VERSION_V2;
    let bootstrap = activation.manifest.bootstrap;
    activation.adoption_v2 = Some(PublicAdoptionV2 {
        calendar: PublicCalendarV2::RULES,
        prior_params_id: prior.consensus_params_id(),
        adoption_parent: super::capacity_v1::CapacityAnchorV1 {
            block: bootstrap.block, daa_score: bootstrap.daa_score, blue_score: bootstrap.blue_score, palw_state: Hash64::from_u64_word(904),
        },
        funding_calendar_id: PublicAdoptionV2::funding_calendar_id(PublicCalendarV2::RULES, activation.manifest.dealer.capacity_policy).unwrap(),
    });
    (prior, activation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v4_opening_needs_approved_mdc_history_before_market_or_split() {
        let (_, mut public, _) = super::super::mainnet_contract_tests::chain();
        public.version = MAINNET_MDC_VERSION;
        public.rules.version = MAINNET_MDC_VERSION;
        let mut bytes = MDC_MAGIC.to_vec();
        bytes.extend(borsh::to_vec(&public).unwrap());
        let error = PublicActivationV1::from_bytes(&bytes).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("MDC-24"));
    }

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
    fn public_activation_v1_bytes_and_id_retain_the_original_layout() {
        let (prior, legacy) = fixture();
        let preimage = (VERSION, legacy.manifest, legacy.rules);
        let original = borsh::to_vec(&preimage).unwrap();
        let mut framed = b"MSKT12G1".to_vec();
        framed.extend_from_slice(&original);
        assert_eq!(legacy.to_bytes().unwrap(), framed);
        assert_eq!(legacy.id().unwrap(), commitment(b"MISAKA/testnet-12/TB1-GC2/public-activation/v1", &preimage).unwrap());
        assert_eq!(borsh::from_slice::<PublicActivationV1>(&original).unwrap(), legacy);
        assert_eq!(legacy.calendar(), (4, 10));
        let mut current = prior.clone();
        assert!(current.install_public_gc2_profile(legacy, prior).is_err());
    }

    #[test]
    fn public_v2_rejects_the_original_short_court_clock_and_unserviceable_stages() {
        let (prior, mut activation) = fixture_v2();
        let grid = activation.calendar();
        let clock = activation.rules.court;
        let validate = |clock| crate::palw_tb1::exec_registration::check_public_court_calendar(&prior, clock, grid);
        assert!(validate(clock).is_ok());
        for short in [
            CourtPolicy { notice: 719, ..clock },
            CourtPolicy { inclusion: 719, ..clock },
            CourtPolicy { daa_per_service_unit: 720, ..clock },
            CourtPolicy { filing: 3_058, ..clock },
            CourtPolicy { data: 1_618, ..clock },
            CourtPolicy { adjudication: 1_618, ..clock },
        ] { assert!(validate(short).is_err()); }

        let (old, small) = fixture();
        activation.manifest = small.manifest;
        activation.rules.court = small.rules.court;
        activation.adoption_v2.as_mut().unwrap().prior_params_id = old.consensus_params_id();
        assert_eq!(activation.validate_against_base(&old), Err(ProfileError::Limits));
    }

    #[test]
    fn public_activation_v2_requires_the_bound_grid_and_original_policy() {
        let (prior, activation) = fixture_v2();
        // Independent vector: SHA3-512(domain || little-endian QQBIIH).
        assert_eq!(faster_hex::hex_string(PublicCalendarV2::RULES.id().unwrap().as_byte_slice()),
            "676ff8c0097d4aaf52a5393bcd7b53688ce321d2c1aefabae1c9f181e83f96d1d6841eff6dd5b0b340a879a310aa1eb3049c7beca93b85496fb282d37604a3ed");
        let bytes = activation.to_bytes().unwrap();
        assert!(bytes.starts_with(MAGIC_V2) && bytes.len() <= MAX_BYTES);
        assert_eq!(PublicActivationV1::from_bytes(&bytes).unwrap(), activation);
        let raw = borsh::to_vec(&activation).unwrap();
        assert_eq!(raw, bytes[MAGIC_V2.len()..]);
        assert_eq!(borsh::from_slice::<PublicActivationV1>(&raw).unwrap(), activation);
        assert_eq!(activation.adopt(&prior).unwrap().public_activation(), Some(activation));
        assert_eq!(activation.calendar(), (4, 180));
        let mut switched = bytes.clone();
        switched[..MAGIC.len()].copy_from_slice(MAGIC);
        assert!(PublicActivationV1::from_bytes(&switched).is_err());
        assert!(PublicActivationV1::from_bytes(&bytes[..bytes.len()-1]).is_err());
        let mut tail = bytes;
        tail.push(0);
        assert!(PublicActivationV1::from_bytes(&tail).is_err());

        for width in [10, 179, 181] {
            let mut wrong = activation;
            wrong.adoption_v2.as_mut().unwrap().calendar.width = width;
            assert_eq!(wrong.validate(), Err(ProfileError::Limits));
        }
        let mut wrong = activation;
        wrong.adoption_v2.as_mut().unwrap().calendar.max_positions += 1;
        assert_eq!(wrong.validate(), Err(ProfileError::Limits));
        let mut wrong = activation;
        wrong.manifest.dealer.capacity_policy = Hash64::from_u64_word(308);
        assert_eq!(wrong.validate(), Err(ProfileError::Limits));
        let mut wrong = activation;
        wrong.adoption_v2.as_mut().unwrap().prior_params_id = kaspa_hashes::Hash::from_bytes([9; 32]);
        assert_eq!(wrong.validate_against_base(&prior), Err(ProfileError::LegacyRules));
    }

    #[test]
    fn public_audit_authenticates_the_exact_profile_before_the_role_fence() {
        use crate::config::params::CommonRoleReleaseV2;
        let (prior, activation) = fixture_v2();
        let mut current = prior.clone();
        current.install_public_gc2_profile(activation, prior.clone()).unwrap();
        let gc2_daa = activation.manifest.activation_daa;
        let activation_daa = (gc2_daa + 1..).find(|n| !current.fence_schedule_v1().contains(n)).unwrap();
        let release = CommonRoleReleaseV2 {
            genesis: current.genesis.hash,
            prior_params_id: current.consensus_params_id(),
            prior_schedule_id: current.consensus_schedule_id(),
            activation_daa,
        };
        assert!(current.install_common_role_release_v2(CommonRoleReleaseV2 { activation_daa: gc2_daa - 1, ..release }).is_err());
        current.install_common_role_release_v2(release).unwrap();
        activation.validate_current(&current).unwrap();
        assert_eq!(current.public_gc2_predecessor().unwrap().consensus_params_id(), prior.consensus_params_id());
        current.palw_common_role_release_v2.as_mut().unwrap().prior_params_id = prior.consensus_params_id();
        assert_eq!(activation.validate_current(&current), Err(ProfileError::LegacyRules));
    }

    #[test]
    fn public_transition_rejects_changes_to_native_and_prior_common_rules() {
        let (prior, activation) = fixture_v2();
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
