//! Public genesis material for the four-node paid rehearsal. The expected digest is
//! supplied independently by the operator. No key generation occurs in a node or reader.
use super::{
    genesis::{DEVNET_GENESIS, GenesisBlock},
    premine::{PALW_T12_GENESIS_BOND_COLLATERAL_SOMPI, bonded_genesis_utxos_on},
};
use crate::{
    Hash64,
    header::Header,
    muhash::MuHashExtensions,
    network::{NetworkId, NetworkType},
    palw_fp_devnet_v3::PalwGenesisBondSpecV1,
    palw_state_v2::PalwBondKeyV2,
    palw_tb1::{bootstrap::Tb1BootstrapPlan, stage_capacity::TESTNET12_INITIAL_POLICY},
    tx::TransactionOutpoint,
    utxo::utxo_collection::UtxoCollection,
};
use borsh::BorshDeserialize;
use crate::palw_tb1::direct::Config as DirectConfig;
use kaspa_hashes::{blake2b_512_address_payload, blake2b_512_keyed};
use kaspa_muhash::MuHash;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, Read},
    path::Path,
};

pub const NETWORK: NetworkId = NetworkId::with_suffix(NetworkType::Devnet, 1);
const MANIFEST_SIZE: usize = 85812;
const MODEL_OPENING_SIZE: usize = 14002;
const MODEL_OPENING_SHA256: &str = "a60adc8cadd1e28769c30f791c6843fa01e9bc4fdf9083b589e3132e07e47924";
pub(super) type GenesisTirModel = (Hash64, crate::palw_tir_class_v1::PalwTirClassV1);
const RELEASE_PROFILE: &str = "39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9";
// Same pinned genesis class and economics as 02. Its market starts at the
// ordinary MAD2 decision, never at committee enrollment. Magic is committed
// by both the manifest pin and genesis coinbase.
const FIRST_LISTING_MAGIC: [u8; 8] = *b"MSKPDV09";
const SHORT_COURT_MAGIC: [u8; 8] = *b"MSKPDV04";
const MULTI_CLAIM_SHORT_COURT_MAGIC: [u8; 8] = *b"MSKPDV05";
const ROLLING_COURT_MAGIC: [u8; 8] = *b"MSKPDV07";
const GC2_ROLLING_COURT_MAGIC: [u8; 8] = *b"MSKPDV08";
const GC2_ISOLATED_MAGIC: [u8; 8] = *b"MSKPDV06";
// 2 u64 terms, active u16, trial u32 and 64-byte policy identity.
const GC2_DEALER_DESCRIPTOR_SIZE: usize = 8 + 8 + 2 + 4 + 64;
pub(super) const SHORT_COURT_MERGESET_LIMIT: u64 = 10;
use crate::palw_tb1::stage_capacity::ORIGINAL_WINDOW_POLICY as SHORT_COURT_STAGE_POLICY;

// The saved rehearsal already accepted its first G14 Final at DAA 258 and is held at 260.
// Start accounting for subsequent Finals at the next DAA, even when replaying old blocks.
const G14_ANCHOR_REHEARSAL_GENESIS: Hash64 = Hash64::from_bytes([
    0x72, 0x89, 0x20, 0xa9, 0xd6, 0x47, 0x94, 0x33, 0x5e, 0xb9, 0x95, 0x52, 0xac, 0x6d, 0x36, 0x3e,
    0xfe, 0x22, 0x60, 0x96, 0x5d, 0xc0, 0x36, 0x27, 0xb8, 0x99, 0x0e, 0x66, 0x1f, 0x6e, 0xd9, 0xd6,
    0x74, 0xf6, 0x14, 0xdc, 0x6e, 0x1a, 0x8c, 0x1d, 0xd7, 0xb6, 0x2c, 0xcd, 0xf2, 0xe1, 0xdc, 0x5b,
    0x53, 0x53, 0xed, 0x77, 0x0b, 0xbb, 0x88, 0x6c, 0x89, 0x8d, 0xda, 0x32, 0x5e, 0x05, 0x6e, 0xf2,
]);
const G14_ANCHOR_REHEARSAL_DAA: u64 = 261;

#[derive(BorshDeserialize)]
struct BondKeys {
    owner: [u8; 2592],
    operator: [u8; 2592],
}

#[derive(BorshDeserialize)]
pub struct GenesisManifest {
    #[borsh(skip)]
    pin: [u8; 32],
    #[borsh(skip)]
    direct: Option<Box<DirectConfig>>,
    #[borsh(skip)]
    carriage: Option<crate::palw_tb1::carriage::Rules>,
    #[borsh(skip)]
    genesis_hash: Hash64,
    #[borsh(skip)]
    predecessor_params: std::sync::OnceLock<crate::Hash>,
    #[borsh(skip)]
    gc2_dealer: Option<crate::palw_state_v2::gc2_dealer_fold::IsolatedDealerDescriptor>,
    #[borsh(skip)]
    rolling_court: Option<crate::palw_tb1::common_role::handover::CourtSchedule>,
    #[borsh(skip)]
    pub(super) model: Option<GenesisTirModel>,
    #[borsh(skip)]
    pub(super) initial: Vec<initial_models::Initial>,
    magic: [u8; 8],
    suffix: u32,
    full_daa: u64,
    recovery_daa: u64,
    release_profile: [u8; 32],
    nonce: [u8; 64],
    predecessor: Tb1BootstrapPlan,
    treasury: [u8; 2592],
    bonds: [BondKeys; 8],
    ballot: [[u8; 2592]; 4],
    stop: [[u8; 2592]; 4],
    resume: [[u8; 2592]; 4],
}

