//! First isolated MinimalGC2 activation over one unchanged native P2 capability.
//! The operator supplies every policy value. No preset, historical signature,
//! Original, GC2 confirmation threshold or pre-existing schedule is rewritten.
//! A pruned reader may replay from the audited predecessor or open a pinned
//! logical generation. Both routes require the accepted history and original
//! certificates. The peer pruning protocol cannot authorize a later origin.
use super::{capacity_v1::CapacityAnchorV1, profile::IsolatedGc2Manifest};
use crate::{
    Hash64, config::params::Params, palw_fast_final600::FastFinalProfileV1,
    palw_state_v2::PalwChainStateV2,
    palw_unified_carrier_and_eligibility_v1::schedule::{NativeRateClockPolicy, SchedulePolicy},
    palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1},
};
use crate::palw_tx_profile::TxProfile;
use borsh::{BorshDeserialize, BorshSerialize};
use serde::{Deserialize, Serialize};
use std::{io, path::Path};

#[cfg(feature = "private-integration-config")]
mod w13;

pub const VERSION: u16 = 1;
/// Persist the market rules in the selected Minimal descriptor. Replay
/// must not depend on a local TxProfile lookup or infer rules from values.
pub const T13_MARKET_1_VERSION: u16 = 7;
/// Same market and wire layout. Only the new, explicitly pinned descriptor
/// opts newly accepted Jobs into RFC-0016 §5.1.
pub const WALLET_POSITION_VERSION: u16 = 8;
const WALLET_DOMAIN: &[u8] = b"MISAKA/isolated/GC2/minimal-activation/v8";
const MARKET_1_DOMAIN: &[u8] = b"MISAKA/isolated/GC2/minimal-activation/v7";
pub const MAX_BYTES: usize = 65_536;
const DOMAIN: &[u8] = b"MISAKA/isolated/GC2/minimal-activation/v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IsolatedMinimalActivationV1 {
    pub version: u16,
    pub network: Hash64,
    pub genesis: Hash64,
    pub base_profile_id: Hash64,
    pub activation_daa: u64,
    pub adoption_anchor: CapacityAnchorV1,
    pub prior_params_id: kaspa_hashes::Hash,
    pub prior_schedule_id: kaspa_hashes::Hash,
    pub prior_identity_id: kaspa_hashes::Hash,
    pub profile: FastFinalProfileV1,
    pub schedule: SchedulePolicy,
}

fn invalid(why: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("invalid isolated MinimalGC2 activation: {why}"))
}

// Existing shared DTOs retain their original Serde behavior. This new input
// rejects unknown fields at every nesting level, including shared flow vectors.
pub(super) fn known_json_fields(raw: &serde_json::Value, canonical: &serde_json::Value) -> io::Result<()> {
    match (raw, canonical) {
        (serde_json::Value::Object(input), serde_json::Value::Object(expected)) => {
            for (key, value) in input {
                let target = expected.get(key).ok_or_else(|| invalid(format!("unknown JSON field {key}")))?;
                known_json_fields(value, target)?;
            }
        }
        (serde_json::Value::Array(input), serde_json::Value::Array(expected)) => {
            if input.len() != expected.len() { return Err(invalid("JSON array extent differs")); }
            for (value, target) in input.iter().zip(expected) { known_json_fields(value, target)?; }
        }
        _ => (),
    }
    Ok(())
}

/// Optional v2 (legacy or receipt) or v3 (isolated payout) file envelope. The v1 on-chain row keeps its original codec.
/// Its purpose_domain and carrier_policy bind the entire new policy.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxEnvelope {
    version: u16,
    minimal: IsolatedMinimalActivationV1,
    tx: TxProfile,
}

pub fn load_isolated_policy(path: &Path, pin: &str) -> Result<(IsolatedMinimalActivationV1, Option<TxProfile>), String> {
    let bytes = crate::config::gc2_input::read_pinned_bytes(path, pin, MAX_BYTES)?;
    parse_policy(&bytes).map_err(|e| e.to_string())
}

