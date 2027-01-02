//! T12 PQ transition checks (RFC-0020 §12.7). The proposed profile is not a
//! network preset. This verifier neither mutates Params nor authorizes rollout.
//! All roots must come from the authenticated selected-parent view, never RPC
//! fields supplied by a transaction or the activation descriptor itself.
pub mod mainnet;
pub mod market;
mod native;
pub use native::NativePqV1;
pub mod precut;

use crate::{
    Hash64,
    config::{genesis::PALW_T12_GENESIS, params::Params},
    constants::TRANSIENT_BYTE_TO_MASS_FACTOR,
    header::Header,
    network::{NetworkId, NetworkType},
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_gc2::capacity_v1::CapacityAnchorV1,
    palw_state_v2::{PalwChainStateV2, moe3_order::check_pq_market_drain},
};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_hashes::Hash;
use misaka_pq_auth::governance_draft::transport::SEAT_BYTES;
use sha3::{Digest, Sha3_512};

/// Independent reconciliation of the accepted order history with payments.
/// Missing history is not an empty ledger. Frozen holdings are inventoried
/// separately and cannot be used to discharge an outstanding order.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct MarketCloseV1 {
    pub reconciliation: Hash64,
    pub open_orders: u64,
    pub unpaid_refunds: u64,
    pub unpaid_sales: u64,
    pub unsettled_legs: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct ParentInventoryV1 {
    pub anchor: CapacityAnchorV1,
    pub utxo_commitment: Hash64,
    pub evm_commitment: Hash64,
    pub prior_policy: Hash64,
    pub prior_policy_generation: u64,
    pub owner_registry: Hash64,
    pub key_generations: Hash64,
    pub migration: Hash64,
    pub frozen_assets: Hash64,
    pub outstanding_contracts: Hash64,
    pub market_close: Option<MarketCloseV1>,
    pub audited_code: Hash64,
    pub recovery_roster: Hash64,
    pub emergency_plan: Hash64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct PqFenceV1 {
    pub version: u16,
    pub network: Hash64,
    pub genesis: Hash64,
    pub activation_daa: u64,
    pub parent: ParentInventoryV1,
    pub prior_params: Hash,
    pub prior_schedule: Hash,
    pub next_params: Hash,
    pub next_schedule: Hash,
    pub next_policy: Hash64,
    pub suite_set: Hash64,
    pub policy_generation: u64,
    pub recovery_generation: u64,
}

// The digest is distinct from the two Params IDs and from per-platform
// distribution hashes. Do not put this digest back into its own preimage.
#[derive(Debug)]
pub struct CheckedFence {
    profile: crate::pq_accounts::LaunchRules,
    at: u64,
    network: Hash64,
    parent: ParentInventoryV1,
    parent_scheme: kaspa_muhash::MuHashScheme,
    id: Hash64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Phase {
    Historical,
    Cross(Hash64),
    Continued,
}

// RFC-0020 §12.7 requires an independently approved descriptor and digest.
// No T12 cut is currently pinned. These are review-time inputs, never runtime
// configuration, peer data or an observed tip.
#[derive(Clone, Copy)]
struct ApprovedCut {
    descriptor: PqFenceV1,
    approved_id: Hash64,
    launch: crate::pq_accounts::LaunchRules,
}

const APPROVED_T12_PQ_FENCE: Option<ApprovedCut> = None;

impl Params {
    /// One terminal step for the node and tools that report or sign for the
    /// running network. Historical override construction remains independent.
    pub fn validated_runtime_params(mut self) -> Result<Self, String> {
        install_approved_cut(&mut self).map_err(|e| format!("invalid T12 PQ launch profile: {e}"))?;
        mainnet::checked(&self).map_err(|e| format!("invalid Mainnet Falcon launch profile: {e}"))?;
        self.validate_palw_v1().map_err(|e| format!("network {} installs a PALW fence that does not validate: {e}", self.net))?;
        self.validate_palw_v2().map_err(|e| format!("network {} declares a PALW V2 mode that does not validate: {e}", self.net))?;
        self.check_market_1_supply(true).map_err(str::to_owned)?;
        Ok(self)
    }

    /// PQ is the terminal public layer of this release. A fork ID covers
    /// heights only, so the full runtime IDs must also agree from this cut.
    pub fn t12_pq_params_mismatch_at(&self, different_params: bool) -> Option<u64> {
        if !different_params || !self.is_palw_testnet12_genesis() || self.t12_pq_rules.is_none() {
            return None;
        }
        self.evm_pq_launch.map(|profile| profile.activation_daa)
    }

    /// Only the last, compiled T12 layer may be removed. Both fields remain
    /// part of the full parameters and are checked independently at startup.
    pub(super) fn before_t12_pq(&self) -> Self {
        let mut prior = self.clone();
        prior.evm_pq_launch = None;
        prior.t12_pq_rules = None;
        prior
    }
}

/// Called after all profile overrides, before ConfigBuilder exposes a network
/// identity or opens storage. Local settings cannot supply a cut or waive it.
fn install_approved_cut(params: &mut Params) -> Result<(), &'static str> {
    if !params.is_palw_testnet12_genesis() || params.is_paid_devnet() {
        return Ok(());
    }
    match APPROVED_T12_PQ_FENCE {
        None => checked_t12_fence(params).map(|_| ()),
        Some(cut) => cut.install(params),
    }
}

impl ApprovedCut {
    fn install(&self, params: &mut Params) -> Result<(), &'static str> {
        // Re-building an existing Config may already carry both fields. Do
        // not overwrite a partial, stale or locally substituted configuration.
        let pin = self.descriptor.rules_pin()?;
        match (params.evm_pq_launch, params.t12_pq_rules) {
            (None, None) => {}
            (Some(launch), Some(rules)) if launch == self.launch && rules == pin => {}
            _ => return Err("T12 PQ settings differ from approved launch"),
        }
        let prior = params.before_t12_pq();
        let mut target = prior.clone();
        target.evm_pq_launch = Some(self.launch);
        target.t12_pq_rules = Some(pin);
        self.descriptor.check(&prior, &target, self.approved_id)?;
        *params = target;
        Ok(())
    }
}

/// Resolve only the dedicated T12 cut. Isolated legacy launch rules on other
/// networks are handled by their existing validator.
pub fn checked_t12_fence(params: &Params) -> Result<Option<CheckedFence>, &'static str> {
    params.check_native_pq_v1()?;
    resolve_runtime_fence(params, APPROVED_T12_PQ_FENCE)
}

fn resolve_runtime_fence(params: &Params, approved: Option<ApprovedCut>) -> Result<Option<CheckedFence>, &'static str> {
    if !params.is_palw_testnet12_genesis() {
        return if params.t12_pq_rules.is_none() { Ok(None) } else { Err("T12 PQ commitment on another network") };
    }
    if params.evm_pq_launch.is_none() && params.t12_pq_rules.is_none() {
        if approved.is_some() && !params.is_paid_devnet() {
            return Err("runtime configuration is missing the approved T12 PQ fence");
        }
        return Ok(None);
    }
    if params.evm_pq_launch.is_none() || params.t12_pq_rules.is_none() {
        return Err("T12 requires a dedicated PQ fence; launch rules and the rules commitment are both required");
    }
    let ApprovedCut { descriptor, approved_id, launch } = approved.ok_or("T12 PQ fence has no independently approved descriptor")?;
    if Some(launch) != params.evm_pq_launch {
        return Err("T12 PQ settings differ from approved launch");
    }
    let prior = params.before_t12_pq();
    descriptor.check(&prior, params, approved_id).map(Some)
}

/// Lower bounds only. These do not reserve any capacity or include headers,
/// fee inputs, public keys, competing work, or verification cost.
#[derive(Debug, PartialEq, Eq)]
pub struct QuorumCost {
    pub quorum: u64,
    pub dual_signature_bytes: u64,
    pub dual_byte_mass: u64,
    pub dual_transient_mass: u64,
    /// None means even a signature-only carrier cannot relay as a single tx.
    /// Some is only a ceiling for all remaining fields, not relay approval.
    pub dual_remaining_bytes: Option<u64>,
    pub freeze_remaining_bytes: Option<u64>,
    pub freeze_carrier_bytes: u64,
}