/// The v3 manifest reuses the release economics and scales only the
/// isolated service calendar needed for two overlapping Court reservations.
fn configure_deferred_award_duty(
    params: &super::params::Params, duty: &mut super::params::CommonDutySettings, from_daa: u64,
) -> Result<(), String> {
    use crate::palw_tb1::exec_registration::DeferredAwardPolicy;
    let deferred_award = DeferredAwardPolicy { from_daa, economic_depth: 30, court_marker_period: 2 };
    let clock = &mut duty.court_clock;
    let original = *clock;
    let overflow = "v5 Devnet Court service term overflow";
    let slack = original.unallocated_service_daa().ok_or("invalid release Court clocks")?;
    let width = params.mergeset_size_limit_history().upper_bound();
    let cycle = width.checked_mul(u64::from(deferred_award.court_marker_period)).ok_or(overflow)?;
    let delay = duty.supplier_attribution.ok_or("missing Devnet supplier policy")?.inclusion_delay_daa;
    clock.daa_per_service_unit = cycle.checked_add(delay).ok_or(overflow)?.max(original.daa_per_service_unit);
    if original.daa_per_service_unit == 0 || cycle == 0 || original.notice < cycle {
        return Err("Devnet v5 cannot cover Court notice with its marker cycle".into());
    }
    let scale_turns = |duration: u64| duration.div_ceil(original.daa_per_service_unit)
        .checked_mul(clock.daa_per_service_unit).ok_or(overflow);
    clock.data = scale_turns(original.data)?;
    clock.filing = scale_turns(original.filing)?;
    clock.adjudication = scale_turns(original.adjudication)?;
    clock.inclusion = original.inclusion.max(cycle);
    // Each reservation still needs its original replay budget. Spread that
    // work over the longer clock while leaving aggregate capacity for both.
    clock.replay_units_per_daa = original.replay_units_per_daa.div_ceil(3);
    clock.reexecution = original.reexecution.checked_mul(3).ok_or(overflow)?;
    clock.hard = [clock.notice, clock.data, clock.reexecution, clock.filing, clock.adjudication, clock.inclusion, slack]
        .into_iter().try_fold(0u64, u64::checked_add).ok_or(overflow)?;
    clock.material = clock.hard.checked_add(original.material.checked_sub(original.hard).ok_or(overflow)?).ok_or(overflow)?;
    clock.liability = clock.hard.checked_add(original.liability.checked_sub(original.hard).ok_or(overflow)?).ok_or(overflow)?;
    clock.network_stock_bytes = original.network_stock_bytes.checked_mul(2).ok_or(overflow)?;
    if !clock.valid() { return Err("v5 Devnet Court clocks do not cover their service stages".into()); }

    let cap = duty.service_capacity.as_mut().ok_or("missing Devnet Court service capacity")?;
    let partition = TESTNET12_INITIAL_POLICY.partition.0;
    let room = |reserved| params.max_block_mass.checked_sub(reserved).and_then(|mass| mass.checked_sub(1)).ok_or(overflow);
    cap.compute_mass = cap.compute_mass.checked_mul(2).ok_or(overflow)?.min(room(partition[0])?);
    cap.transient_mass = cap.transient_mass.checked_mul(2).ok_or(overflow)?.min(room(partition[1])?);
    duty.post_final.as_mut().ok_or("missing Devnet post-Final policy")?.deferred_award = Some(deferred_award);
    Ok(())
}