fn parse_policy(bytes: &[u8]) -> io::Result<(IsolatedMinimalActivationV1, Option<TxProfile>)> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES { return Err(invalid("policy size")); }
    let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(invalid)?;
    if matches!(raw.get("version").and_then(|v| v.as_u64()), Some(2 | 3)) {
        let file: TxEnvelope = serde_json::from_slice(bytes).map_err(invalid)?;
        let canonical = serde_json::from_slice(&serde_json::to_vec(&file).map_err(invalid)?).map_err(invalid)?;
        known_json_fields(&raw, &canonical)?;
        file.minimal.validate()?;
        if file.minimal.is_t13_market_1() != file.tx.t13_market_1.is_some()
            || (file.version == 3) != file.tx.external_payout.is_some()
            || file.tx.external_payout.is_some_and(|p| p.network != file.minimal.network || p.genesis != file.minimal.genesis)
            || !file.tx.matches_schedule(&file.minimal.schedule)
            || file.tx.external_lock.is_some_and(|l| l.network != file.minimal.network || l.genesis != file.minimal.genesis) {
            return Err(invalid("TX policy differs from the committed schedule"));
        }
        Ok((file.minimal, Some(file.tx)))
    } else {
        let value = IsolatedMinimalActivationV1::from_json(bytes)?;
        if crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy(value.schedule.allocation_policy).is_some() {
            return Err(invalid("missing TX profile"));
        }
        Ok((value, None))
    }
}

impl IsolatedMinimalActivationV1 {
    pub fn is_t13_market_1(&self) -> bool {
        matches!(self.version, T13_MARKET_1_VERSION | WALLET_POSITION_VERSION)
    }

    pub fn credits_miner_wallet(&self) -> bool {
        self.version == WALLET_POSITION_VERSION
    }

    pub(crate) fn wallet_at_acceptance(&self, daa: u64) -> bool {
        self.credits_miner_wallet() && daa >= self.activation_daa
    }

