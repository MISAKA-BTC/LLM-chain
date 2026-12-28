//! Independently anchored public predecessor to P2. The old winner
//! clock stays in Params for previous openings. This descriptor grants no
//! reservation, signature or P2 admission by itself.
use super::{
    capacity_v1::CapacityAnchorV1,
    court_schedule::ORIGINAL_WINDOW_DAA,
    public_activation::{PublicActivationV1, PublicCalendarV2, unsigned_successor},
};
use crate::{
    Hash64,
    config::{genesis::PALW_T12_GENESIS, params::Params},
    network::{NetworkId, NetworkType},
    palw_fast_final600::FastFinalProfileV1,
    palw_state_v2::{PalwChainStateV2, gc2_shared_calendar::SharedSupply},
    palw_tb1::{exec_registration::check_public_court_calendar, winner_clock::Policy as CourtPolicy},
    palw_unified_carrier_and_eligibility_v1::schedule::{NativeRateClockPolicy, SchedulePolicy},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

pub const VERSION: u16 = 1;
pub const MAINNET_VERSION: u16 = 2;
pub const MAINNET_MARKET_VERSION: u16 = 3;
pub const MAINNET_MDC_VERSION: u16 = 4;
const MDC_MAGIC: &[u8; 8] = b"MSKMNC04";
const MDC_DOMAIN: &[u8] = b"MISAKA/mainnet/GC2/court-cycle-market/v4";
const MARKET_MAGIC: &[u8; 8] = b"MSKMNC03";
const MARKET_DOMAIN: &[u8] = b"MISAKA/mainnet/GC2/court-cycle-market/v3";
const MAINNET_MAGIC: &[u8; 8] = b"MSKMNC02";
const MAINNET_DOMAIN: &[u8] = b"MISAKA/mainnet/GC2/court-cycle-activation/v2";
pub(crate) const MAGIC: &[u8; 8] = b"MSKT12C1";
const DOMAIN: &[u8] = b"MISAKA/testnet-12/GC2/court-cycle-activation/v1";
pub const MAX_BYTES: usize = 65_536;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicCourtActivationV1 {
    pub version: u16,
    pub network: Hash64,
    pub genesis: Hash64,
    pub activation_daa: u64,
    pub adoption_anchor: CapacityAnchorV1,
    pub prior_params_id: kaspa_hashes::Hash,
    pub prior_schedule_id: kaspa_hashes::Hash,
    pub prior_identity_id: kaspa_hashes::Hash,
    /// Original common recovery signing scope, independent of later Params IDs.
    pub recovery_ruleset: kaspa_hashes::Hash,
    pub court: crate::palw_tb1::winner_clock::Policy,
    pub shared: SharedSupply,
    pub profile: FastFinalProfileV1,
    pub schedule: SchedulePolicy,
    pub market: Option<super::mainnet_market::MarketV1>,
    /// RFC-0017. Only v4 carries the predecessor BMR1 policy ID.
    pub responsibility_profile: Option<Hash64>,
}

// No extension tag on retained T12 v1 and Mainnet v2 descriptors.
impl BorshSerialize for PublicCourtActivationV1 {
    fn serialize<W: io::Write>(&self, w: &mut W) -> io::Result<()> {
        (self.version, self.network, self.genesis, self.activation_daa, self.adoption_anchor, self.prior_params_id,
            self.prior_schedule_id, self.prior_identity_id, self.recovery_ruleset, self.court, self.shared, self.profile, self.schedule).serialize(w)?;
        match (self.version, self.market, self.responsibility_profile) {
            (VERSION | MAINNET_VERSION, None, None) => Ok(()),
            (MAINNET_MARKET_VERSION, Some(market), None) => market.serialize(w),
            (MAINNET_MDC_VERSION, Some(market), Some(policy)) => (market, policy).serialize(w),
            _ => Err(invalid("Court version and market terms differ")),
        }
    }
}

impl BorshDeserialize for PublicCourtActivationV1 {
    fn deserialize_reader<R: io::Read>(r: &mut R) -> io::Result<Self> {
        let version = u16::deserialize_reader(r)?;
        if !matches!(version, VERSION | MAINNET_VERSION | MAINNET_MARKET_VERSION | MAINNET_MDC_VERSION) {
            return Err(invalid("unknown Court version"));
        }
        let (network, genesis, activation_daa, adoption_anchor, prior_params_id, prior_schedule_id, prior_identity_id,
            recovery_ruleset, court, shared, profile, schedule) = BorshDeserialize::deserialize_reader(r)?;
        let market = if matches!(version, MAINNET_MARKET_VERSION | MAINNET_MDC_VERSION) { Some(BorshDeserialize::deserialize_reader(r)?) } else { None };
        let responsibility_profile = if version == MAINNET_MDC_VERSION { Some(Hash64::deserialize_reader(r)?) } else { None };
        Ok(Self { version, network, genesis, activation_daa, adoption_anchor, prior_params_id, prior_schedule_id, prior_identity_id,
            recovery_ruleset, court, shared, profile, schedule, market, responsibility_profile })
    }
}

fn invalid(reason: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("invalid public Court predecessor: {reason}"))
}