/// Keep the release evidence envelopes and replay work. The isolated DAG admits
/// a smaller maximum DAA step, so each reserved phase can recur more often.
fn configure_short_court(
    params: &super::params::Params, duty: &mut super::params::CommonDutySettings, from_daa: u64,
) -> Result<(), String> {
    use crate::palw_tb1::exec_registration::DeferredAwardPolicy;
    const PERIOD: u8 = 4;
    const REPLAY_SCALE: u64 = 5;
    const FINAL_WINDOW: u64 = 64;
    let clock = &mut duty.court_clock;
    let original = *clock;
    let overflow = "short Devnet Court service term overflow";
    let width = params.mergeset_size_limit_history().upper_bound();
    if width != SHORT_COURT_MERGESET_LIMIT || width < u64::from(params.ghostdag_k()) * 10 {
        return Err("short Court requires the isolated merge-set bound".into());
    }
    let cycle = width * u64::from(PERIOD);
    let delay = duty.supplier_attribution.ok_or("missing Devnet supplier policy")?.inclusion_delay_daa;
    clock.daa_per_service_unit = cycle.checked_add(delay).ok_or(overflow)?;
    let local = duty.local_evidence.ok_or("missing Devnet local evidence policy")?;
    let split = duty.split_filing.ok_or("missing Devnet split filing policy")?;
    let counts = crate::palw_tb1::winner_capacity::PeriodicCourtStages::marker_counts(local, split)?;
    // Allow a complete phase after a colliding TB1 close as well as the
    // request/reply service delay. Each next segment starts at its own anchor.
    let span = |turns: u64| turns.checked_mul(clock.daa_per_service_unit)
        .and_then(|n| n.checked_add(cycle + width)).ok_or(overflow);
    [clock.data, clock.filing, clock.adjudication] = [span(counts[0])?, span(counts[1])?, span(counts[2])?];
    clock.inclusion = cycle;
    clock.replay_units_per_daa = original.replay_units_per_daa.div_ceil(REPLAY_SCALE);
    clock.reexecution = original.reexecution.checked_mul(REPLAY_SCALE).ok_or(overflow)?;
    let post = duty.post_final.as_mut().ok_or("missing Devnet post-Final policy")?;
    post.notice_width_daa = 256;
    clock.notice = FINAL_WINDOW + post.notice_width_daa;
    let slack = original.unallocated_service_daa().ok_or("invalid release Court clocks")?;
    clock.hard = [clock.notice, clock.data, clock.reexecution, clock.filing, clock.adjudication, clock.inclusion, slack]
        .into_iter().try_fold(0u64, u64::checked_add).ok_or(overflow)?;
    clock.material = clock.hard.checked_add(original.material.checked_sub(original.hard).ok_or(overflow)?).ok_or(overflow)?;
    clock.liability = clock.hard.checked_add(original.liability.checked_sub(original.hard).ok_or(overflow)?).ok_or(overflow)?;
    clock.network_stock_bytes = original.network_stock_bytes.checked_mul(u64::from(PERIOD)).ok_or(overflow)?;
    post.deferred_award = Some(DeferredAwardPolicy { from_daa, economic_depth: 30, court_marker_period: PERIOD });
    let cap = duty.service_capacity.as_mut().ok_or("missing Devnet Court service capacity")?;
    let room = |axis| params.max_block_mass.checked_sub(SHORT_COURT_STAGE_POLICY.partition.0[axis])
        .and_then(|mass| mass.checked_sub(1)).ok_or(overflow);
    cap.compute_mass = room(0)?;
    cap.transient_mass = room(1)?;
    Ok(())
}

impl std::fmt::Debug for GenesisManifest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GenesisManifest").field("genesis", &self.genesis_hash).finish()
    }
}

mod initial_models;
const NATIVE_MODELS: [u8; 8] = *b"MSKPDW16";
const INITIAL_MODELS: [u8; 8] = *b"MSKPDW15";
const SPLIT_GENESIS: [u8; 8] = *b"MSKPDW14";

impl GenesisManifest {
    pub(super) fn native_market_only(&self) -> bool {
        self.magic == NATIVE_MODELS
    }

    fn initial_catalog(&self) -> bool {
        matches!(self.magic, INITIAL_MODELS | NATIVE_MODELS)
    }

    pub(super) fn split_genesis(&self) -> bool {
        self.magic == SPLIT_GENESIS || self.initial_catalog()
    }

    fn valid_opening(&self) -> bool {
        if self.split_genesis() {
            (self.full_daa, self.recovery_daa) == (9, 10)
                && self.carriage.is_some_and(|rules| rules.reserved_control())
                && self.direct.as_ref().is_some_and(|direct| direct.seats.iter().enumerate().all(|(i, s)| s.index as usize == i))
        } else {
            self.full_daa > 14
        }
    }

    fn deferred_duty(&self) -> bool {
        self.calendar_magic() == *b"MSKPDV03"
            || self.direct.as_ref().is_some_and(|c| c.version == crate::palw_tb1::direct::AUTHENTICATED)
    }

    fn equal_allocation(&self) -> bool {
        self.magic.starts_with(b"MSKPDW")
    }

    // W and V share calendar layouts only. Commit the raw discriminant in Genesis.
    fn calendar_magic(&self) -> [u8; 8] {
        let mut calendar = self.magic;
        if self.equal_allocation() {
            calendar[5] = b'V';
        }
        calendar
    }

    pub fn gc2_dealer_descriptor(&self) -> Option<&crate::palw_state_v2::gc2_dealer_fold::IsolatedDealerDescriptor> {
        self.gc2_dealer.as_ref()
    }

    pub fn genesis_hash(&self) -> Hash64 {
        self.genesis_hash
    }

    pub(super) fn g14_settled_anchors_active_at(&self, daa: u64) -> bool {
        self.genesis_hash == G14_ANCHOR_REHEARSAL_GENESIS && daa >= G14_ANCHOR_REHEARSAL_DAA
    }

    pub(in crate::config) fn prebound_fleet(&self) -> bool {
        self.initial.len() == initial_models::FLEET_SIZE && self.initial[0].binding.is_some()
    }