    pub fn validate(&self) -> io::Result<()> {
        self.profile.validate_native_activation().map_err(invalid)?;
        if !matches!(self.version, VERSION | T13_MARKET_1_VERSION | WALLET_POSITION_VERSION)
            || self.is_t13_market_1() && !TxProfile::valid_market_1_calendar(&self.schedule)
            || [self.network, self.genesis, self.base_profile_id, self.adoption_anchor.block,
                self.adoption_anchor.palw_state].contains(&Hash64::default())
            || [self.prior_params_id, self.prior_schedule_id, self.prior_identity_id].contains(&kaspa_hashes::Hash::default())
            || self.genesis == crate::config::genesis::PALW_T12_GENESIS.hash
            || self.activation_daa == u64::MAX || self.adoption_anchor.daa_score >= self.activation_daa
            || self.adoption_anchor.blue_score == u64::MAX
            || self.profile.activation_daa != self.activation_daa || self.profile.network != self.network
            || self.schedule.activation_daa != self.activation_daa
            || self.profile.carrier_policy != Params::fast_final600_schedule_id(&self.schedule)
            || !matches!(self.schedule.rate_clock, NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms }
                if origin_ms == self.profile.origin_ms)
        {
            return Err(invalid("version, network, predecessor, activation or native clock binding"));
        }
        Ok(())
    }

    pub fn validate_for_profile(&self, manifest: &IsolatedGc2Manifest) -> io::Result<()> {
        self.validate()?;
        manifest.validate().map_err(|e| invalid(format!("{e:?}")))?;
        if self.is_t13_market_1() && manifest.exec_annex.is_none() {
            return Err(invalid("T13-MARKET-1 requires the original P2 EXEC annex"));
        }
        if manifest.exec_annex.is_some_and(|a| a.activation_daa != self.activation_daa
            || a.tx_profile != self.schedule.purpose_domain || a.schedule_id != self.profile.carrier_policy
            || crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy(self.schedule.allocation_policy).is_none())
        {
            return Err(invalid("EXEC annex differs from the initial Minimal TX profile or SCHEDULE"));
        }
        if manifest.version != 2 || manifest.genesis != self.genesis || manifest.network != self.network
            || manifest.contract_id().map_err(|e| invalid(format!("{e:?}")))? != self.base_profile_id
            || self.adoption_anchor.daa_score < manifest.activation_daa
            || self.activation_daa >= manifest.dealer.enroll_until_daa
        {
            return Err(invalid("independent base P2 capability or original dealer lifetime"));
        }
        crate::palw_state_v2::moe3_award::gc2_confirmation::validate_minimal_source_activation_v1(
            manifest, self.activation_daa,
        )?;
        Ok(())
    }

    fn check_predecessor_fingerprints(&self, prior: &Params) -> Result<(), String> {
        if prior.palw_fast_final600.is_some() || prior.palw_exec_schedule.is_some() || prior.palw_tx_profile.is_some()
            || prior.genesis.hash != self.genesis || prior.consensus_params_id() != self.prior_params_id
            || prior.consensus_schedule_id() != self.prior_schedule_id
            || prior.consensus_identity_id() != self.prior_identity_id
        {
            return Err("MinimalGC2 requires its exact predecessor with no prior native cycle or schedule".into());
        }
        Ok(())
    }

    pub fn validate_against_params(&self, prior: &Params) -> Result<(), String> {
        self.validate_candidate(prior, None)
    }

    fn validate_candidate(&self, prior: &Params, tx: Option<TxProfile>) -> Result<(), String> {
        let base = prior.isolated_gc2_profile().ok_or("MinimalGC2 requires the installed isolated P2 capability")?;
        self.validate_for_profile(base.manifest()).map_err(|e| e.to_string())?;
        if self.is_t13_market_1() != tx.is_some_and(|profile| profile.t13_market_1.is_some()) {
            return Err("Minimal and EXEC_TX must select the same market rules".into());
        }
        if base.manifest().exec_annex.is_some_and(|a| tx.is_none_or(|p| p.id() != a.tx_profile || !p.matches_schedule(&self.schedule))) {
            return Err("EXEC annex requires its pinned TX policy at first adoption".into());
        }
        self.check_predecessor_fingerprints(prior)?;
        // Keep the authenticated P2 predecessor immutable. Evaluate only the
        // proposed schedule against the new cycle and its complete TX policy.
        let mut candidate = prior.clone();
        candidate.palw_tx_profile = tx;
        candidate.palw_fast_final600 = Some(self.profile);
        if !prior.is_paid_devnet() || base.public_activation().is_some() || base.minimal_activation().is_some()
            || self.activation_daa - self.adoption_anchor.daa_score > prior.mergeset_size_limit_history().upper_bound()
            || !candidate.palw_schedule_candidate_valid(&self.schedule)
        {
            return Err("MinimalGC2 differs from its exact predecessor or attempts to replace a native schedule".into());
        }
        Ok(())
    }

    /// Native acceptance checks the actual selected parent, never an RPC
    /// summary, supplied root, wall clock, or a later unaudited checkpoint.
    pub fn check_adoption_parent(&self, state: &PalwChainStateV2) -> io::Result<()> {
        self.validate()?;
        let at = state.last_point().ok_or_else(|| invalid("missing selected adoption parent"))?;
        if (at.block, at.daa_score, at.blue_score, state.state_root()) !=
            (self.adoption_anchor.block, self.adoption_anchor.daa_score,
                self.adoption_anchor.blue_score, self.adoption_anchor.palw_state)
        {
            return Err(invalid("selected activation parent does not match its exact native state"));
        }
        let manifest = state.gc2_protocol_manifest()?.ok_or_else(|| invalid("adoption parent lacks native P2 manifest"))?;
        self.validate_for_profile(&manifest)
    }

    pub fn id(&self) -> io::Result<Hash64> {
        self.validate()?;
        let domain = match self.version {
            WALLET_POSITION_VERSION => WALLET_DOMAIN,
            T13_MARKET_1_VERSION => MARKET_1_DOMAIN,
            _ => DOMAIN,
        };
        super::commitment(domain, self).map_err(|e| invalid(format!("{e:?}")))
    }

    pub fn from_json(bytes: &[u8]) -> io::Result<Self> {
        if bytes.is_empty() || bytes.len() > MAX_BYTES { return Err(invalid("empty or excessive JSON descriptor")); }
        let value: Self = serde_json::from_slice(bytes).map_err(invalid)?;
        let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(invalid)?;
        // Parsing serialized text, instead of to_value, preserves acceptance
        // of the existing u128 policy range. Only object keys are compared.
        let serialized = serde_json::to_vec(&value).map_err(invalid)?;
        let canonical = serde_json::from_slice(&serialized).map_err(invalid)?;
        known_json_fields(&raw, &canonical)?;
        value.validate()?;
        Ok(value)
    }

    pub fn load_pinned(path: &Path, sha256: &str) -> Result<Self, String> {
        let bytes = crate::config::gc2_input::read_pinned_bytes(path, sha256, MAX_BYTES)?;
        Self::from_json(&bytes).map_err(|e| e.to_string())
    }

    /// Read-only planning for the initial lease. Recompute the class commitment
    /// over the exact proposed terms. Never replace the caller's signed class.
    pub fn initial_lease_preview(&self, manifest: &IsolatedGc2Manifest) -> io::Result<serde_json::Value> {
        self.validate_for_profile(manifest)?;
        let (fault, failure, _) = crate::palw_state_v2::minimal_review::protected_court_row_sizes()?;
        let protected = fault.checked_add(failure).ok_or_else(|| invalid("Court reservation overflow"))?;
        let limit = self.profile.review.ok_or_else(|| invalid("missing review policy"))?.max_retained_bytes;
        Ok(serde_json::json!({
            "baseProfileId": self.base_profile_id,
            "activationId": self.id()?,
            "activationDaa": self.activation_daa,
            "adoptionAnchor": self.adoption_anchor,
            "minimalProfileId": self.profile.id(),
            "jobClass": self.profile.job_class,
            "admittedClassesPolicyId": self.profile.admitted_classes_policy_id(),
            "admittedResourcesPolicyId": self.profile.admitted_resources_policy_id(),
            "usesAdmittedClasses": self.profile.uses_admitted_classes(),
            "reviewLimitBytes": limit,
            "protectedCourtBytesPerJob": protected,
            "reviewShortfallBeforePreparationBytes": protected.saturating_sub(limit),
            "selectedParentChecked": false,
            "activationChecked": false,
        }))
    }

    pub fn view(&self) -> io::Result<serde_json::Value> {
        let mut view = serde_json::json!({
            "version": self.version, "activationId": self.id()?, "network": self.network,
            "genesis": self.genesis, "baseProfileId": self.base_profile_id,
            "activationDaa": self.activation_daa, "adoptionAnchor": self.adoption_anchor,
            "priorParamsId": self.prior_params_id, "priorScheduleId": self.prior_schedule_id,
            "priorIdentityId": self.prior_identity_id, "minimalProfileId": self.profile.id(),
            "carrierPolicyId": Params::fast_final600_schedule_id(&self.schedule),
            "jobClass": self.profile.job_class,
            "admittedClassesPolicyId": self.profile.admitted_classes_policy_id(),
            "admittedResourcesPolicyId": self.profile.admitted_resources_policy_id(),
            "canonicalBytes": borsh::object_length(self)?, "publicDeployment": false,
            "preActivationReplay": {
                "syncOnly": true, "requiresLocalFourDbAudit": true,
                "requiresFullSuffix": true, "acceptsPostActivationSnapshot": false
            },
        });
        if self.credits_miner_wallet() { view["minerPositionDestination"] = "wallet".into(); }
        append_recovery_capability(&mut view);
        Ok(view)
    }
}