pub fn quorum_cost(seats: usize, mass_per_byte: u64) -> Option<QuorumCost> {
    if !(4..=64).contains(&seats) || !(seats - 1).is_multiple_of(3) || mass_per_byte == 0 {
        return None;
    }
    let quorum = 2 * ((seats as u64 - 1) / 3) + 1;
    let dual_signature_bytes = quorum.checked_mul(misaka_pq_auth::account::SIGNATURE_PAIR_BYTES as u64)?;
    let freeze_carrier_bytes = 16 + quorum * SEAT_BYTES as u64;
    let relay = crate::palw_mode_v2::PALW_STANDARD_TX_BYTES;
    Some(QuorumCost {
        quorum,
        dual_signature_bytes,
        dual_byte_mass: dual_signature_bytes.checked_mul(mass_per_byte)?,
        dual_transient_mass: dual_signature_bytes.checked_mul(crate::constants::TRANSIENT_BYTE_TO_MASS_FACTOR)?,
        dual_remaining_bytes: relay.checked_sub(dual_signature_bytes),
        freeze_remaining_bytes: relay.checked_sub(freeze_carrier_bytes),
        freeze_carrier_bytes,
    })
}

/// Preflight only. Supply the exact ordinary carrier with its framing, fee
/// witnesses and change, excluding only the variable fragment bytes. This
/// does not authorize a new carrier kind or reserve any consensus capacity.
#[derive(Debug, PartialEq, Eq)]
pub struct RelayBudget {
    pub fragment_bytes: u64,
    pub minimum_carriers: u64,
}

pub fn relay_budget(params: &Params, framed: &crate::tx::Transaction, bytes: u64) -> Result<RelayBudget, &'static str> {
    use crate::{
        constants::TRANSIENT_BYTE_TO_MASS_FACTOR,
        mass::MassCalculator,
        palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS,
        palw_state_v2::{PALW_OBJECT_CHUNK_MAX_BYTES, PALW_OBJECT_CHUNK_MAX_COUNT},
    };
    if bytes == 0 || framed.inputs.is_empty() || framed.is_coinbase() || params.mass_per_tx_byte == 0 {
        return Err("invalid PQ relay inputs");
    }
    let base = MassCalculator::new_with_consensus_params(params).calc_non_contextual_masses(framed);
    let limit = PALW_MIRRORED_STANDARD_TX_MASS.min(params.max_block_mass);
    let compute = limit.checked_sub(base.compute_mass).ok_or("PQ framing exceeds compute mass")? / params.mass_per_tx_byte;
    let transient = limit.checked_sub(base.transient_mass).ok_or("PQ framing exceeds transient mass")? / TRANSIENT_BYTE_TO_MASS_FACTOR;
    let fragment_bytes = compute.min(transient).min(PALW_OBJECT_CHUNK_MAX_BYTES as u64);
    if fragment_bytes == 0 {
        return Err("no room for PQ fragment");
    }
    let minimum_carriers = bytes.div_ceil(fragment_bytes);
    if minimum_carriers > PALW_OBJECT_CHUNK_MAX_COUNT as u64 {
        return Err("PQ evidence exceeds the existing group limit");
    }
    Ok(RelayBudget { fragment_bytes, minimum_carriers })
}

fn roster_id(generation: u64, keys: &[[u8; 64]]) -> Hash64 {
    let mut digest = Sha3_512::new();
    digest.update(b"MISAKA/testnet-12/pq-recovery-roster/v1");
    digest.update(generation.to_le_bytes());
    digest.update((keys.len() as u64).to_le_bytes());
    for key in keys {
        digest.update(key);
    }
    Hash64::from_bytes(digest.finalize().into())
}

impl PqFenceV1 {
    /// Non-circular preimage for the consensus fingerprint. The launch
    /// profile itself is independently encoded by consensus_params_id.
    pub fn rules_pin(&self) -> Result<Hash64, &'static str> {
        let inputs = Self { next_params: Hash::default(), next_schedule: Hash::default(), ..*self };
        let bytes = borsh::to_vec(&inputs).map_err(|_| "invalid T12 PQ rules")?;
        Ok(Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/testnet-12/pq-rules/v1").chain_update(bytes).finalize().into()))
    }

    /// Candidate digest only. The expected digest must be pinned separately.
    pub fn id(&self) -> Result<Hash64, &'static str> {
        let bytes = borsh::to_vec(self).map_err(|_| "invalid T12 PQ descriptor")?;
        Ok(Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/testnet-12/pq-fence/v1").chain_update(bytes).finalize().into()))
    }

    /// Check the exact prior and target profiles, including every unrelated
    /// consensus setting. A GC2 or MAD2 cut cannot be bundled with this one.
    pub fn check(&self, prior: &Params, next: &Params, approved_id: Hash64) -> Result<CheckedFence, &'static str> {
        let at = self.activation_daa;
        let p = self.parent;
        let a = p.anchor;
        if self.version != 1
            || prior.net != NetworkId::with_suffix(NetworkType::Testnet, 12)
            || prior.is_paid_devnet()
            || next.is_paid_devnet()
            || self.genesis != PALW_T12_GENESIS.hash
            || prior.genesis.hash != self.genesis
            || next.genesis.hash != self.genesis
            || prior.net != next.net
            || self.network != palw_network_domain_v2_for(b"testnet-12", Some(self.genesis))
        {
            return Err("wrong T12 PQ version, network or genesis");
        }
        // The compiled cut is applied last. An anchor before any installed
        // predecessor cannot attest that predecessor's selected state.
        let earlier = [
            prior.palw_mad2_first.map(|v| v.activation_daa),
            prior.palw_public_court.map(|v| v.activation_daa),
            prior.palw_public_gc2.map(|v| v.manifest().activation_daa),
            prior.palw_public_gc2.and_then(|v| v.public_minimal_activation()).map(|v| v.activation_daa),
            prior.palw_common_role_release_v2.map(|v| v.activation_daa),
            prior.palw_tb1_generation.map(|v| v.activation_daa),
            prior.palw_first_lead_t12.map(|v| v.activation_daa),
            prior.palw_t12_model_authority.map(|v| v.activation_daa),
            prior.palw_batch_auction.map(|v| v.activation_daa),
            prior.palw_moe3_burn_only.filter(|f| *f != super::ForkActivation::never()).map(|f| f.daa_score()),
        ];
        if at == u64::MAX
            || a.daa_score >= at
            || earlier.into_iter().flatten().any(|daa| daa > a.daa_score)
            || a.blue_score == u64::MAX
            || !prior.is_pq_active(a.daa_score)
            || !prior.is_evm_active(a.daa_score)
            || prior.evm_pq_launch.is_some()
            || prior.t12_pq_rules.is_some()
            || prior.fence_schedule_v1().contains(&at)
            || prior.palw_annual_catalog_activations_v1().contains(&at)
            || prior.palw_fences_v1().iter().any(|(_, f)| f.is_some_and(|f| f.daa_score() == at))
        {
            return Err("invalid or overlapping T12 PQ boundary");
        }
        if [
            a.block,
            a.palw_state,
            p.utxo_commitment,
            p.evm_commitment,
            p.prior_policy,
            p.owner_registry,
            p.key_generations,
            p.migration,
            p.frozen_assets,
            p.outstanding_contracts,
            p.audited_code,
            p.recovery_roster,
            p.emergency_plan,
            self.next_policy,
            self.suite_set,
        ]
        .contains(&Hash64::default())
            || p.prior_policy == self.next_policy
        {
            return Err("missing T12 PQ inventory or unchanged policy");
        }
        let close = p.market_close.ok_or("legacy market history is unavailable")?;
        if close.reconciliation == Hash64::default()
            || [close.open_orders, close.unpaid_refunds, close.unpaid_sales, close.unsettled_legs].iter().any(|&n| n != 0)
        {
            return Err("legacy orders must settle before the PQ transition");
        }
        let profile = next.evm_pq_launch.ok_or("missing target PQ rules")?;
        profile.validate_pins()?;
        // This verifier is for the next T12 adoption only. Historical V1
        // validation and native-only UTXO profiles do not pass through it.
        let falcon = profile.falcon.ok_or("T12 adoption requires ordinary Falcon spending")?;
        if falcon.genesis != self.genesis || falcon.generation != self.policy_generation {
            return Err("Falcon schedule differs from the approved genesis or policy generation");
        }
        if roster_id(profile.recovery_generation, profile.recovery_roster) != p.recovery_roster {
            return Err("recovery roster does not match the enrollment snapshot");
        }
        let cost = quorum_cost(profile.recovery_roster.len(), next.mass_per_tx_byte).ok_or("invalid PQ quorum cost")?;
        if cost.freeze_carrier_bytes.checked_mul(next.mass_per_tx_byte).is_none_or(|m| m >= next.max_block_mass) {
            return Err("existing freeze carrier exceeds byte budget");
        }
        // V1 requires all votes in one block. This excludes the seat index,
        // framing, fee transaction and reservations, which need separate checks.
        let recovery_signature_mass = cost
            .quorum
            .checked_mul((SEAT_BYTES - 1) as u64)
            .and_then(|bytes| bytes.checked_mul(TRANSIENT_BYTE_TO_MASS_FACTOR))
            .ok_or("PQ recovery signature mass overflow")?;
        if recovery_signature_mass > next.max_block_mass {
            return Err("PQ recovery signatures exceed one block's transient mass budget");
        }
        let mut expected = prior.clone();
        expected.evm_pq_launch = Some(profile);
        expected.t12_pq_rules = Some(self.rules_pin()?);
        if profile.activation_daa != at
            || profile.recovery_generation != self.recovery_generation
            || next.t12_pq_rules != expected.t12_pq_rules
            || p.prior_policy_generation.checked_add(1) != Some(self.policy_generation)
            || self.policy_generation == u64::MAX
            || self.recovery_generation == u64::MAX
            || prior.consensus_params_id() != self.prior_params
            || prior.consensus_schedule_id() != self.prior_schedule
            || next.consensus_params_id() != self.next_params
            || next.consensus_schedule_id() != self.next_schedule
            || self.prior_params == self.next_params
            || self.prior_schedule == self.next_schedule
            || expected.consensus_params_id() != self.next_params
            || expected.consensus_schedule_id() != self.next_schedule
        {
            return Err("T12 PQ predecessor or target mismatch");
        }
        let id = self.id()?;
        if id != approved_id {
            return Err("PQ fence differs from the independently pinned descriptor");
        }
        let parent_scheme = prior.utxo_commitment_scheme_at(a.daa_score);
        Ok(CheckedFence { profile, at, network: self.network, parent: p, parent_scheme, id })
    }
}