impl PublicCourtActivationV1 {
    pub fn is_mainnet(&self) -> bool {
        matches!(self.version, MAINNET_VERSION | MAINNET_MARKET_VERSION | MAINNET_MDC_VERSION) && super::public_activation::mainnet_scope(self.network, self.genesis)
    }

    /// This commitment is confined to the new Court descriptor. Neither the
    /// signed recovery nor the original stage policy ID is rewritten.
    pub fn mainnet_recovery_scope(ruleset: kaspa_hashes::Hash, capacity: Hash64) -> kaspa_hashes::Hash {
        use sha3::{Digest, Sha3_256};
        kaspa_hashes::Hash::from_bytes(Sha3_256::new().chain_update(b"MISAKA/mainnet/GC2/recovery-policy/v2")
            .chain_update(ruleset.as_bytes()).chain_update(capacity.as_bytes()).finalize().into())
    }

    pub fn validate(&self) -> io::Result<()> {
        let net = match self.version {
            VERSION if self.genesis == PALW_T12_GENESIS.hash => NetworkId::with_suffix(NetworkType::Testnet, 12),
            MAINNET_VERSION | MAINNET_MARKET_VERSION | MAINNET_MDC_VERSION if self.is_mainnet() => super::public_activation::genesis_contract_network(self.genesis),
            _ => return Err(invalid("unknown network or Court version")),
        };
        if self.network == Hash64::default()
            || self.network != crate::palw_attempt_v2::palw_network_domain_v2_for(net.to_string().as_bytes(), Some(self.genesis))
            || [self.adoption_anchor.block, self.adoption_anchor.palw_state].contains(&Hash64::default())
            || [self.prior_params_id, self.prior_schedule_id, self.prior_identity_id, self.recovery_ruleset]
                .contains(&kaspa_hashes::Hash::default())
            || self.adoption_anchor.blue_score == u64::MAX
        {
            return Err(invalid("version, network, predecessor IDs or selected parent"));
        }
        match (self.version, self.responsibility_profile) {
            (MAINNET_MDC_VERSION, Some(id)) if id != Hash64::default() => (),
            (VERSION | MAINNET_VERSION | MAINNET_MARKET_VERSION, None) => (),
            _ => return Err(invalid("Court version and responsibility policy differ")),
        }
        match (self.version, self.market) {
            (VERSION | MAINNET_VERSION, None) => (),
            (MAINNET_MARKET_VERSION | MAINNET_MDC_VERSION, Some(market)) => market.check(self).map_err(invalid)?,
            _ => return Err(invalid("Court version and market terms differ")),
        }
        self.check_child_daa(self.activation_daa)?;
        self.profile.validate_native_activation().map_err(invalid)?;
        if self.court.from_daa != self.activation_daa
            || self.profile.network != self.network
            || self.profile.activation_daa <= self.activation_daa
            || self.schedule.activation_daa != self.profile.activation_daa
            || self.profile.carrier_policy != Params::fast_final600_schedule_id(&self.schedule)
            || !matches!(self.schedule.rate_clock, NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms }
                if origin_ms == self.profile.origin_ms)
        {
            return Err(invalid("Court, cycle or I17 binding"));
        }
        PublicActivationV1::validate_supply(self.court, &self.shared).map_err(|e| invalid(format!("{e:?}")))?;
        if self.shared.positions > PublicCalendarV2::RULES.max_positions
            || self.court.hard.checked_add(ORIGINAL_WINDOW_DAA + 1).is_none_or(|n| n > self.court.material.min(self.court.liability))
            || self
                .profile
                .activation_daa
                .checked_add(ORIGINAL_WINDOW_DAA)
                .and_then(|n| n.checked_add(self.court.material.max(self.court.liability)))
                .is_none_or(|end| end == u64::MAX)
        {
            return Err(invalid("unfundable opening or excessive positions"));
        }
        Ok(())
    }

    pub fn check_child_daa(&self, child_daa: u64) -> io::Result<()> {
        if self.adoption_anchor.daa_score >= self.activation_daa
            || child_daa < self.activation_daa
            || child_daa >= self.profile.activation_daa
        {
            return Err(invalid("selected child does not cross the declared boundary"));
        }
        Ok(())
    }

    pub fn validate_against_params(&self, prior: &Params) -> Result<(), String> {
        self.validate().map_err(|e| e.to_string())?;
        let parent = self.adoption_anchor.daa_score;
        let ruleset = crate::palw_tb1::common_rebootstrap::authorized_ruleset(prior).ok_or("missing initial recovery scope")?;
        let (net, expected) = if self.is_mainnet() {
            let card = prior.mainnet_tb1_generation_profile_at(parent).ok_or("missing Genesis-funded Mainnet handover")?;
            if prior.palw_resident_service_v3.is_some() || prior.palw_genesis_work_v1.is_some() || !prior.autonomous_model_governance_at(parent) {
                return Err("Court must precede new Mainnet service and work terms".into());
            }
            (super::public_activation::genesis_contract_network(self.genesis), Self::mainnet_recovery_scope(ruleset, card.stage_capacity.id()))
        } else { (NetworkId::with_suffix(NetworkType::Testnet, 12), ruleset) };
        if prior.net != net
            || prior.genesis.hash != self.genesis
            || prior.is_paid_devnet()
            || prior.consensus_params_id() != self.prior_params_id
            || prior.consensus_schedule_id() != self.prior_schedule_id
            || prior.consensus_identity_id() != self.prior_identity_id
            || expected != self.recovery_ruleset
            || prior.palw_public_court.is_some()
            || prior.public_court_predecessor().is_some()
            || prior.isolated_gc2_profile().is_some()
            || prior.public_gc2_predecessor().is_some()
            || prior.palw_common_role_release_v2.is_some()
            || prior.palw_fast_final600.is_some()
            || prior.palw_exec_schedule.is_some()
            || !prior.palw_tb1_common_roles_active_at(parent)
            || !prior.palw_common_recovery_active_at(parent)
            || prior.palw_tb1_stage_capacity_policy().is_none()
        {
            return Err("Court activation requires the exact public pre-cycle predecessor with active ROLE and recovery".into());
        }
        let old = prior.palw_winner_court_clock.ok_or("missing previous Court policy")?;
        let new = self.court;
        if !old.valid()
            || old.from_daa > parent
            || (new.evidence_bytes, new.source_body_bytes, new.max_position_tiles)
                != (old.evidence_bytes, old.source_body_bytes, old.max_position_tiles)
            || new.notice < old.notice
            || new.inclusion < old.inclusion
            || new.hard < old.hard
            || new.material < old.material
            || new.liability < old.liability
            || new.unallocated_service_daa() < old.unallocated_service_daa()
            || new.reexecution < old.reexecution
            || new.replay_units_per_daa > old.replay_units_per_daa
            || u128::from(new.reexecution) * u128::from(new.replay_units_per_daa)
                < u128::from(old.reexecution) * u128::from(old.replay_units_per_daa)
            || [(new.data, old.data), (new.filing, old.filing), (new.adjudication, old.adjudication)]
                .into_iter()
                .any(|(next, previous)| next < previous || next / new.daa_per_service_unit < previous / old.daa_per_service_unit)
        {
            return Err("Court activation changes protected evidence terms or reduces a service budget".into());
        }
        let grid = PublicCalendarV2::RULES;
        check_public_court_calendar(prior, CourtPolicy { from_daa: self.profile.activation_daa, ..new }, (grid.period, grid.width))?;
        if self.shared.total[2..=4].iter().any(|n| *n > prior.max_block_mass) {
            return Err("shared Court supply exceeds native Mass".into());
        }
        let at = self.profile.activation_daa;
        self.profile.court.check_native_supply(prior, at)?;
        self.profile.court.check_native_terms(
            new,
            prior.palw_local_evidence_policy_at(at).ok_or("missing native local evidence terms")?,
            prior.palw_split_filing_policy_at(at).ok_or("missing native filing terms")?,
            self.profile.court.per_turn,
        )?;
        let mut candidate = prior.clone();
        candidate.palw_fast_final600 = Some(self.profile);
        candidate.palw_exec_schedule = Some(self.schedule);
        if let Some(market) = self.market {
            if prior.palw_tx_profile.is_some() || prior.palw_batch_auction.is_some()
                || prior.palw_moe3_burn_only.is_some() || prior.palw_moe3_market_burn_v2.is_some()
            {
                return Err("market adoption cannot migrate an existing book or fee contract implicitly".into());
            }
            market.install(&mut candidate, self)?;
            if self.schedule.plan_anchor == Hash64::default() || !candidate.schedule_terms_valid(&self.schedule) {
                return Err("invalid Mainnet market carrier schedule".into());
            }
        } else if candidate.palw_winner_schedule_policy() != Some(self.schedule) {
            return Err("I17 is not an admissible native public winner schedule".into());
        }
        Ok(())
    }

    pub fn check_adoption_parent(&self, state: &PalwChainStateV2) -> io::Result<()> {
        self.validate()?;
        let a = self.adoption_anchor;
        if state.last_point().map(|p| (p.block, p.daa_score, p.blue_score)) != Some((a.block, a.daa_score, a.blue_score))
            || state.state_root() != a.palw_state
            || state.gc2_protocol_manifest()?.is_some()
        {
            return Err(invalid("selected parent, native root or predecessor protocol differs"));
        }
        self.check_recovery(state)?;
        let (assignment, generation, successor) = unsigned_successor(state)?;
        if assignment == successor || [assignment, successor].contains(&Hash64::default()) || generation == 0 || generation == u64::MAX
        {
            return Err(invalid("missing predecessor generation or distinct successor"));
        }
        Ok(())
    }

    /// The initial authorization is immutable. Reopen it from the original
    /// four key commitments and the retained receipt, independently of the
    /// current generation. The ordinary epoch reader checks the latest edge
    /// against its exact keys, duty, reservation and predecessor authority.
    pub(crate) fn check_recovery(&self, state: &PalwChainStateV2) -> io::Result<()> {
        use crate::palw_tb1::{
            rebootstrap::RecoveryPurpose,
            stage_capacity::TESTNET12_INITIAL_POLICY,
            vss_public::successor_ready::{CommonVssEpoch, common_round_ref},
        };
        let receipt = state.tb1_common_initial_recovery()?.ok_or_else(|| invalid("missing initial common recovery"))?;
        let terms = &receipt.terms;
        if terms.generation != 1
            || terms.genesis != self.genesis
            || (!self.is_mainnet() && terms.ruleset != self.recovery_ruleset)
            || terms.valid_from_daa > self.adoption_anchor.daa_score
            || terms.valid_from_daa >= terms.deadline_exclusive_daa
            || receipt.block == receipt.parent
            || [receipt.block, receipt.parent].contains(&Hash64::default())
            || state.tb1_initial_recovery()?.is_some()
        {
            return Err(invalid("inconsistent original common recovery"));
        }
        let initial = terms.assignment();
        let first_round = common_round_ref(initial, RecoveryPurpose::Role);
        if state.tb1_common_handover(first_round)?.is_some() {
            return Err(invalid("handover shadows the original common recovery"));
        }
        let first = CommonVssEpoch::for_role_round(state, first_round)?.ok_or_else(|| invalid("missing initial common custody"))?;
        let policy = if self.is_mainnet() {
            let capacity = first.capacity_policy.filter(|p| *p != Hash64::default()).ok_or_else(||invalid("initial capacity"))?;
            if Self::mainnet_recovery_scope(terms.ruleset,capacity) != self.recovery_ruleset {
                return Err(invalid("initial Mainnet recovery or stage policy differs"));
            }
            Some(capacity)
        } else { Some(TESTNET12_INITIAL_POLICY.id()) };
        if first.epoch_number != terms.generation
            || first.assignment != initial
            || first.authority_id.is_none_or(|id| id == Hash64::default())
            || !first.uses_authenticated_policy(policy)?
        {
            return Err(invalid("initial common recovery authority differs from its original keys"));
        }
        let epoch = CommonVssEpoch::from_state(state)?.ok_or_else(|| invalid("missing current common epoch"))?;
        if epoch.epoch_number <= terms.generation
            || epoch.assignment == initial
            || epoch.authority_id.is_none_or(|id| id == Hash64::default())
            || !epoch.uses_authenticated_policy(policy)?
        {
            return Err(invalid("current handover lacks an authenticated successor epoch"));
        }
        Ok(())
    }

    pub fn id(&self) -> io::Result<Hash64> {
        self.validate()?;
        super::commitment(match self.version { MAINNET_MDC_VERSION => MDC_DOMAIN, MAINNET_MARKET_VERSION => MARKET_DOMAIN, MAINNET_VERSION => MAINNET_DOMAIN, _ => DOMAIN }, self).map_err(|e| invalid(format!("{e:?}")))
    }

    fn magic(&self) -> &'static [u8; 8] {
        match self.version { MAINNET_MDC_VERSION => MDC_MAGIC, MAINNET_MARKET_VERSION => MARKET_MAGIC, MAINNET_VERSION => MAINNET_MAGIC, _ => MAGIC }
    }

    pub fn to_bytes(&self) -> io::Result<Vec<u8>> {
        self.validate()?;
        let mut bytes = self.magic().to_vec();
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
        let (magic, body) = bytes.split_at_checked(MAGIC.len()).ok_or_else(|| invalid("wire magic"))?;
        let value = Self::from_native_bytes(body)?;
        if magic != value.magic() { return Err(invalid("wire version")); }
        Ok(value)
    }

    /// Native rows omit the external magic. Pin the same bounded body and
    /// reject trailing bytes or unknown fields before using the descriptor.
    pub fn from_native_bytes(body: &[u8]) -> io::Result<Self> {
        if body.len() > MAX_BYTES - MAGIC.len() {
            return Err(invalid("native descriptor length"));
        }
        let value: Self = borsh::from_slice(body)?;
        value.validate()?;
        Ok(value)
    }
}