/// Diagnostic only. Neither rendering a public descriptor nor accepting a
/// file supplies the process-local adoption required to restore a generation.
pub(super) fn append_recovery_capability(view: &mut serde_json::Value) {
    view["archivalRequired"] = false.into();
    view["prunedImportSupported"] = true.into();
    view["acceptsPostActivationSnapshot"] = true.into();
    view["postActivationRecovery"] = serde_json::json!({
        "inventoryVersion": 3, "requiresLocalFourDbAudit": true,
        "requiresIndependentPin": true, "requiresFullSuffix": true,
        "acceptsPeerCheckpoint": false, "requiresGenerationLocalWal": true,
        "requiresFreshAdoption": true, "transfer": "logicalPages",
        "sources": ["local", "https"]
    });
}

/// The optional v4/v5/v6/v7/v8 wrapper is itself digest-pinned. The embedded v2/v3
/// document still authenticates the existing MinimalGC2 descriptor and TX
/// policy. The extra rules are part of both consensus fingerprints.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MarketTrialFile {
    version: u16,
    release: TxEnvelope,
    market: crate::palw_state_v2::moe3_order::batch::Profile,
}

impl MarketTrialFile {
    fn check_listing_version(&self) -> Result<(), &'static str> {
        let value = &self.release.minimal;
        let tx = &self.release.tx;
        let market_1 = matches!(self.version, T13_MARKET_1_VERSION | WALLET_POSITION_VERSION);
        if !matches!(self.version, 4 | 5 | 6 | T13_MARKET_1_VERSION | WALLET_POSITION_VERSION)
            || market_1 && self.version != value.version
            || market_1 != value.is_t13_market_1() || market_1 != tx.t13_market_1.is_some() {
            return Err("market wrapper, TX and Minimal version disagree");
        }
        if market_1 {
            tx.check_market_1_book(value.network, value.genesis, &self.market)?;
        }
        if matches!(self.version, 6 | T13_MARKET_1_VERSION | WALLET_POSITION_VERSION) != self.market.listing.is_some() {
            return Err("only v6, v7 or v8 admits and requires the two-stage listing contract");
        }
        if self.version < 6 && (self.version == 5) != self.market.mdc.is_some_and(|m| m.rolling()) {
            return Err("v5 requires rolling MDC, v4 retains the original event journal");
        }
        Ok(())
    }
}