/// Local capability for one transition. It is neither a peer-supplied
/// certificate nor a source of launch parameters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CheckedStep {
    anchor: CapacityAnchorV1,
    child: crate::palw_state_v2::PalwBlockContextV2,
    network: Hash64,
    profile: crate::pq_accounts::LaunchRules,
    id: Hash64,
}

impl CheckedStep {
    pub(crate) fn insertion(
        self,
        state: &PalwChainStateV2,
        point: &crate::palw_state_v2::PalwBlockContextV2,
        profile: Option<crate::pq_accounts::LaunchRules>,
    ) -> Result<Option<crate::pq_accounts::Adoption>, &'static str> {
        let a = self.anchor;
        let route = state.kernel_route_state_v1().ok_or("missing PQ adoption route")?;
        if profile != Some(self.profile)
            || *point != self.child
            || route.header.policy.network_domain != self.network.as_bytes()
            || state.last_point().map(|p| (p.block, p.daa_score, p.blue_score)) != Some((a.block, a.daa_score, a.blue_score))
            || state.state_root() != a.palw_state
        {
            return Err("PQ transition was prepared on a different branch or profile");
        }
        let receipt = route.pq_t12_receipt().map_err(|_| "invalid PQ receipt")?;
        if a.daa_score >= self.profile.activation_daa {
            return (receipt == Some(self.id)).then_some(None).ok_or("missing PQ receipt");
        }
        if receipt.is_some() {
            return Err("repeated PQ adoption");
        }
        Ok(Some((self.network, self.id, self.profile.activation_daa, a.block, a.palw_state, point.block)))
    }
}