impl serde::Serialize for PublicCourtActivationV1 {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&faster_hex::hex_string(&self.to_bytes().map_err(serde::ser::Error::custom)?))
    }
}

impl<'de> serde::Deserialize<'de> for PublicCourtActivationV1 {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let hex = <String as serde::Deserialize>::deserialize(deserializer)?;
        if hex.len() > 2 * MAX_BYTES || hex.len() % 2 != 0 {
            return Err(serde::de::Error::custom("invalid public Court hex length"));
        }
        let mut bytes = vec![0; hex.len() / 2];
        faster_hex::hex_decode(hex.as_bytes(), &mut bytes).map_err(serde::de::Error::custom)?;
        Self::from_bytes(&bytes).map_err(serde::de::Error::custom)
    }
}

crate::palw_native_resource_v1::native_struct!(PublicCourtActivationV1; version, network, genesis, activation_daa,
    adoption_anchor, prior_params_id, prior_schedule_id, prior_identity_id, recovery_ruleset, court, shared, profile, schedule, market,
    responsibility_profile);

/// Synthetic short-window predecessor and prospective public grid for unit
/// tests. No production path derives service rates or activation coordinates.
#[cfg(test)]
pub(crate) fn fixture() -> (Params, PublicCourtActivationV1) {
    let (prior, _) = super::public_activation::fixture();
    let (public, minimal) = super::public_minimal_activation_v1::fixture();
    let mut profile = minimal.profile;
    let mut schedule = minimal.schedule;
    let at = public.manifest.bootstrap.daa_score - 1;
    let mut anchor = public.adoption_v2.unwrap().adoption_parent;
    anchor.daa_score = at - 1;
    anchor.blue_score -= 2;
    anchor.block = Hash64::from_u64_word(701);
    anchor.palw_state = Hash64::from_u64_word(702);
    let court = CourtPolicy { from_daa: at, network_stock_bytes: profile.court.network_stock_bytes, ..public.rules.court };
    let shared = SharedSupply { retained_bytes: court.network_stock_bytes, ..public.rules.shared };
    profile.origin_ms = prior.genesis.timestamp - 2 * crate::palw_unified_carrier_and_eligibility_v1::UAI1_CARRIER_SLOT_MS_V1;
    schedule.rate_clock = NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms: profile.origin_ms };
    profile.carrier_policy = Params::fast_final600_schedule_id(&schedule);
    profile.review.as_mut().unwrap().clock_policy = profile.carrier_policy;
    profile.retarget.as_mut().unwrap().clock_policy = profile.carrier_policy;
    profile.court.local = prior.palw_local_evidence_policy_at(at).unwrap();
    profile.court.split = prior.palw_split_filing_policy_at(at).unwrap();
    profile.court.evidence_bytes = court.evidence_bytes;
    profile.court.source_body_bytes = court.source_body_bytes;
    profile.court.max_position_tiles = court.max_position_tiles;
    profile.court.aggregate_per_interval = prior.palw_winner_service_capacity_at(at).unwrap();
    profile.court.per_turn = profile.court.aggregate_per_interval;
    let value = PublicCourtActivationV1 {
        version: VERSION,
        network: public.manifest.network,
        genesis: public.manifest.genesis,
        activation_daa: at,
        adoption_anchor: anchor,
        prior_params_id: prior.consensus_params_id(),
        prior_schedule_id: prior.consensus_schedule_id(),
        prior_identity_id: prior.consensus_identity_id(),
        recovery_ruleset: crate::palw_tb1::common_rebootstrap::authorized_ruleset(&prior).unwrap(),
        court,
        shared,
        profile,
        schedule,
        market: None,
        responsibility_profile: None,
    };
    (prior, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn court_wire_and_predecessor_are_independent_of_p2() {
        let (prior, value) = fixture();
        value.validate_against_params(&prior).unwrap();
        let bytes = value.to_bytes().unwrap();
        assert_eq!(PublicCourtActivationV1::from_bytes(&bytes).unwrap(), value);
        assert_eq!(serde_json::from_slice::<PublicCourtActivationV1>(&serde_json::to_vec(&value).unwrap()).unwrap(), value);
        assert_eq!(&bytes[..8], b"MSKT12C1");
        assert_eq!(borsh::to_vec(&value).unwrap(), bytes[8..]);
        assert!(PublicActivationV1::from_bytes(&bytes).is_err());
        assert!(PublicCourtActivationV1::from_bytes(&bytes[..bytes.len() - 1]).is_err());
        assert!(PublicCourtActivationV1::from_bytes(&[bytes.as_slice(), &[0]].concat()).is_err());
        let mut unknown = bytes;
        unknown[8] += 1;
        assert!(PublicCourtActivationV1::from_bytes(&unknown).is_err());
        assert!(value.check_child_daa(value.activation_daa - 1).is_err());
        assert!(value.check_child_daa(value.activation_daa).is_ok());
        assert!(value.check_child_daa(value.profile.activation_daa).is_err());
        assert!(value.check_adoption_parent(&PalwChainStateV2::genesis()).is_err());
        let mut other = value;
        other.adoption_anchor.palw_state = Hash64::from_u64_word(901);
        assert_ne!(other.id().unwrap(), value.id().unwrap());
        let mut other = value;
        other.recovery_ruleset = kaspa_hashes::Hash::from_bytes([7; 32]);
        assert!(other.validate_against_params(&prior).is_err());
        let mut other = value;
        other.prior_params_id = kaspa_hashes::Hash::from_bytes([7; 32]);
        assert!(other.validate_against_params(&prior).is_err());
    }

    #[test]
    fn refuses_unserviceable_or_repriced_terms_before_installation() {
        let (prior, value) = fixture();
        for field in ["ordinary", "marker", "mass", "clock", "supply", "fee", "evidence", "policy", "cycle"] {
            let mut other = value;
            match field {
                "ordinary" => other.shared.ordinary[2] = 0,
                "marker" => other.shared.total[0] = 2,
                "mass" => other.shared.total[4] = prior.max_block_mass + 1,
                "clock" => other.court.filing -= 1,
                "supply" => other.profile.court.aggregate_per_interval.compute_mass += 1,
                "fee" => other.profile.court.split.min_fee_per_part += 1,
                "evidence" => {
                    other.court.evidence_bytes += 1;
                    other.profile.court.evidence_bytes += 1;
                }
                "policy" => other.schedule.generation += 1,
                "cycle" => other.profile.activation_daa = other.activation_daa,
                _ => unreachable!(),
            }
            assert!(other.validate_against_params(&prior).is_err(), "{field}");
        }
    }

    #[test]
    fn p2_uses_pinned_supply_and_horizons_only_for_new_openings() {
        let (prior, value) = fixture();
        let mut staged = prior.clone();
        staged.install_public_court_activation(value).unwrap();
        assert_eq!(crate::palw_tb1::common_rebootstrap::authorized_ruleset(&staged), Some(value.recovery_ruleset));
        assert_eq!(staged.palw_winner_court_clock, prior.palw_winner_court_clock);
        assert!(staged.palw_fast_final600.is_none() && staged.palw_exec_schedule.is_none());
        let (mut public, mut minimal) = super::super::public_minimal_activation_v1::fixture();
        let at = public.manifest.activation_daa;
        public.manifest.bootstrap.legacy_identity = staged.consensus_identity_id();
        public.manifest.bootstrap.legacy_schedule = staged.consensus_schedule_id();
        public.adoption_v2.as_mut().unwrap().prior_params_id = staged.consensus_params_id();
        public.rules.court = CourtPolicy { from_daa: at, ..value.court };
        public.rules.shared = value.shared;
        let mut wrong = public;
        wrong.rules.shared.io_available -= 1;
        assert!(wrong.validate_against_base(&staged).is_err());
        let mut wrong = public;
        wrong.rules.court.material += 1;
        assert!(wrong.validate_against_base(&staged).is_err());
        let mut current = staged.clone();
        current.install_public_gc2_profile(public, staged).unwrap();
        current.validate_palw_v2().unwrap();
        assert_eq!(crate::palw_tb1::common_rebootstrap::authorized_ruleset(&current), Some(value.recovery_ruleset));
        assert_eq!(current.palw_fast_final600, Some(value.profile));
        assert_eq!(current.palw_exec_schedule, Some(value.schedule));
        let p2 = current.palw_public_gc2.unwrap();
        let p2_id = current.consensus_params_id();
        let stage_id = current.public_gc2_predecessor().unwrap().consensus_params_id();
        assert_eq!(current.verified_public_bootstrap_predecessor(p2).unwrap().consensus_params_id(), stage_id);
        minimal.common.profile = value.profile;
        minimal.common.schedule = value.schedule;
        minimal.common.base_profile_id = public.manifest.contract_id().unwrap();
        minimal.prior_public_activation_id = public.id().unwrap();
        minimal.common.prior_params_id = p2_id;
        minimal.common.prior_identity_id = current.consensus_identity_id();
        minimal.common.prior_schedule_id = current.consensus_schedule_id();
        let mut active = current.clone();
        active.install_public_minimal_activation(minimal).unwrap();
        let full = active.palw_public_gc2.unwrap();
        assert!(active.verified_public_bootstrap_predecessor(p2).is_err());
        assert_eq!(active.verified_public_bootstrap_predecessor(full).unwrap().consensus_params_id(), stage_id);
        let overlay = crate::config::params::OverrideParams::from(active.clone());
        let wire = serde_json::to_vec(&overlay).unwrap();
        let restored = prior.clone().override_params(serde_json::from_slice(&wire).unwrap()).unwrap();
        assert_eq!(restored.consensus_params_id(), active.consensus_params_id());
        assert_eq!(restored.consensus_params_id_at_role_cut(value.activation_daa - 1), prior.consensus_params_id());
        assert_eq!(restored.consensus_params_id_at_role_cut(at - 1), stage_id);
        assert_eq!(restored.consensus_params_id_at_role_cut(at), p2_id);
        assert_eq!(restored.consensus_params_id_at_role_cut(minimal.activation_daa), active.consensus_params_id());
        assert_eq!(restored.verified_public_bootstrap_predecessor(full).unwrap().consensus_params_id(), stage_id);
        let old = prior.palw_winner_court_clock.unwrap();
        let terms = crate::palw_tb1::winner_clock::registration_terms_for_opening;
        let end = at + 65 + value.court.hard;
        let funded = at + 64 + value.court.material.max(value.court.liability);
        assert_eq!(terms(&current, at, at, true, end, funded).unwrap(), Some(public.rules.court));
        assert!(terms(&current, at, at, true, end, funded - 1).is_err());
        assert_eq!(terms(&current, at, at - 1, true, at + old.hard + 1, at + old.material.max(old.liability)).unwrap(), Some(old));
    }
}