impl Params {
    pub fn install_isolated_policy_file(&mut self, path: &Path, pin: &str)
        -> Result<(IsolatedMinimalActivationV1, Option<TxProfile>), String>
    {
        let bytes = crate::config::gc2_input::read_pinned_bytes(path, pin, MAX_BYTES)?;
        let raw: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if !matches!(raw.get("version").and_then(|v| v.as_u64()), Some(4 | 5 | 6 | 7 | 8)) {
            let (value, tx) = parse_policy(&bytes).map_err(|e| e.to_string())?;
            if self.palw_batch_auction.is_some() {
                return Err("cannot replace installed batch rules with a legacy policy".into());
            }
            self.install_isolated_minimal_with_tx(value, tx)?;
            return Ok((value, tx));
        }
        let trial: MarketTrialFile = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let canonical = serde_json::to_value(&trial).map_err(|e| e.to_string())?;
        known_json_fields(&raw, &canonical).map_err(|e| e.to_string())?;
        let (value, tx) = parse_policy(&serde_json::to_vec(&trial.release).map_err(|e|e.to_string())?)
            .map_err(|e| e.to_string())?;
        trial.check_listing_version()?;
        let market = trial.market;
        let market_1 = value.is_t13_market_1();
        if !self.is_paid_devnet() || !market.valid() || market.activation_daa != value.activation_daa
            || !tx.is_some_and(|p| p.provisional && p.activation_daa == market.activation_daa
                && market.fits(p.market))
        {
            return Err("market trial requires a fresh paid Devnet and the matching provisional TX cut".into());
        }
        let burn = crate::config::params::ForkActivation::new(market.activation_daa);
        if self.palw_batch_auction.is_some() {
            if self.palw_batch_auction != Some(market) || self.palw_moe3_market_burn_v2 != Some(burn) {
                return Err("installed trial differs from pinned market or burn activation".into());
            }
            self.install_isolated_minimal_with_tx(value, tx)?;
            return Ok((value, tx));
        }
        if self.palw_moe3_market_burn_v2.is_some() || self.palw_tx_profile.is_some() {
            return Err("cannot reinterpret an existing burn fence or TX profile".into());
        }
        if market_1 {
            return self.install_isolated_terms(value, tx, Some(market)).map(|()| (value, tx));
        }
        let mut configured = self.clone();
        configured.install_isolated_minimal_with_tx(value, tx)?;
        configured.palw_moe3_market_burn_v2 = Some(burn);
        configured.palw_batch_auction = Some(market);
        configured.validate_palw_v2().map_err(|e| e.to_string())?;
        *self = configured;
        Ok((value, tx))
    }