    pub(super) fn matches_model_row(&self, bundle: &crate::palw_mode_v2::PalwConsensusParamsV2) -> bool {
        use crate::palw_state_v2::{PalwConsensusObjectV2, palw_genesis_registrant_bond_v1};
        let Some((inventory, class)) = self.model.as_ref() else { return false };
        let mut rows = bundle.genesis_objects.iter().filter_map(|object| match object {
            PalwConsensusObjectV2::ClassRegisteredTirV1 { class_id, artifact_root, admission, .. } =>
                Some((class_id, artifact_root, admission)),
            _ => None,
        });
        if self.initial_catalog() {
            let mut bindings = bundle.genesis_objects.iter().filter_map(|object| match object {
                PalwConsensusObjectV2::TirClassContainerBoundV1 { binding, signature } => Some((binding, signature)),
                _ => None,
            });
            return matches!(self.initial.len(), 1 | initial_models::FLEET_SIZE) && self.initial.iter().enumerate().all(|(index, m)| {
                if (index > 0 || self.prebound_fleet()) && bindings.next().is_none_or(|(b, sig)| !sig.is_empty() || Some(b) != m.binding.as_ref()) {
                    return false;
                }
                rows.next().is_some_and(|(id, root, admission)| {
                    *id == m.model && *root == m.opening.0 && admission.class == m.opening.1
                        && admission.registrant_bond == palw_genesis_registrant_bond_v1() && admission.signature.is_empty()
                })
            }) && rows.next().is_none() && bindings.next().is_none()
        }
        rows.next().is_some_and(|(id, root, admission)| {
            root == inventory && *id == class.class_id(inventory) && admission.class == *class
                && admission.registrant_bond == palw_genesis_registrant_bond_v1() && admission.signature.is_empty()
        }) && rows.next().is_none()
    }

    /// A genesis TIR class has no registrant. Its dedicated treasury funds committee enrollment.
    pub fn model_enrollment_payer(&self, class_id: Hash64) -> Option<&[u8]> {
        if self.initial.iter().any(|m| m.model == class_id) { return Some(self.treasury.as_slice()); }
        let (inventory, class) = self.model.as_ref()?;
        (class.class_id(inventory) == class_id).then_some(self.treasury.as_slice())
    }

    pub(super) fn deferred_listing(&self) -> Option<(Hash64, Hash64)> {
        if self.initial_catalog() || self.direct.is_none() && self.calendar_magic() != FIRST_LISTING_MAGIC {
            return None;
        }
        let (inventory, class) = self.model.as_ref()?;
        Some((class.class_id(inventory), *inventory))
    }

    pub fn predecessor_id(&self) -> Hash64 {
        // MAD2 assignment is independent of the direct service and never
        // grants a predecessor holder or a recovery right.
        if self.direct.is_some() { self.predecessor.isolation } else { self.predecessor.id() }
    }

    /// Shared command-line boundary for nodes, ledger readers and seat signers.
    pub fn load_pinned(network: &str, path: &Path, digest: &str) -> Result<Self, String> {
        let mut pin = [0; 32];
        if digest.len() != 64 {
            return Err("expected a 64-hex manifest pin".into());
        }
        faster_hex::hex_decode(digest.as_bytes(), &mut pin).map_err(|e| e.to_string())?;
        let network = network.parse().map_err(|e: crate::network::NetworkIdError| e.to_string())?;
        Self::load(network, path, pin).map_err(|e| e.to_string())
    }

    /// Install the release's adopted rules in prerequisite order before paid admission.
    /// Use the same setters as the release so each rule updates its consensus-state mirror.
    pub(super) fn set_activation_heights(&self, params: &mut super::params::Params) {
        use super::params::*;
        if self.native_market_only() {
            // W16 is independently pinned before predecessor and schedule IDs
            // are computed. Never reinterpret an earlier W15 signed manifest.
            params.palw_model_evm = None;
            params.evm_activation_daa_score = u64::MAX;
            params.evm_gas_pool_v2_activation_daa_score = u64::MAX;
            params.evm_f002_withdraw_cap_activation_daa_score = u64::MAX;
            params.evm_bridge_ledger_activation_daa_score = u64::MAX;
            params.evm_f003_mldsa_verify_activation_daa_score = u64::MAX;
            params.evm_typed_receipt_root_activation_daa_score = u64::MAX;
        }
        let before_full = |distance| Some(self.full_daa - distance);
        for (i, fences) in [
            PALW_T12_POST_LAUNCH_FENCES_V1,
            PALW_T12_POST_LAUNCH_FENCES_V2,
            PALW_T12_POST_LAUNCH_FENCES_V3,
            PALW_T12_TIR_FLAG_DAY_FENCES_V1,
            PALW_T12_TIR_FENCE2_FENCES_V1,
            PALW_T12_INT11_FENCES_V1,
            PALW_T12_INT11_RHO100_FENCES_V1,
            PALW_T12_INT11_RHO250_FENCES_V1,
            PALW_T12_INT11_RHO1000_FENCES_V1,
            PALW_T12_INT13_FENCES_V1,
        ].into_iter().enumerate() {
            // W14 alone groups the early flags. Keep each capacity step
            // distinct, then retain the original panel/common/full sequence.
            let activation = if self.split_genesis() {
                Some([1, 1, 1, 1, 1, 2, 3, 4, 5, 5][i])
            } else {
                before_full(14 - i as u64)
            };
            palw_t12_arm_fence_list_at_v1(params, fences, activation);
        }
        palw_t12_arm_after_int13_at_v1(params, PALW_T12_G14_17000_FENCES_V1, Some(self.g14_activation_daa()));
        if self.equal_allocation() {
            let fence = params.palw_model_bond_allocation_v1.as_mut().expect("G14 installs allocation");
            fence.policy = crate::palw_bond_budget_v1::PalwModelAllocationPolicyV1::equal_weight_v4();
            params.sync_palw_bond_budget_v1();
        }
        if self.model.is_some() {
            (crate::palw_tir_v1::PALW_T12_TIR_V1_ENTRY.set)(params, Some(ForkActivation::always()));
        }
        if self.initial_catalog() && self.initial.len() == initial_models::FLEET_SIZE {
            // The pre-bound models use the normal identity fold at DAA 0.
            params.palw_tir_container_identity_v1 = Some(ForkActivation::always());
        }
        params.palw_model_panel_one_v1 = before_full(3).map(ForkActivation::new);
        params.palw_model_panel_one_retention_v1 = before_full(2).map(ForkActivation::new);
        params.palw_common_admission_v1 = before_full(1).map(ForkActivation::new);
        params.palw_full_protocol_v1 = Some(ForkActivation::new(self.full_daa));
    }