impl CheckedFence {
    /// Resolve the inventory only for a crossing. Historical replay and
    /// continuation both authenticate the selected branch directly.
    pub fn prepare_candidate_step(
        &self,
        header: &Header,
        state: &PalwChainStateV2,
        child: crate::palw_state_v2::PalwBlockContextV2,
        inventory: impl FnOnce() -> Result<ParentInventoryV1, &'static str>,
    ) -> Result<Option<CheckedStep>, &'static str> {
        let (phase, anchor) = self.checked_candidate_parent(header, state, child.daa_score, inventory)?;
        if matches!(phase, Phase::Historical) {
            return Ok(None);
        }
        self.checked_child_step(anchor, header, child).map(Some)
    }

    /// Local admission and template preview can authenticate the same parent
    /// and rule clock before a real child hash exists. Only a real block can
    /// obtain a CheckedStep and write the adoption receipt.
    pub fn check_candidate_parent(
        &self,
        header: &Header,
        state: &PalwChainStateV2,
        candidate_daa: u64,
        inventory: impl FnOnce() -> Result<ParentInventoryV1, &'static str>,
    ) -> Result<Phase, &'static str> {
        self.checked_candidate_parent(header, state, candidate_daa, inventory).map(|(phase, _)| phase)
    }

    fn checked_candidate_parent(
        &self,
        header: &Header,
        state: &PalwChainStateV2,
        candidate_daa: u64,
        inventory: impl FnOnce() -> Result<ParentInventoryV1, &'static str>,
    ) -> Result<(Phase, CapacityAnchorV1), &'static str> {
        let anchor = self.selected_anchor(header, state)?;
        if candidate_daa < anchor.daa_score || candidate_daa == u64::MAX {
            return Err("invalid child DAA");
        }
        self.check_retained_receipt(anchor.daa_score, state)?;
        if self.requires_adoption(anchor.daa_score) {
            return Ok((Phase::Continued, anchor));
        }
        if !self.requires_adoption(candidate_daa) {
            return Ok((Phase::Historical, anchor));
        }
        if anchor != self.parent.anchor {
            return Err("PQ adoption selected parent changed");
        }
        let phase = self.check_selected_transition(header, state, &inventory()?, candidate_daa)?;
        Ok((phase, anchor))
    }

    pub fn requires_adoption(&self, daa_score: u64) -> bool {
        daa_score >= self.at
    }

    /// The caller authenticates the stored root against its existing replay
    /// or restore context. Cache contents cannot supply the approved fence ID.
    pub fn check_retained_state(&self, header: &Header, state: &PalwChainStateV2) -> Result<(), &'static str> {
        self.selected_anchor(header, state)?;
        self.check_retained_receipt(header.daa_score, state)
    }

    /// Only for cold start and authenticated snapshot installation. Never
    /// walk the registry on every template, delta or selected-chain step.
    pub fn check_restored_registry(&self, state: &PalwChainStateV2) -> Result<(), &'static str> {
        let daa = state.last_point().ok_or("missing restored T12 point")?.daa_score;
        self.check_retained_receipt(daa, state)?;
        if let Some(route) = state.kernel_route_state_v1() {
            route.check_first_falcon_registry(&self.profile, daa).map_err(|_| "T12 restored authority differs from profile")?;
        }
        Ok(())
    }

    fn check_retained_receipt(&self, daa_score: u64, state: &PalwChainStateV2) -> Result<(), &'static str> {
        let receipt = if state.kernel_route_state_v1().is_some() { self.selected_receipt(state)? } else { None };
        if self.requires_adoption(daa_score) {
            return (receipt == Some(self.id)).then_some(()).ok_or("wrong or missing parent PQ receipt");
        }
        if receipt.is_some() {
            return Err("premature PQ receipt");
        }
        Ok(())
    }

    pub fn prepare_step(
        &self,
        header: &Header,
        state: &PalwChainStateV2,
        observed: &ParentInventoryV1,
        child: crate::palw_state_v2::PalwBlockContextV2,
    ) -> Result<Option<CheckedStep>, &'static str> {
        if matches!(self.check_selected_transition(header, state, observed, child.daa_score)?, Phase::Historical) {
            return Ok(None);
        }
        self.checked_child_step(observed.anchor, header, child).map(Some)
    }

    fn checked_child_step(
        &self,
        anchor: CapacityAnchorV1,
        header: &Header,
        child: crate::palw_state_v2::PalwBlockContextV2,
    ) -> Result<CheckedStep, &'static str> {
        if child.block == Hash64::default() || child.block == header.hash || child.blue_score <= header.blue_score {
            return Err("invalid PQ child point");
        }
        Ok(CheckedStep { anchor, child, network: self.network, profile: self.profile, id: self.id })
    }

    fn selected_anchor(&self, header: &Header, state: &PalwChainStateV2) -> Result<CapacityAnchorV1, &'static str> {
        let last = state.last_point().ok_or("missing PQ selected parent state")?;
        if crate::hashing::header::hash(header) != header.hash
            || (header.hash, header.daa_score, header.blue_score) != (last.block, last.daa_score, last.blue_score)
        {
            return Err("PQ selected parent differs from the observed state");
        }
        Ok(CapacityAnchorV1 {
            block: last.block,
            daa_score: last.daa_score,
            blue_score: last.blue_score,
            palw_state: state.state_root(),
        })
    }

    fn selected_receipt(&self, state: &PalwChainStateV2) -> Result<Option<Hash64>, &'static str> {
        let route = state.kernel_route_state_v1().ok_or("missing PQ authority state")?;
        if route.header.policy.network_domain != self.network.as_bytes() {
            return Err("PQ authority state or network differs");
        }
        let Some((_, id, at, parent, root, _)) = route.pq_t12_adoption().map_err(|_| "malformed T12 PQ receipt")? else {
            return Ok(None);
        };
        if (at, parent, root) != (self.at, self.parent.anchor.block, self.parent.anchor.palw_state) {
            return Err("PQ receipt differs from the approved crossing");
        }
        Ok(Some(id))
    }

    /// Compare the executed commitments observed by the caller with both
    /// the selected header and the fixed crossing descriptor. These two
    /// observations are only part of the authenticated inventory.
    pub fn check_crossing_commitments(&self, header: &Header, utxo: Hash64, evm: Hash64) -> Result<(), &'static str> {
        if header.hash != self.parent.anchor.block
            || header.version < crate::constants::EVM_HEADER_VERSION
            || header.utxo_commitment != utxo
            || self.parent.utxo_commitment != utxo
            || header.evm_commitment_root != evm
            || self.parent.evm_commitment != evm
        {
            return Err("PQ selected parent commitments differ");
        }
        Ok(())
    }

    /// Use the actual result of archival replay. Presence of a report for a
    /// matching block is insufficient when its reconciliation digest differs.
    pub fn check_archived_market(&self, state: &PalwChainStateV2, observed: MarketCloseV1) -> Result<(), &'static str> {
        if Some(observed) != self.parent.market_close {
            return Err("T12 PQ archival market reconciliation differs");
        }
        check_pq_market_drain(state)
    }

    /// Evaluate each branch independently. The receipt belongs in reversible
    /// state. An activation observed on a detached branch is never sufficient.
    pub fn check_selected_transition(
        &self,
        header: &Header,
        state: &PalwChainStateV2,
        observed: &ParentInventoryV1,
        child_daa: u64,
    ) -> Result<Phase, &'static str> {
        if self.selected_anchor(header, state)? != observed.anchor {
            return Err("PQ selected parent differs from the observed state");
        }
        let phase = self.phase(observed, self.selected_receipt(state)?, child_daa)?;
        if matches!(phase, Phase::Cross(_)) {
            self.check_crossing_commitments(header, observed.utxo_commitment, observed.evm_commitment)?;
            state
                .kernel_route_state_v1()
                .ok_or("missing PQ authority state")?
                .check_t12_occupancy(self.profile.legacy_reserved, self.profile.contracts)
                .map_err(|_| "PQ address occupied by an old right or contract")?;
            check_pq_market_drain(state)?;
        }
        Ok(phase)
    }

    fn phase(&self, parent: &ParentInventoryV1, parent_receipt: Option<Hash64>, child_daa: u64) -> Result<Phase, &'static str> {
        let old = parent.anchor.daa_score;
        if child_daa < old || child_daa == u64::MAX {
            return Err("invalid child DAA");
        }
        if old >= self.at {
            return (parent_receipt == Some(self.id)).then_some(Phase::Continued).ok_or("wrong or missing parent PQ receipt");
        }
        if parent_receipt.is_some() {
            return Err("premature PQ receipt");
        }
        if child_daa < self.at {
            return Ok(Phase::Historical);
        }
        if *parent != self.parent {
            return Err("PQ adoption parent or inventory changed");
        }
        Ok(Phase::Cross(self.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::params::palw_t12_shipped_params, pq_accounts::LaunchRules};

    #[test]
    fn pq_quorum_cost_uses_real_pair_sizes_and_fails_on_overflow() {
        let p = palw_t12_shipped_params();
        let c = quorum_cost(4, p.mass_per_tx_byte).unwrap();
        assert_eq!((c.quorum, c.dual_signature_bytes, c.freeze_carrier_bytes), (3, 103257, 89395));
        assert_eq!(c.dual_transient_mass, 413028);
        assert_eq!(c.dual_remaining_bytes, Some(16743));
        assert_eq!(c.freeze_remaining_bytes, Some(30605));
        let seven = quorum_cost(7, 1).unwrap();
        assert_eq!(seven.dual_signature_bytes, 172095);
        assert_eq!(seven.dual_transient_mass, 688380);
        assert_eq!((seven.dual_remaining_bytes, seven.freeze_remaining_bytes), (None, None));
        // Exact ordinary dual-input witness length. This is a mass fixture
        // only, with no executable authorization or synthetic ledger credit.
        use crate::tx::{Transaction, TransactionInput, TransactionOutpoint};
        let calc = crate::mass::MassCalculator::new_with_consensus_params(&p);
        let witness = crate::pq_accounts::native::MAX_WITNESS_BYTES;
        for bytes in [c.dual_signature_bytes, c.freeze_carrier_bytes, seven.dual_signature_bytes, seven.freeze_carrier_bytes] {
            let tx = Transaction::new(
                0,
                vec![TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(1), 0), vec![0; witness], 0, 2)],
                vec![],
                0,
                crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                vec![0; bytes as usize],
            );
            let masses = calc.calc_non_contextual_masses(&tx);
            assert!(masses.transient_mass > crate::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS);
            eprintln!("carrier={bytes} witness={witness} compute={} transient={}", masses.compute_mass, masses.transient_mass);
        }
        assert!(quorum_cost(5, 1).is_none());
        assert!(quorum_cost(4, u64::MAX).is_none());
        let frame = Transaction::new(
            0,
            vec![TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(1), 0), vec![0; witness], 0, 2)],
            vec![],
            0,
            crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![],
        );
        for (bytes, count) in [
            (c.dual_signature_bytes, 2),
            (c.freeze_carrier_bytes, 2),
            (seven.dual_signature_bytes, 3),
            (seven.freeze_carrier_bytes, 2),
        ] {
            let budget = relay_budget(&p, &frame, bytes).unwrap();
            assert_eq!(budget.minimum_carriers, count);
            eprintln!("carrier={bytes} max_fragment={} min_parts={count}", budget.fragment_bytes);
        }
        let cap = relay_budget(&p, &frame, 1).unwrap().fragment_bytes;
        assert_eq!(relay_budget(&p, &frame, cap).unwrap().minimum_carriers, 1);
        assert_eq!(relay_budget(&p, &frame, cap + 1).unwrap().minimum_carriers, 2);
        assert!(relay_budget(&p, &frame, u64::MAX).is_err());
        assert!(relay_budget(&p, &frame, 0).is_err());
        eprintln!("T12 preset: byte mass {} / {} before non-signature costs", c.dual_byte_mass, p.max_block_mass);
    }

    fn fixture() -> (PqFenceV1, Params, Params) {
        fixture_with_recovery_roster(&[[1; 64], [2; 64], [3; 64], [4; 64]])
    }

    fn fixture_with_recovery_roster(recovery_roster: &'static [[u8; 64]]) -> (PqFenceV1, Params, Params) {
        fixture_after(palw_t12_shipped_params(), recovery_roster)
    }

    fn fixture_after(prior: Params, recovery_roster: &'static [[u8; 64]]) -> (PqFenceV1, Params, Params) {
        let at = 9_000_013;
        let mut next = prior.clone();
        next.evm_pq_launch = Some(LaunchRules {
            falcon: Some(crate::pq_accounts::FalconSchedule {
                genesis: prior.genesis.hash,
                generation: 1,
                suite: 42,
                register_from: at + 1,
                spend_from: at + 2,
            }),
            activation_daa: at,
            slh_verify_gas: 100.try_into().unwrap(),
            contracts: &[],
            legacy_reserved: &[],
            recovery_roster,
            recovery_generation: 1,
        });
        let h = Hash64::from_u64_word;
        let mut stage = PqFenceV1 {
            version: 1,
            network: palw_network_domain_v2_for(b"testnet-12", Some(prior.genesis.hash)),
            genesis: prior.genesis.hash,
            activation_daa: at,
            parent: ParentInventoryV1 {
                anchor: CapacityAnchorV1 { block: h(1), daa_score: at - 1, blue_score: 8, palw_state: h(2) },
                utxo_commitment: h(3),
                evm_commitment: h(4),
                prior_policy: h(5),
                prior_policy_generation: 0,
                owner_registry: h(6),
                key_generations: h(22),
                migration: h(7),
                frozen_assets: h(8),
                outstanding_contracts: h(9),
                market_close: Some(MarketCloseV1 {
                    reconciliation: h(23),
                    open_orders: 0,
                    unpaid_refunds: 0,
                    unpaid_sales: 0,
                    unsettled_legs: 0,
                }),
                audited_code: h(10),
                recovery_roster: roster_id(1, next.evm_pq_launch.unwrap().recovery_roster),
                emergency_plan: h(12),
            },
            prior_params: prior.consensus_params_id(),
            prior_schedule: prior.consensus_schedule_id(),
            next_params: next.consensus_params_id(),
            next_schedule: next.consensus_schedule_id(),
            next_policy: h(13),
            suite_set: h(14),
            policy_generation: 1,
            recovery_generation: 1,
        };
        next.t12_pq_rules = Some(stage.rules_pin().unwrap());
        stage.next_params = next.consensus_params_id();
        (stage, prior, next)
    }

    #[test]
    fn falcon_descriptor_rejects_rehashed_foreign_schedules() {
        let (stage, prior, next) = fixture();
        let f = next.evm_pq_launch.unwrap().falcon.unwrap();
        use crate::pq_accounts::FalconSchedule;
        for wrong in [
            None,
            Some(FalconSchedule { generation: f.generation + 1, ..f }),
            Some(FalconSchedule { genesis: Hash64::from_u64_word(123), ..f }),
            Some(FalconSchedule { register_from: stage.activation_daa - 1, ..f }),
            Some(FalconSchedule { register_from: f.spend_from, ..f }),
            Some(FalconSchedule { suite: 0, ..f }),
        ] {
            let mut target = next.clone();
            target.evm_pq_launch.as_mut().unwrap().falcon = wrong;
            let changed =
                PqFenceV1 { next_params: target.consensus_params_id(), next_schedule: target.consensus_schedule_id(), ..stage };
            assert!(changed.check(&prior, &target, changed.id().unwrap()).is_err());
        }
        let mut other = next.clone();
        other.evm_pq_launch.as_mut().unwrap().falcon = Some(FalconSchedule { suite: f.suite + 1, ..f });
        assert_ne!(other.consensus_params_id(), next.consensus_params_id());
        assert!(stage.check(&prior, &other, stage.id().unwrap()).is_err());
    }

    #[test]
    fn compiled_cut_installs_both_fields_atomically_and_binds_the_exact_profile() {
        let (descriptor, mut params, next) = fixture();
        let before = (params.consensus_params_id(), params.consensus_schedule_id());
        install_approved_cut(&mut params).unwrap();
        assert_eq!((params.consensus_params_id(), params.consensus_schedule_id()), before);
        let cut = ApprovedCut { descriptor, approved_id: descriptor.id().unwrap(), launch: next.evm_pq_launch.unwrap() };
        let bad = ApprovedCut { approved_id: Hash64::default(), ..cut };
        assert!(bad.install(&mut params).is_err());
        assert_eq!((params.consensus_params_id(), params.consensus_schedule_id()), before);
        assert!(params.evm_pq_launch.is_none() && params.t12_pq_rules.is_none());
        cut.install(&mut params).unwrap();
        cut.install(&mut params).unwrap();
        assert_eq!(params.consensus_params_id(), next.consensus_params_id());
        assert_eq!(params.consensus_schedule_id(), next.consensus_schedule_id());
        params.t12_pq_rules = None;
        assert!(cut.install(&mut params).is_err());
        assert!(params.t12_pq_rules.is_none());
        params.t12_pq_rules = Some(Hash64::default());
        assert!(cut.install(&mut params).is_err());
        assert_eq!(params.t12_pq_rules, Some(Hash64::default()));
    }

    #[test]
    fn runtime_validation_preserves_unarmed_profiles_and_rejects_retired_rules() {
        let t12 = palw_t12_shipped_params();
        for params in [t12.clone(), Params::from(NetworkId::new(NetworkType::Mainnet))] {
            let old = (params.consensus_params_id(), params.consensus_schedule_id(), params.consensus_identity_id());
            let ready = params.validated_runtime_params().unwrap();
            assert_eq!(old, (ready.consensus_params_id(), ready.consensus_schedule_id(), ready.consensus_identity_id()));
            assert_eq!(ready.t12_pq_params_mismatch_at(true), None);
        }
        let mut retired = t12;
        retired.palw_fork_choice =
            Some(crate::palw_chain_weight::PalwChainWeightParamsV1 { penalty_sompi_per_pwu: 1, immature_bound_permille: 10 });
        assert!(retired.validated_runtime_params().is_err());
    }

    #[test]
    fn pq_after_mad2_keeps_historical_ids_and_rejects_stale_peers_only_at_the_cut() {
        use crate::fork_id_v1::{evaluate_fork_id_v1, fork_id_gate_fences_v1, fork_id_v1};
        let (original, first) = crate::palw_tb1::mad2_first::fixture();
        let mut enrolled = original.clone();
        enrolled.install_mad2_first_activation(first).unwrap();
        let (stage, prior, next) = fixture_after(enrolled, &[[1; 64], [2; 64], [3; 64], [4; 64]]);
        let at = stage.activation_daa;
        let cut = ApprovedCut { descriptor: stage, approved_id: stage.id().unwrap(), launch: next.evm_pq_launch.unwrap() };
        let mut installed = prior.clone();
        assert!(resolve_runtime_fence(&installed, Some(cut)).is_err());
        cut.install(&mut installed).unwrap();
        assert!(resolve_runtime_fence(&installed, Some(cut)).unwrap().is_some());
        installed.validate_public_predecessor_pins().unwrap();
        assert_eq!(installed.consensus_params_id(), next.consensus_params_id());
        assert_eq!(installed.consensus_identity_id(), original.consensus_identity_id());
        assert_eq!(installed.consensus_params_id_at_role_cut(first.activation_daa - 1), original.consensus_params_id());
        assert_eq!(installed.consensus_params_id_at_role_cut(first.activation_daa), prior.consensus_params_id());
        assert_eq!(installed.consensus_params_id_at_role_cut(at - 1), prior.consensus_params_id());
        assert_eq!(installed.consensus_params_id_at_role_cut(at), next.consensus_params_id());
        assert!(fork_id_gate_fences_v1(&installed).contains(&at));
        let refuses = |local: &Params, peer: &Params, daa| {
            let remote = fork_id_v1(peer, daa);
            evaluate_fork_id_v1(local, daa, remote.fired.as_bytes().as_slice(), remote.next).refuses()
        };
        assert!(!refuses(&installed, &prior, at - 1));
        assert!(!refuses(&prior, &installed, at - 1));
        assert!(refuses(&installed, &prior, at));
        assert!(!refuses(&installed, &next, at));
        let mut other = next.clone();
        other.t12_pq_rules = Some(Hash64::from_u64_word(901));
        assert_eq!(fork_id_v1(&other, at).fired, fork_id_v1(&installed, at).fired);
        assert_ne!(other.consensus_params_id(), installed.consensus_params_id());
        assert_eq!(installed.t12_pq_params_mismatch_at(true), Some(at));
        assert_eq!(installed.t12_pq_params_mismatch_at(false), None);
        assert_eq!(prior.t12_pq_params_mismatch_at(true), None);
        assert!(resolve_runtime_fence(&other, Some(cut)).is_err());
        // Fixture installation must never turn into a production approval.
        assert!(installed.clone().validated_runtime_params().is_err());
        installed.palw_mad2_first_predecessor = None;
        assert!(installed.validate_public_predecessor_pins().is_err());
    }

    #[test]
    fn pq_parent_must_have_crossed_each_installed_predecessor() {
        let (mut prior, first) = crate::palw_tb1::mad2_first::fixture();
        prior.install_mad2_first_activation(first).unwrap();
        let (mut stage, prior, mut next) = fixture_after(prior, &[[1; 64], [2; 64], [3; 64], [4; 64]]);
        stage.parent.anchor.daa_score = first.activation_daa - 1;
        next.t12_pq_rules = Some(stage.rules_pin().unwrap());
        stage.next_params = next.consensus_params_id();
        assert!(matches!(stage.check(&prior, &next, stage.id().unwrap()), Err("invalid or overlapping T12 PQ boundary")));
    }

    #[test]
    fn pq_inventory_must_be_captured_after_the_model_authority_cut() {
        use crate::palw_tb1::mad2_profile::t12::Fence;
        let (mut prior, first) = crate::palw_tb1::mad2_first::fixture();
        prior.install_mad2_first_activation(first).unwrap();
        let roster: &[[u8; 64]] = &[[1; 64], [2; 64], [3; 64], [4; 64]];
        let (stage, _, _) = fixture_after(prior.clone(), roster);
        let authority = Fence {
            genesis: prior.genesis.hash,
            activation_daa: stage.parent.anchor.daa_score,
            prior_params: prior.consensus_params_id(),
            prior_schedule: prior.consensus_schedule_id(),
        };
        assert!(authority.valid(&prior));
        prior.palw_t12_model_authority = Some(authority);

        let (mut stage, prior, mut next) = fixture_after(prior, roster);
        assert!(stage.check(&prior, &next, stage.id().unwrap()).is_ok());

        stage.parent.anchor.daa_score = authority.activation_daa - 1;
        next.t12_pq_rules = Some(stage.rules_pin().unwrap());
        stage.next_params = next.consensus_params_id();
        assert!(matches!(stage.check(&prior, &next, stage.id().unwrap()), Err("invalid or overlapping T12 PQ boundary")));
    }

    #[test]
    fn normal_t12_config_refuses_unpinned_pq_even_with_matching_params() {
        let (descriptor, prior, next) = fixture();
        assert!(matches!(checked_t12_fence(&prior), Ok(None)));
        assert!(descriptor.check(&prior, &next, descriptor.id().unwrap()).is_ok());
        assert!(matches!(checked_t12_fence(&next), Err("T12 PQ fence has no independently approved descriptor")));
        assert!(next.validate_palw_v2().is_err());
        let mut launch_only = next;
        launch_only.t12_pq_rules = None;
        assert!(checked_t12_fence(&launch_only).is_err());
        assert!(launch_only.validate_palw_v2().is_err());
    }

    #[test]
    fn pq_fence_rejects_rosters_that_cannot_carry_one_block_of_v1_recovery_signatures() {
        let (stage, prior, next) = fixture();
        assert_eq!(next.max_block_mass, 500_000);
        assert!(stage.check(&prior, &next, stage.id().unwrap()).is_ok());

        let (stage, prior, next) = fixture_with_recovery_roster(&[[1; 64], [2; 64], [3; 64], [4; 64], [5; 64], [6; 64], [7; 64]]);
        let cost = quorum_cost(7, next.mass_per_tx_byte).unwrap();
        assert_eq!(cost.quorum, 5);
        assert!(cost.freeze_carrier_bytes * next.mass_per_tx_byte < next.max_block_mass);
        assert_eq!(
            stage.check(&prior, &next, stage.id().unwrap()).unwrap_err(),
            "PQ recovery signatures exceed one block's transient mass budget"
        );
    }

    #[test]
    fn pq_fence_rechecks_parent_on_each_crossing_and_rejects_foreign_receipts() {
        let (stage, prior, next) = fixture();
        let at = stage.activation_daa;
        let c = stage.check(&prior, &next, stage.id().unwrap()).unwrap();
        assert_eq!(next.consensus_params_id_at_role_cut(at - 1), prior.consensus_params_id_at_role_cut(at - 1));
        assert_eq!(next.consensus_params_id_at_role_cut(at), stage.next_params);
        let mut foreign = next.clone();
        foreign.t12_pq_rules = Some(stage.network);
        assert_ne!(foreign.consensus_params_id(), stage.next_params);
        let p = stage.parent;
        assert_eq!(c.phase(&p, None, at - 1), Ok(Phase::Historical));
        let Phase::Cross(id) = c.phase(&p, None, at).unwrap() else { panic!() };
        assert_eq!(c.phase(&p, None, at + 1), Ok(Phase::Cross(id)));
        assert!(c.phase(&p, Some(id), at).is_err());
        let mut post = p;
        post.anchor.daa_score = at;
        post.anchor.block = Hash64::from_u64_word(16);
        assert_eq!(c.phase(&post, Some(id), at + 1), Ok(Phase::Continued));
        assert!(c.phase(&post, None, at + 1).is_err());
        assert!(c.phase(&post, Some(stage.genesis), at + 1).is_err());
        assert!(c.phase(&post, Some(id), at - 1).is_err());
        let mut detached = p;
        detached.anchor.block = post.anchor.block;
        assert!(c.phase(&detached, None, at).is_err());
        let mut changed = p;
        changed.migration = p.owner_registry;
        assert!(c.phase(&changed, None, at).is_err());
        let bytes = borsh::to_vec(&stage).unwrap();
        let replay: PqFenceV1 = borsh::from_slice(&bytes).unwrap();
        assert_eq!(replay.check(&prior, &next, id).unwrap().phase(&p, None, at), Ok(Phase::Cross(id)));
        assert!(borsh::from_slice::<PqFenceV1>(&bytes[..bytes.len() - 1]).is_err());
        assert_eq!(palw_t12_shipped_params().consensus_params_id(), stage.prior_params);
    }

    #[test]
    fn pq_fence_checks_the_restored_parent_and_never_relabels_unpaid_assets() {
        use crate::palw_state_v2::{
            PalwBlockContextV2, PalwPayoutV2, PalwStateCarriageV2, PalwStateParamsV2, palw_model_refund_payout_key_v1,
        };
        let (mut s, prior, mut next) = fixture();
        let h = Hash64::from_u64_word;
        let at = s.activation_daa;
        use crate::{
            muhash::MuHashExtensions,
            tx::{TransactionOutpoint, UtxoEntry},
            utxo::utxo_diff::UtxoDiff,
        };
        let source = UtxoEntry::new(37, crate::mldsa87_primitives::p2pkh_mldsa87_spk(&h(305).as_bytes()), at - 20, false);
        let outpoint = TransactionOutpoint::new(h(304), 0);
        let scheme = prior.utxo_commitment_scheme_at(at - 1);
        s.parent.utxo_commitment = kaspa_muhash::MuHash::from_utxo_with_scheme(&outpoint, &source, scheme).finalize();
        let header = Header::new_finalized(
            crate::constants::EVM_HEADER_VERSION,
            Default::default(),
            h(110),
            h(111),
            s.parent.utxo_commitment,
            1,
            0,
            0,
            0,
            at - 1,
            Default::default(),
            8,
            h(112),
        )
        .with_evm_commitment(s.parent.evm_commitment);
        s.parent.anchor.block = header.hash;
        let params = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let mut stored = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
        stored.last_point = Some(PalwBlockContextV2 { block: header.hash, daa_score: at - 1, blue_score: 8, subsidy: 0 });
        use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
        stored.kernel_route = Some(PalwKernelRouteStateV1::new(
            palw_kernel_route_policy_v1(s.network, h(119)),
            None,
            misaka_palw_kernel::rows::LedgerScalarsV1 { daa: at - 1, burned: 0 },
        ));
        let refund_key = palw_model_refund_payout_key_v1(&h(333));
        let refund = PalwPayoutV2 { payload: h(334), amount: 12 };
        for pending in [false, true] {
            if pending {
                stored.pending_payouts.insert(refund_key, refund);
            }
            let parent = stored.clone().into_state(&params, None).unwrap();
            s.parent.anchor.palw_state = parent.state_root();
            next.t12_pq_rules = Some(s.rules_pin().unwrap());
            s.next_params = next.consensus_params_id();
            let id = s.id().unwrap();
            let checked = s.check(&prior, &next, id).unwrap();
            let evaluate = |header: &Header| checked.check_selected_transition(header, &parent, &s.parent, at);
            assert_eq!(checked.check_crossing_commitments(&header, s.parent.utxo_commitment, s.parent.evm_commitment), Ok(()));
            assert!(checked.check_crossing_commitments(&header, h(300), s.parent.evm_commitment).is_err());
            assert!(checked.check_crossing_commitments(&header, s.parent.utxo_commitment, h(300)).is_err());
            let close = s.parent.market_close.unwrap();
            let other = MarketCloseV1 { reconciliation: h(303), ..close };
            assert_eq!(checked.check_archived_market(&parent, other), Err("T12 PQ archival market reconciliation differs"));
            assert_eq!(checked.check_archived_market(&parent, close), check_pq_market_drain(&parent));
            {
                use precut::{NativeCrossingV1, PrecutContextV1, PrecutInventoryV1, PrecutPointV1, PrecutRightsV1};
                struct Free;
                impl PrecutRightsV1 for Free {
                    fn source_unencumbered(&self, _: PrecutPointV1, _: TransactionOutpoint, _: Hash64) -> Option<bool> {
                        Some(true)
                    }
                    fn successor_available(&self, _: PrecutPointV1, _: Hash64, _: Hash64) -> Option<bool> {
                        Some(true)
                    }
                }
                let base = PrecutPointV1 { block: h(301), daa_score: at - 10, utxo_commitment: h(302) };
                let ledger = PrecutInventoryV1::new(PrecutContextV1 {
                    network: s.network,
                    genesis: s.genesis,
                    base,
                    prior_policy: h(5),
                    prior_policy_generation: 0,
                    first_daa: at - 9,
                    last_daa: at - 2,
                    cut_daa: at,
                })
                .unwrap();
                let view = || NativeCrossingV1 {
                    header: &header,
                    state: &parent,
                    utxo: header.utxo_commitment,
                    evm: h(4),
                    market: close,
                    policy: (h(5), 0),
                    child_daa: at + 1,
                };
                let scope = |limit| {
                    precut::NativeScopeV1::from_virtual(
                        PrecutPointV1 { block: header.hash, daa_score: at - 1, utxo_commitment: header.utxo_commitment },
                        scheme,
                        &UtxoDiff::default(),
                        [Ok((outpoint, source.clone()))],
                        limit,
                    )
                    .unwrap()
                };
                let selected = |p: PrecutPointV1| p == base || p.block == header.hash;
                let reconcile = |v| checked.reconcile_native_precut(&ledger, v, scope(Some(1)), selected, &Free);
                if pending {
                    assert!(reconcile(view()).is_err());
                } else {
                    let out = reconcile(view()).unwrap();
                    assert_eq!((out.migrated_total, out.frozen_total), (0, 37));
                    assert!(reconcile(NativeCrossingV1 { utxo: h(333), ..view() }).is_err());
                    assert!(reconcile(NativeCrossingV1 { policy: (h(5), 1), ..view() }).is_err());
                    assert!(reconcile(NativeCrossingV1 { market: other, ..view() }).is_err());
                    assert!(reconcile(NativeCrossingV1 { child_daa: at - 1, ..view() }).is_err());
                    assert!(checked.reconcile_native_precut(&ledger, view(), scope(Some(1)), |p| p == base, &Free).is_err());
                    assert!(checked.reconcile_native_precut(&ledger, view(), scope(None), selected, &Free).is_err());
                }
            }
            if pending {
                assert_eq!(
                    checked.check_candidate_parent(&header, &parent, at, || Ok(s.parent)),
                    Err("possible market payments remain in the payout queue"),
                );
                assert_eq!(evaluate(&header), Err("possible market payments remain in the payout queue"));
                assert_eq!(parent.pending_payout(&refund_key), Some(&refund));
            } else {
                assert_eq!(evaluate(&header), Ok(Phase::Cross(id)));
                use crate::palw_state_v2::{PalwDeltaEntryV2, PalwStateDeltaV2, apply_delta_v2, revert_delta_v2};
                let child_header = Header::new_finalized(
                    crate::constants::EVM_HEADER_VERSION,
                    Default::default(),
                    h(120),
                    h(121),
                    h(122),
                    2,
                    0,
                    0,
                    0,
                    at + 1,
                    Default::default(),
                    9,
                    h(123),
                )
                .with_evm_commitment(h(124));
                let point = PalwBlockContextV2 { block: child_header.hash, daa_score: at + 1, blue_score: 9, subsidy: 0 };
                let unavailable = || Err("missing inventory");
                assert_eq!(checked.check_candidate_parent(&header, &parent, at - 1, unavailable), Ok(Phase::Historical),);
                assert_eq!(checked.check_candidate_parent(&header, &parent, at, unavailable), Err("missing inventory"));
                assert_eq!(checked.prepare_candidate_step(&header, &parent, point, unavailable), Err("missing inventory"));
                let unrelated = ParentInventoryV1 { migration: h(132), ..s.parent };
                assert!(checked.check_candidate_parent(&header, &parent, at, || Ok(unrelated)).is_err());
                assert_eq!(checked.check_candidate_parent(&header, &parent, at + 1, || Ok(s.parent)), Ok(Phase::Cross(id)));
                let step = checked.prepare_candidate_step(&header, &parent, point, || Ok(s.parent)).unwrap().unwrap();
                assert!(step.insertion(&parent, &point, None).is_err());
                assert!(step.insertion(&parent, &PalwBlockContextV2 { block: h(130), ..point }, next.evm_pq_launch).is_err());
                let row = step.insertion(&parent, &point, next.evm_pq_launch).unwrap().unwrap();
                let delta = PalwStateDeltaV2 {
                    point,
                    entries: vec![
                        PalwDeltaEntryV2::KernelRouteRow {
                            table: crate::palw_state_v2::qf1_terminal_court::TABLE,
                            key: crate::pq_accounts::T12_RECEIPT.to_vec(),
                            old: None,
                            new: Some(borsh::to_vec(&row).unwrap()),
                        },
                        PalwDeltaEntryV2::LastPoint { old: parent.last_point().copied(), new: Some(point) },
                    ],
                };
                let restored: PalwStateDeltaV2 = borsh::from_slice(&borsh::to_vec(&delta).unwrap()).unwrap();
                let child = apply_delta_v2(&parent, &restored, &params).unwrap();
                assert_ne!(child.state_root(), parent.state_root());
                assert!(apply_delta_v2(&child, &restored, &params).is_err());
                let cold = PalwStateCarriageV2::from_state(&child).into_state(&params, None).unwrap();
                assert_eq!(cold.state_root(), child.state_root());
                assert_eq!(checked.check_retained_state(&child_header, &cold), Ok(()));
                assert_eq!(checked.check_restored_registry(&cold), Ok(()));
                let mut legacy = stored.clone();
                legacy.last_point = Some(point);
                let legacy = legacy.into_state(&params, None).unwrap();
                assert_eq!(checked.check_retained_state(&child_header, &legacy), Err("wrong or missing parent PQ receipt"),);
                let mut after = s.parent;
                after.anchor = CapacityAnchorV1 {
                    block: point.block,
                    daa_score: point.daa_score,
                    blue_score: point.blue_score,
                    palw_state: cold.state_root(),
                };
                let next_point = PalwBlockContextV2 { block: h(131), daa_score: at + 2, blue_score: 10, subsidy: 0 };
                let next_step = checked
                    .prepare_candidate_step(&child_header, &cold, next_point, || {
                        panic!("continuation must use the authenticated parent state and receipt")
                    })
                    .unwrap()
                    .unwrap();
                assert_eq!(next_step, checked.prepare_step(&child_header, &cold, &after, next_point).unwrap().unwrap());
                assert_eq!(next_step.insertion(&cold, &next_point, next.evm_pq_launch), Ok(None));
                assert_eq!(checked.check_candidate_parent(&child_header, &cold, at + 2, unavailable), Ok(Phase::Continued));
                assert!(checked.check_candidate_parent(&child_header, &parent, at + 2, unavailable).is_err());
                assert_eq!(
                    checked.check_candidate_parent(&child_header, &legacy, at + 2, unavailable),
                    Err("wrong or missing parent PQ receipt"),
                );
                let undone = revert_delta_v2(&cold, &restored, &params).unwrap();
                assert_eq!(undone.state_root(), parent.state_root());
                assert_eq!(undone.kernel_route_state_v1().unwrap().pq_t12_receipt().unwrap(), None);
                assert_eq!(checked.check_retained_state(&header, &undone), Ok(()));
                assert_eq!(checked.check_restored_registry(&undone), Ok(()));
                assert_eq!(checked.check_restored_registry(&legacy), Err("wrong or missing parent PQ receipt"));
                assert_eq!(checked.check_candidate_parent(&header, &undone, at + 2, unavailable), Err("missing inventory"));
                assert_eq!(checked.prepare_candidate_step(&header, &undone, point, || Ok(s.parent)), Ok(Some(step)),);
                let foreign = CheckedFence { id: h(132), ..checked };
                assert_eq!(foreign.check_retained_state(&child_header, &cold), Err("wrong or missing parent PQ receipt"));
                let foreign_parent = CheckedFence {
                    parent: ParentInventoryV1 {
                        anchor: CapacityAnchorV1 { block: h(133), ..foreign.parent.anchor },
                        ..foreign.parent
                    },
                    id,
                    ..foreign
                };
                assert_eq!(
                    foreign_parent.check_retained_state(&child_header, &cold),
                    Err("PQ receipt differs from the approved crossing"),
                );
                assert_eq!(
                    foreign.check_candidate_parent(&child_header, &cold, at + 2, unavailable),
                    Err("wrong or missing parent PQ receipt"),
                );
                let mut wrong = restored.clone();
                if let PalwDeltaEntryV2::KernelRouteRow { new: Some(raw), .. } = &mut wrong.entries[0] {
                    let mut forged = row;
                    forged.4 = h(900);
                    *raw = borsh::to_vec(&forged).unwrap();
                }
                assert!(apply_delta_v2(&parent, &wrong, &params).is_err());
                assert!(revert_delta_v2(&cold, &wrong, &params).is_err());
                let mut twice = restored;
                twice.entries.push(twice.entries[0].clone());
                assert!(apply_delta_v2(&parent, &twice, &params).is_err());
            }
            assert_eq!(parent.state_root(), s.parent.anchor.palw_state);
            let mut changed = header.clone();
            changed.utxo_commitment = h(300);
            assert!(evaluate(&changed).is_err());
            changed.finalize();
            assert!(evaluate(&changed).is_err());
        }
    }

    #[test]
    fn pq_fence_holds_on_missing_or_incomplete_order_reconciliation_even_when_pinned() {
        let (s, prior, next) = fixture();
        let closed = s.parent.market_close.unwrap();
        for market_close in [
            None,
            Some(MarketCloseV1 { reconciliation: Hash64::default(), ..closed }),
            Some(MarketCloseV1 { open_orders: 1, ..closed }),
            Some(MarketCloseV1 { unpaid_refunds: 1, ..closed }),
            Some(MarketCloseV1 { unpaid_sales: 1, ..closed }),
            Some(MarketCloseV1 { unsettled_legs: 1, ..closed }),
        ] {
            let bad = PqFenceV1 { parent: ParentInventoryV1 { market_close, ..s.parent }, ..s };
            assert!(bad.check(&prior, &next, bad.id().unwrap()).is_err());
        }
        let verified = s.check(&prior, &next, s.id().unwrap()).unwrap();
        let mut changed = s.parent;
        changed.market_close = None;
        assert!(verified.phase(&changed, None, s.activation_daa).is_err());
        assert!(verified.phase(&changed, None, s.activation_daa - 1).is_ok());
    }

    #[test]
    fn pq_fence_rejects_cross_profile_changes_and_incomplete_inventory() {
        let (s, prior, mut next) = fixture();
        let zero = Hash64::default();
        for bad in [
            PqFenceV1 { version: 2, ..s },
            PqFenceV1 { genesis: zero, ..s },
            PqFenceV1 { network: zero, ..s },
            PqFenceV1 { activation_daa: u64::MAX, ..s },
            PqFenceV1 { activation_daa: s.parent.anchor.daa_score, ..s },
            PqFenceV1 { prior_params: s.next_params, ..s },
            PqFenceV1 { next_schedule: s.prior_schedule, ..s },
            PqFenceV1 { suite_set: zero, ..s },
            PqFenceV1 { recovery_generation: 2, ..s },
            PqFenceV1 { parent: ParentInventoryV1 { emergency_plan: zero, ..s.parent }, ..s },
            PqFenceV1 { parent: ParentInventoryV1 { frozen_assets: zero, ..s.parent }, ..s },
        ] {
            assert!(bad.check(&prior, &next, bad.id().unwrap()).is_err());
        }
        assert!(s.check(&prior, &prior, s.id().unwrap()).is_err());
        let foreign = PqFenceV1 { policy_generation: 3, ..s };
        let mut jumped = next.clone();
        jumped.t12_pq_rules = Some(foreign.rules_pin().unwrap());
        let changed = PqFenceV1 { next_params: jumped.consensus_params_id(), ..foreign };
        assert!(changed.check(&prior, &jumped, changed.id().unwrap()).is_err());
        assert!(foreign.check(&prior, &next, s.id().unwrap()).is_err());
        next.mass_per_tx_byte += 1;
        let changed = PqFenceV1 { next_params: next.consensus_params_id(), ..s };
        assert!(changed.check(&prior, &next, changed.id().unwrap()).is_err());
    }
}