    /// Only this first-addition descriptor can have installed the two fields.
    /// Removing these exact additions preserves every existing P2/capacity byte;
    /// the complete prior fingerprints are checked again before startup.
    pub(crate) fn without_isolated_minimal_activation(&self) -> Self {
        let mut prior = self.clone();
        #[cfg(feature = "private-integration-config")]
        if let Some(profile) = prior.isolated_gc2.filter(|p| p.minimal_activation().is_some()) {
            prior.palw_certified_successor_v4 = None;
            prior.isolated_gc2 = Some(profile.without_minimal_activation());
            // Only a new admitted-classes descriptor binds a V3 fence at
            // the same cut. Do not strip unrelated predecessor commitments.
            if let Some(stage) = profile.minimal_activation()
                && stage.profile.uses_admitted_classes()
                && prior.palw_resident_service_v3 == Some(stage.activation_daa) {
                prior.palw_resident_service_v3 = None;
            }
            prior.palw_fast_final600 = None;
            prior.palw_exec_schedule = None;
            if let Some(market) = prior.palw_batch_auction
                && prior.is_paid_devnet()
                && prior.palw_tx_profile.is_some_and(|tx| tx.activation_daa == market.activation_daa)
                && prior.palw_moe3_market_burn_v2 == Some(crate::config::params::ForkActivation::new(market.activation_daa))
            {
                prior.palw_batch_auction = None;
                prior.palw_moe3_market_burn_v2 = None;
            }
            prior.palw_tx_profile = None;
        }
        prior
    }

    pub(crate) fn validate_isolated_minimal_activation(&self) -> Result<(), String> {
        let Some(value) = self.isolated_gc2_profile().and_then(|p| p.minimal_activation()) else {
            if self.palw_tx_profile.is_some_and(|tx| self.mainnet_market_at(tx.activation_daa).is_none()) {
                return Err("EXEC_TX requires isolated MinimalGC2 or the exact Mainnet market and public P2".into());
            }
            return Ok(());
        };
        if self.palw_fast_final600 != Some(value.profile) || self.palw_exec_schedule != Some(value.schedule) {
            return Err("native MinimalGC2 policies differ from their immutable activation descriptor".into());
        }
        value.validate_candidate(&self.without_isolated_minimal_activation(), self.palw_tx_profile)
    }

    // W10 pins its generation *after* Minimal. Older paid manifests install
    // generation before P2, so it belongs to their original fingerprints.
    // This is only the inverse of that last installation, never a rule to
    // normalize consensus identities or to remove a historical generation.
    fn before_direct_marker_generation(&self) -> Result<Self, String> {
        let mut minimal = self.clone();
        if let Some(rules) = minimal.palw_tb1_generation.take()
            && !rules.valid(&minimal)
        {
            return Err("direct generation differs from its MinimalGC2 predecessor".into());
        }
        Ok(minimal)
    }

    /// Recover only the exact fully validated predecessor of this installed
    /// first-addition descriptor. Startup metadata migration uses this narrow
    /// projection; it cannot remove arbitrary active policy or waive old pins.
    pub fn validated_isolated_minimal_predecessor_v1(&self) -> Result<Option<Self>, String> {
        let Some(value) = self.isolated_gc2_profile().and_then(|p| p.minimal_activation()) else { return Ok(None) };
        self.validate_palw_v2().map_err(|e| format!("invalid native MinimalGC2 configuration: {e}"))?;
        let prior = if self.is_paid_devnet() && self.palw_tb1_direct.is_some() && self.palw_tb1_generation.is_some() {
            self.before_direct_marker_generation()?.without_isolated_minimal_activation()
        } else {
            self.without_isolated_minimal_activation()
        };
        value.validate_candidate(&prior, self.palw_tx_profile)?;
        prior.validate_palw_v2().map_err(|e| format!("invalid MinimalGC2 predecessor: {e}"))?;
        Ok(Some(prior))
    }