    pub(crate) fn g14_activation_daa(&self) -> u64 {
        self.full_daa - 4
    }

    pub fn recovery_daa(&self) -> u64 {
        self.recovery_daa
    }

    pub(super) fn short_court(&self) -> bool {
        [SHORT_COURT_MAGIC, MULTI_CLAIM_SHORT_COURT_MAGIC, GC2_ISOLATED_MAGIC, ROLLING_COURT_MAGIC, GC2_ROLLING_COURT_MAGIC].contains(&self.calendar_magic())
    }

    pub(super) fn is_rolling_court_v7(&self) -> bool {
        self.calendar_magic() == ROLLING_COURT_MAGIC
    }

    pub(super) fn rolling_court(&self) -> Option<&crate::palw_tb1::common_role::handover::CourtSchedule> {
        self.rolling_court.as_ref()
    }

    pub(super) fn stage_policy(&self) -> &'static crate::palw_tb1::stage_capacity::Policy {
        if self.short_court() { &SHORT_COURT_STAGE_POLICY } else { &TESTNET12_INITIAL_POLICY }
    }

    pub fn predecessor_params(&self) -> Option<crate::Hash> {
        self.predecessor_params.get().copied()
    }

    pub fn assemble(self, profile_path: &Path) -> Result<super::params::Params, String> {
        use super::params::OverrideParams;
        use crate::palw_tb1::mad2_admission::control;
        let mut raw = Vec::new();
        File::open(profile_path).and_then(|f| f.take(16385).read_to_end(&mut raw)).map_err(|e| e.to_string())?;
        if <[u8; 32]>::from(Sha256::digest(&raw)) != self.release_profile {
            return Err("release economics file differs from genesis pin".into());
        }
        let source: OverrideParams = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        let mut duty = source.palw_common_duty.ok_or("missing release economics")?;
        let cut = self.recovery_daa;
        duty.recovery_daa = cut;
        duty.winner_registration_daa = cut;
        duty.court_clock.from_daa = cut;
        duty.bond_policy.from_daa = cut;
        duty.post_final.as_mut().ok_or("missing post-Final terms")?.from_daa = cut;
        duty.local_evidence.as_mut().ok_or("missing evidence terms")?.from_daa = cut;
        duty.supplier_attribution.as_mut().ok_or("missing supplier terms")?.from_daa = cut;
        duty.split_filing.as_mut().ok_or("missing filing terms")?.from_daa = cut;
        let gov = duty.model_governance.as_mut().ok_or("missing MAD2 terms")?;
        let term = gov.service_until_exclusive.checked_sub(gov.activation_daa).ok_or("invalid MAD2 term")?;
        gov.activation_daa = cut;
        gov.full_protocol_daa = self.full_daa;
        gov.service_until_exclusive = cut.checked_add(term).ok_or("MAD2 service term overflows")?;
        gov.admission_plan = self.predecessor_id();
        gov.safety_assignment = control::assignment(1, 1, self.stop.iter().map(|key| key.as_slice())).ok_or("invalid stop keys")?;
        gov.policy_id = gov.safety_assignment;
        gov.resume_assignment =
            control::assignment(1, 1, self.resume.iter().map(|key| key.as_slice())).ok_or("invalid resume keys")?;
        let manifest = std::sync::Arc::new(self);
        let mut params = super::params::paid_devnet_base(manifest.clone())?;
        params.palw_tb1_direct = manifest.direct.clone();
        params.palw_tb1_carriage = manifest.carriage;
        let predecessor = params.consensus_params_id();
        manifest.predecessor_params.set(predecessor).map_err(|_| "predecessor already set")?;
        params.palw_tb1_common_capacity = Some((predecessor, manifest.stage_policy()));
        if manifest.short_court() {
            configure_short_court(&params, &mut duty, cut)?;
        } else if manifest.deferred_duty() {
            configure_deferred_award_duty(&params, &mut duty, cut)?;
        }
        let mut local = OverrideParams::from(params.clone());
        local.palw_common_duty = Some(duty);
        params = params.override_params(local)?;
        // Dedicated legacy holder recovery is not an entry point on this genesis.
        params.palw_t12_initial_recovery_v1 = None;
        params.validate_palw_v1().map_err(|e| e.to_string())?;
        params.validate_palw_v2().map_err(|e| e.to_string())?;
        if manifest.direct.is_some() {
            DirectConfig::selected(&params).and_then(|c| c.resolve(&params)).map_err(|e| e.to_string())?;
        }
        Ok(params)
    }

    pub fn panel(&self) -> crate::palw_tb1::panel_policy::Tb1PanelPolicy {
        use crate::palw_tb1::{panel_policy::Tb1PanelPolicy, panel_reply_carrier::actor_id};
        use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
        let mut candidates: [(_, u64); 3] =
            std::array::from_fn(|i| (actor_id(&MLDSA87VerificationKey::new(self.bonds[i + 1].operator)), 1));
        candidates.sort();
        let max_originals = if [MULTI_CLAIM_SHORT_COURT_MAGIC, GC2_ISOLATED_MAGIC, ROLLING_COURT_MAGIC, GC2_ROLLING_COURT_MAGIC].contains(&self.calendar_magic()) { 4 } else { 1 };
        Tb1PanelPolicy { candidates, seats: 1, material_provider: self.bonds[0].operator, max_originals }
    }

    pub fn load(network: NetworkId, path: &Path, pin: [u8; 32]) -> io::Result<Self> {
        if network != NETWORK {
            return Err(io::Error::other("paid Devnet manifest requires devnet-1"));
        }
        let mut raw = Vec::with_capacity(MANIFEST_SIZE);
        use crate::palw_tb1::common_role::handover::CourtSchedule;
        let max = MANIFEST_SIZE + MODEL_OPENING_SIZE + (CourtSchedule::BYTES + GC2_DEALER_DESCRIPTOR_SIZE).max(4096 + initial_models::LIMIT);
        File::open(path)?.take(max as u64 + 1).read_to_end(&mut raw)?;
        if !(MANIFEST_SIZE..=max).contains(&raw.len()) || <[u8; 32]>::from(Sha256::digest(&raw)) != pin {
            return Err(io::Error::other("paid Devnet manifest length or pin mismatch"));
        }
        let (terms, opening) = raw.split_at(MANIFEST_SIZE);
        let mut manifest: Self = borsh::from_slice(terms)?;
        match &manifest.calendar_magic() {
            b"MSKPDV01" if opening.is_empty() => {}
            // W10 retains the fixed MAD2 roster slot. All former predecessor
            // key and calendar bytes are reserved zero, not a fallback plan.
            b"MSKPDV10" | b"MSKPDV11" | b"MSKPDV12" | b"MSKPDV13" | b"MSKPDV14" | b"MSKPDV15" | b"MSKPDV16"
                if matches!(&manifest.magic, b"MSKPDW10" | b"MSKPDW11" | b"MSKPDW12" | b"MSKPDW13" | b"MSKPDW14" | b"MSKPDW15" | b"MSKPDW16") && opening.len() > MODEL_OPENING_SIZE => {
                let (model, config) = opening.split_at(MODEL_OPENING_SIZE);
                let config = if manifest.initial_catalog() {
                    let (base, tail) = config.split_at_checked(2432 + 64).ok_or_else(|| io::Error::other("short W15 configuration"))?;
                    manifest.initial = initial_models::parse(tail, model)?;
                    base
                } else { config };
                let (direct, carriage) = crate::palw_tb1::carriage_genesis::decode(&manifest.magic, config)?;
                manifest.carriage = carriage;
                if faster_hex::hex_string(&Sha256::digest(model)) != MODEL_OPENING_SHA256
                    || borsh::to_vec(&manifest.predecessor)?[64..].iter().any(|b| *b != 0)
                    || direct.open_daa != manifest.recovery_daa || direct.policy != manifest.stage_policy().id()
                    || direct.seats.iter().any(|s| {
                        use crate::palw_state_v2::palw_operator_id_v2;
                        manifest.bonds.get(s.index as usize).is_none_or(|bond|
                            palw_operator_id_v2(&bond.owner) != s.owner || palw_operator_id_v2(&bond.operator) != s.operator)
                    })
                {
                    return Err(io::Error::other("invalid direct first service manifest"));
                }
                manifest.direct = Some(Box::new(direct));
                manifest.model = Some(borsh::from_slice(model)?);
            }
            b"MSKPDV02" | b"MSKPDV09" | b"MSKPDV03" | b"MSKPDV04" | b"MSKPDV05" if opening.len() == MODEL_OPENING_SIZE
                && faster_hex::hex_string(&Sha256::digest(opening)) == MODEL_OPENING_SHA256 => {
                manifest.model = Some(borsh::from_slice(opening)?);
            }
            b"MSKPDV06" | b"MSKPDV07" | b"MSKPDV08" => {
                let has_court = manifest.calendar_magic() != GC2_ISOLATED_MAGIC;
                let has_dealer = manifest.calendar_magic() != ROLLING_COURT_MAGIC;
                let court_len = if has_court { CourtSchedule::BYTES } else { 0 };
                let dealer_len = if has_dealer { GC2_DEALER_DESCRIPTOR_SIZE } else { 0 };
                if opening.len() != MODEL_OPENING_SIZE + court_len + dealer_len {
                    return Err(io::Error::other("invalid isolated paid genesis extension length"));
                }
                let (model, extensions) = opening.split_at(MODEL_OPENING_SIZE);
                let (court, dealer) = extensions.split_at(court_len);
                if faster_hex::hex_string(&Sha256::digest(model)) != MODEL_OPENING_SHA256 {
                    return Err(io::Error::other("invalid isolated genesis model opening"));
                }
                manifest.model = Some(borsh::from_slice(model)?);
                if has_court {
                    let schedule: CourtSchedule = borsh::from_slice(court)?;
                    if !schedule.valid() {
                        return Err(io::Error::other("invalid isolated rolling Court profile"));
                    }
                    manifest.rolling_court = Some(schedule);
                }
                if has_dealer {
                    let descriptor: crate::palw_state_v2::gc2_dealer_fold::IsolatedDealerDescriptor = borsh::from_slice(dealer)?;
                    descriptor.validate(manifest.full_daa)?;
                    manifest.gc2_dealer = Some(descriptor);
                }
            }
            _ => return Err(io::Error::other("invalid paid Devnet genesis model opening")),
        }
        if manifest.calendar_magic() == FIRST_LISTING_MAGIC && (manifest.full_daa, manifest.recovery_daa) != (16, 40) {
            return Err(io::Error::other("unexpected private first-listing calendar"));
        }
        if Some(manifest.suffix) != NETWORK.suffix
            || faster_hex::hex_string(&manifest.release_profile) != RELEASE_PROFILE
            || manifest.nonce == [0; 64]
            || !manifest.valid_opening()
            || manifest.full_daa >= manifest.recovery_daa
            || manifest.recovery_daa == u64::MAX
            || manifest.predecessor.rounds[1][2] > manifest.recovery_daa
        {
            return Err(io::Error::other("invalid paid Devnet genesis terms"));
        }
        let all_keys = manifest
            .predecessor
            .holder_keys
            .iter()
            .filter(|_| manifest.direct.is_none())
            .chain([&manifest.treasury])
            .chain(manifest.bonds.iter().flat_map(|bond| [&bond.owner, &bond.operator]))
            .chain(&manifest.ballot)
            .chain(&manifest.stop)
            .chain(&manifest.resume);
        let mut unique = HashSet::new();
        for key in all_keys {
            if key.iter().all(|&b| b == 0) || !unique.insert(key) {
                return Err(io::Error::other("duplicate or empty genesis public key"));
            }
        }
        use crate::palw_tb1::{mad2_admission::control, mad2_authority};
        use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
        let safety = control::assignment(1, 1, manifest.stop.iter().map(|key| key.as_slice()))
            .ok_or_else(|| io::Error::other("invalid MAD2 safety roster"))?;
        let ballots = manifest.ballot.map(MLDSA87VerificationKey::new);
        let terms = mad2_authority::assignment_terms(safety, 1, 1, 1, &ballots).map_err(io::Error::other)?;
        if manifest.predecessor.isolation != mad2_authority::assignment_digest(&terms) {
            return Err(io::Error::other("predecessor plan does not commit the Devnet MAD2 keys"));
        }
        manifest.pin = pin;
        manifest.genesis_hash = manifest.genesis()?.hash;
        if manifest.direct.is_some() {
            let domain = crate::palw_attempt_v2::palw_network_domain_v2_for(NETWORK.to_string().as_bytes(), Some(manifest.genesis_hash));
            let payload = mad2_authority::enrollment_payload(&manifest.predecessor, &terms).map_err(io::Error::other)?;
            let marker = mad2_authority::roster_marker(domain.as_bytes(), 1, 1, manifest.ballot.iter().map(|key| key.as_slice()));
            if mad2_authority::assigned_payload(&payload, manifest.predecessor_id(), domain.as_bytes()) != Some((marker, safety, 1)) {
                return Err(io::Error::other("direct MAD2 enrollment does not open the Genesis assignment"));
            }
        }
        Ok(manifest)
    }

    fn premine_txid(&self) -> Hash64 {
        blake2b_512_keyed(b"misaka/paid-devnet-1/premine", &self.pin)
    }

    pub fn utxos(&self) -> UtxoCollection {
        let rows: Vec<_> =
            self.bonds.iter().enumerate().map(|(i, keys)| (i as u32, blake2b_512_address_payload(&keys.owner).as_bytes())).collect();
        let mut entries = bonded_genesis_utxos_on(
            self.premine_txid(),
            &blake2b_512_address_payload(&self.treasury).as_bytes(),
            PALW_T12_GENESIS_BOND_COLLATERAL_SOMPI,
            &rows,
            std::iter::empty(),
        );
        if self.split_genesis() {
            // Only the first four existing owner floats. Preserve the exact
            // script, maturity and value of each owner's combined balance.
            let txid = self.premine_txid();
            let first = super::premine::MAIN_PREMINE_INDEX + 1;
            for i in 0..4 {
                let fee = entries.get_mut(&TransactionOutpoint::new(txid, first + i)).expect("fixed owner float");
                assert_eq!(fee.amount, super::premine::PALW_RC_BOND_FEE_FLOAT_SOMPI);
                fee.amount /= 2;
                let second = fee.clone();
                assert!(entries.insert(TransactionOutpoint::new(txid, first + 8 + i), second).is_none());
            }
        }
        // The existing treasury remains the sole owner. No collateral,
        // operator float, future reward or other session contributes.
        let txid = self.premine_txid();
        for &(index, amount) in self.initial.iter().flat_map(|row| &row.funds) {
            let main = entries.get_mut(&TransactionOutpoint::new(txid, super::premine::MAIN_PREMINE_INDEX)).expect("fixed treasury");
            main.amount = main.amount.checked_sub(amount).expect("bounded W15 split");
            let mut output = main.clone();
            output.amount = amount;
            assert!(entries.insert(TransactionOutpoint::new(txid,index), output).is_none());
        }
        entries
    }

    pub fn registry(&self) -> Vec<PalwGenesisBondSpecV1> {
        let txid = self.premine_txid();
        self.bonds
            .iter()
            .enumerate()
            .map(|(i, keys)| PalwGenesisBondSpecV1 {
                bond: PalwBondKeyV2(TransactionOutpoint { transaction_id: txid, index: i as u32 }),
                pubkey: keys.owner.to_vec(),
                operator_pubkey: keys.operator.to_vec(),
                payout_payload: blake2b_512_address_payload(&keys.owner),
            })
            .collect()
    }

    /// Called during startup. GenesisBlock stores its coinbase slice for the life of the process.
    pub fn genesis(&self) -> io::Result<GenesisBlock> {
        static PAYLOAD: std::sync::OnceLock<Box<[u8]>> = std::sync::OnceLock::new();
        let mut payload = DEVNET_GENESIS.coinbase_payload.to_vec();
        payload.extend_from_slice(&self.magic);
        payload.extend_from_slice(&self.pin);
        payload.extend_from_slice(TESTNET12_INITIAL_POLICY.id().as_byte_slice());
        if let Some(config) = &self.direct {
            if let Some(rules) = self.carriage {
                payload.extend_from_slice(&crate::palw_tb1::carriage_genesis::commitment(&rules));
            }
            payload.extend_from_slice(&config.commitment());
        }
        let stored = PAYLOAD.get_or_init(|| payload.clone().into_boxed_slice());
        if stored.as_ref() != payload {
            return Err(io::Error::other("another paid genesis already selected in this process"));
        }
        let mut genesis = GenesisBlock { coinbase_payload: stored, ..DEVNET_GENESIS };
        genesis.hash_merkle_root = crate::merkle::calc_hash_merkle_root(genesis.build_genesis_transactions().iter());
        let mut money = MuHash::new();
        for (outpoint, entry) in self.utxos() {
            money.add_utxo(&outpoint, &entry);
        }
        genesis.utxo_commitment = money.finalize();
        genesis.hash = Header::from(&genesis).hash;
        let domain = crate::palw_attempt_v2::palw_network_domain_v2_for(NETWORK.to_string().as_bytes(), Some(genesis.hash));
        if self.direct.is_none() { self.predecessor.rounds(domain.as_bytes())?; }
        Ok(genesis)
    }

    pub fn summary(&self) -> io::Result<serde_json::Value> {
        let genesis = self.genesis()?;
        let mut summary = serde_json::json!({
            "network": NETWORK.to_string(), "manifestSha256": faster_hex::hex_string(&self.pin),
            "genesis": genesis.hash, "utxoCommitment": genesis.utxo_commitment,
            "premineTxid": self.premine_txid(), "bondCount": self.registry().len(),
            "predecessorPlan": self.predecessor.id(), "capacityPolicy": self.stage_policy().id(),
            "fullDaa": self.full_daa, "recoveryDaa": self.recovery_daa,
            "deferredAwardProfile": self.deferred_duty() || self.short_court(),
            "shortCourtProfile": self.short_court(),
            "panelMaxOriginals": self.panel().max_originals
        });
        if let Some(config) = &self.direct {
            let map = summary.as_object_mut().expect("manifest summary object");
            if let Some(rules) = self.carriage {
                map.insert("tb1CarriageRulesId".into(), serde_json::json!(rules.id()));
            }
            map.remove("predecessorPlan");
            map.remove("recoveryDaa");
            summary["tb1DirectService"] = serde_json::json!({
                "configuration": config.id(), "rulesId": config.registration_rules(), "openDaa": config.open_daa
            });
        }
        if self.native_market_only() {
            summary["nativeMarketOnly"] = true.into();
        }
        if self.split_genesis() {
            summary["splitGenesis"] = serde_json::json!(true);
        }
        if self.equal_allocation() {
            summary["modelAllocationVersion"] = serde_json::json!(4);
        }
        if self.initial_catalog() {
            let mut rows: Vec<_> = self.initial.iter().map(|m| m.summary(self.genesis_hash)).collect();
            if self.prebound_fleet() {
                rows[0]["boundAtGenesis"] = true.into();
            }
            summary["genesisModels"] = serde_json::Value::Array(rows);
        }
        if let Some((model, artifact)) = self.deferred_listing() {
            summary["deferredListing"] = serde_json::json!({"model": model, "artifact": artifact});
        }
        Ok(summary)
    }
}

#[cfg(test)]
mod profile_identity_tests;