    /// Staged predecessor inspection needs the bare P2 manifest. Running a
    /// node or a paid CLI operation needs the complete initial binding.
    pub fn check_isolated_exec_annex_binding(&self) -> Result<(), String> {
        let Some(profile) = self.isolated_gc2_profile() else { return Ok(()) };
        let Some(annex) = profile.manifest().exec_annex else { return Ok(()) };
        if !profile.exec_annex_at(annex.activation_daa)
            || !self.palw_tx_profile_at(annex.activation_daa).is_some_and(|tx|
                tx.id() == annex.tx_profile && self.palw_exec_schedule.is_some_and(|schedule|
                    tx.matches_schedule(&schedule) && Params::fast_final600_schedule_id(&schedule) == annex.schedule_id))
        {
            return Err("GC2 EXEC annex requires the pinned initial MinimalGC2 TX activation".into());
        }
        Ok(())
    }

    pub fn install_isolated_minimal_activation(&mut self, value: IsolatedMinimalActivationV1) -> Result<(), String> {
        self.install_isolated_minimal_with_tx(value, None)
    }

    pub fn install_isolated_minimal_with_tx(&mut self, value: IsolatedMinimalActivationV1, tx: Option<TxProfile>) -> Result<(), String> {
        self.install_isolated_terms(value, tx, None)
    }

    // A v7/v8 first installation must validate the complete book, TX and
    // Minimal descriptor on the same prospective copy. No TX-only cut.
    fn install_isolated_terms(
        &mut self, value: IsolatedMinimalActivationV1, tx: Option<TxProfile>,
        market: Option<crate::palw_state_v2::moe3_order::batch::Profile>,
    ) -> Result<(), String> {
        #[cfg(not(feature = "private-integration-config"))]
        { let _ = (value, tx, market); Err("isolated MinimalGC2 activation requires the private integration capability".into()) }
        #[cfg(feature = "private-integration-config")]
        {
            let base = self.isolated_gc2.ok_or("MinimalGC2 requires an installed isolated P2 capability")?;
            if let Some(existing) = base.minimal_activation() {
                if existing != value || self.palw_tx_profile != tx { return Err("an installed MinimalGC2 activation cannot be replaced".into()); }
                return self.validate_palw_v2().map_err(|e| e.to_string());
            }
            self.validate_palw_v2().map_err(|e| format!("invalid MinimalGC2 predecessor: {e}"))?;
            value.validate_candidate(self, tx)?;
            let mut configured = self.clone();
            configured.isolated_gc2 = Some(base.with_minimal_activation(value).map_err(|e| e.to_string())?);
            if value.profile.uses_admitted_classes() {
                if configured.palw_resident_service_v3.is_some() {
                    return Err("admitted classes cannot replace a prior service contract".into());
                }
                configured.palw_resident_service_v3 = Some(value.activation_daa);
            }
            configured.palw_fast_final600 = Some(value.profile);
            configured.palw_exec_schedule = Some(value.schedule);
            configured.palw_tx_profile = tx;
            if value.is_t13_market_1() != market.is_some() {
                return Err("T13-MARKET-1 requires a pinned v7 or v8 market file at first installation".into());
            }
            if let Some(book) = market {
                configured.palw_moe3_market_burn_v2 = Some(crate::config::params::ForkActivation::new(book.activation_daa));
                configured.palw_batch_auction = Some(book);
            }
            configured.validate_palw_v2().map_err(|e| format!("invalid native MinimalGC2 configuration: {e}"))?;
            *self = configured;
            Ok(())
        }
    }
}

crate::palw_native_resource_v1::native_struct!(IsolatedMinimalActivationV1; version, network, genesis,
    base_profile_id, activation_daa, adoption_anchor, prior_params_id, prior_schedule_id, prior_identity_id, profile, schedule);

#[cfg(test)]
pub(crate) fn fixture() -> (super::profile::Gc2Profile, IsolatedMinimalActivationV1) {
    use crate::palw_tb1::stage_capacity::Resources;
    let h = Hash64::from_u64_word;
    let base = super::profile::fixture_minimal_profile(h(41));
    let mut profile = crate::palw_fast_final600::test_native_profile();
    profile.network = base.manifest().network;
    profile.activation_daa = 101;
    let schedule = SchedulePolicy {
        carrier_meter: crate::palw_unified_carrier_and_eligibility_v1::schedule::meter::CarrierMeter::fixture(),
        rate_clock: NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms: profile.origin_ms },
        history_blocks: 2, history_bytes_per_block: 8192, activation_daa: profile.activation_daa, generation: 1,
        purpose_domain: h(990), allocation_policy: crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::rank_pair_policy_id(),
        plan_anchor: h(991), max_plan_entries: 8, schedule_partition: Resources([1, 1, 1, 1, 1, 1_048_576]),
        credit_lifetime_daa: 10, permit_lifetime_slots: 2, publication_lead_slots: 0,
        exec_slot_mask: 0x5555_5555_5555_5555, max_schedule_slots: 3, max_reservation_changes: 1,
        carrier_network: [1;32], flow_cap: crate::palw_claim_admission_difficulty_v1::Cad1FlowVectorV1::from_array([100_000;10]),
    };
    profile.carrier_policy = Params::fast_final600_schedule_id(&schedule);
    profile.review.as_mut().unwrap().clock_policy = profile.carrier_policy;
    profile.retarget.as_mut().unwrap().clock_policy = profile.carrier_policy;
    let value = IsolatedMinimalActivationV1 {
        version: VERSION, network: base.manifest().network, genesis: base.manifest().genesis,
        base_profile_id: base.id(), activation_daa: profile.activation_daa,
        adoption_anchor: CapacityAnchorV1 { block: h(50), daa_score: 100, blue_score: 100, palw_state: h(51) },
        prior_params_id: kaspa_hashes::Hash::from_bytes([1;32]), prior_schedule_id: kaspa_hashes::Hash::from_bytes([2;32]),
        prior_identity_id: kaspa_hashes::Hash::from_bytes([3;32]), profile, schedule,
    };
    (base, value)
}

#[cfg(test)]
mod tests;

#[cfg(all(test, feature = "private-integration-config"))]
#[test]
fn marker_projection_rechecks_generation_before_removing_minimal() {
    let (base, mut value) = fixture();
    let mut p2 = crate::config::params::DEVNET_PARAMS;
    p2.genesis.hash = value.genesis;
    p2.isolated_gc2 = Some(base);
    value.prior_params_id = p2.consensus_params_id();
    value.prior_schedule_id = p2.consensus_schedule_id();
    value.prior_identity_id = p2.consensus_identity_id();
    let mut current = p2.clone();
    current.isolated_gc2 = Some(base.with_minimal_activation(value).unwrap());
    current.palw_fast_final600 = Some(value.profile);
    current.palw_exec_schedule = Some(value.schedule);
    let minimal = current.before_direct_marker_generation().unwrap();
    value.check_predecessor_fingerprints(&minimal.without_isolated_minimal_activation()).unwrap();
    // Matching pins alone must not suffice to project an unauthenticated rule.
    current.palw_tb1_generation = Some(serde_json::from_value(serde_json::json!({
        "prior_params": minimal.consensus_params_id(), "prior_schedule": minimal.consensus_schedule_id(),
        "genesis": value.genesis, "activation_daa": value.activation_daa + 1,
        "blue_after_result": [[110,130,150,170,190,210],[60,80,100,120,140,230],[240,260,280,300,320,340]],
        "daa_after_start": [[100,110],[112,120],[160,185]], "max_shift": 3
    })).unwrap());
    assert!(value.check_predecessor_fingerprints(&current.without_isolated_minimal_activation()).is_err());
    assert!(current.before_direct_marker_generation().is_err());
    assert!(current.validated_isolated_minimal_predecessor_v1().is_err());
    assert!(current.palw_tb1_generation.is_some());
}
