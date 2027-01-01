//! Optional per-packet fee authority for the selected common assignment.
pub(in crate::palw_tb1_holder) mod action_journal;
pub(in crate::palw_tb1_holder) mod autonomy_policy;
use autonomy_policy::{PacketCost, ResidentPacket};
mod edge_booking;
mod minimal_payment;
mod joint_fee;
mod job_preflight;
pub(super) mod job_resources;
mod turns;
mod schedule_fee;

fn lease_capacity_hold(error: &io::Error) -> bool {
    use kaspa_consensus_core::palw_state_v2::fast_cycle::LeaseCapacityHold;
    error.kind() == io::ErrorKind::InvalidData && error.get_ref().is_some_and(|cause| cause.is::<LeaseCapacityHold>())
}

/// A transient reason to examine an existing authorization sooner.
/// It cannot authorize a Job, change its terms or certify a payment.
#[derive(Debug, Clone, Copy)]
pub(super) struct Demand {
    pub job: kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    pub root: Hash64,
    pub selected: kaspa_consensus_core::palw_state_v2::confirmation_quantity::ConfirmationQuantity,
    pub depth: u32,
    pub work_le: Hash64,
    pub generation: u64,
    pub daa: u64,
}

pub(super) struct JobFunding<'a> {
    pub(super) demand: Option<Demand>,
    fees: &'a mut Fees,
    config: &'a Config,
    spent: &'a dyn Fn(TransactionOutpoint) -> bool,
    selected: Option<job_preflight::QuotedSource>,
}
mod publication_clock;
pub(super) mod role;
use super::{Exchange, handover_votes, read_key};
pub(in crate::palw_tb1_holder) use action_journal::SendPermit;
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::Config,
    palw_state_v2::PalwBondKeyV2,
    palw_tb1::{
        common_role::RoleSource,
        ready_carrier,
        rebootstrap::RecoveryPurpose,
        vss_public::{funding, successor_ready::CommonVssEpoch},
    },
    tx::{Transaction, TransactionOutpoint},
};
use std::{
    collections::{HashMap, HashSet},
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

use misaka_palw_remote::tb1_exposure::resident_authority::legacy::{CommonFeePlanV1 as Plan, CommonFeeEntryV1 as Entry};

pub(super) struct Fees {
    _named_scope: crate::palw_tb1_holder::fee_scope::Lease,
    journal: std::path::PathBuf,
    rows: Vec<(Hash64, String, Option<TransactionOutpoint>)>,
    // Exact scopes in the signed plan, indexed once for ordinary ROLE publication.
    named_packets: HashSet<(Hash64, String)>,
    named_inputs: HashSet<TransactionOutpoint>,
    // A removed duty file cannot turn a resident reservation into a fresh
    // named payment. This ID only vetoes duplicate use of the named row.
    retained_role_worker: Option<Hash64>,
    // Static, original-generation packet/input entries in an authenticated two-generation plan.
    original_v7_inputs: HashMap<TransactionOutpoint, (Hash64, String)>,
    income_rows: HashSet<usize>,
    resident_policies: HashSet<Hash64>,
    resident_job_policies: HashSet<Hash64>,
    resident_lease_policies: HashSet<Hash64>,
    minimal_randomness_policies: HashSet<Hash64>,
    minimal_review_policies: HashSet<Hash64>,
    minimal_miner_policies: HashSet<Hash64>,
    resident_mining_policies: HashSet<Hash64>,
    split_role: bool,
    role_publication_policies: HashSet<Hash64>,
    v7_role_sources: HashMap<(Hash64, u16), HashSet<TransactionOutpoint>>,
    /// One bounded history scan per authorized fee entry, across role handovers.
    batch_cursors: Vec<Option<Hash64>>,
    next: usize,
    progress: Option<turns::Progress>,
    cap: u64,
    payer: libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair,
    policy: Option<autonomy_policy::Policy>,
    minimal_payments: Option<minimal_payment::Policy>,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

// Match the public fee authority without mounting a signer or its journal.
// A generation extension must retain the complete original scope. The worker
// verifies its selected role and generation before using any appended input.
pub(in crate::palw_tb1_holder) fn preflight(
    root: &Path, params: &kaspa_consensus_core::config::params::Params, publication: Option<Hash64>,
) -> io::Result<()> {
    let duty = super::duty_keys::Worker::read_policy(root, params)?;
    let Some(plan) = read_fee_plan(&root.join("common-fees.json"))? else {
        if params.palw_fast_final600.is_some() {
            return Err(invalid("FastFinal600 requires common fee authority"));
        }
        return Ok(());
    };
    if plan.genesis != params.genesis.hash || plan.maximum_fee_sompi == 0 {
        return Err(invalid("common fee authority differs from the configured genesis or lacks a cap"));
    }
    let generation_pool = duty.as_ref().is_some_and(|(terms, _, _)| terms.version == 2);
    let next = if super::allows_fee_extension(params) || generation_pool {
        read_fee_plan(&root.join("common-fees-next.json"))?
    } else {
        None
    };
    if let Some(next) = &next {
        if next.genesis != plan.genesis || next.maximum_fee_sompi != plan.maximum_fee_sompi
            || next.entries.len() <= plan.entries.len() || !next.entries.starts_with(&plan.entries)
        {
            return Err(invalid("successor fee plan changes the original authority"));
        }
    }
    let effective = next.as_ref().unwrap_or(&plan);
    effective.validate()?;
    if publication.is_some_and(|id| !effective.entries.iter().any(|row|
        row.assignment == id && row.packet == "resident-mining-group-v2.packet" && row.outpoint == "ordinary-policy"
    )) {
        return Err(invalid("resident mining publication lacks approved fee authority for this schedule"));
    }
    let id = autonomy_policy::plan_id(&borsh::to_vec(effective)?);
    autonomy_policy::preflight(root, params, id)
}

fn read_fee_plan(path: &Path) -> io::Result<Option<Plan>> {
    let Some(bytes) = bounded_packet(path, 1024 * 1024)? else { return Ok(None) };
    Ok(Some(serde_json::from_slice(&bytes)?))
}

/// A named original action has no authority over an appended generation's roots.
fn uses_original_source(
    original: &HashMap<TransactionOutpoint, (Hash64, String)>,
    point: TransactionOutpoint, assignment: Hash64, packet: &str,
) -> io::Result<bool> {
    match original.get(&point) {
        None => Ok(false),
        Some((id, name)) if *id == assignment && name == packet => Ok(true),
        Some(_) => Err(invalid("original ROLE fee input cannot fund another assignment or packet")),
    }
}

/// Both generations recheck their chosen coin at the journal's signature boundary.
fn check_role_source(native: &dyn ConsensusApi, point: TransactionOutpoint, entry: &kaspa_consensus_core::tx::UtxoEntry,
    spent: &impl Fn(TransactionOutpoint) -> bool) -> io::Result<()> {
    if native.is_consensus_in_transitional_ibd_state() || spent(point) || job_preflight::selected_coin(native, point)?.as_ref() != Some(entry)
        || native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&point) {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(())
}

impl Fees {
    fn reload_ordinary_if_pending(&mut self) -> io::Result<()> {
        if let Some(policy) = &mut self.policy {
            policy.reload_if_pending(&self.journal)?;
        }
        Ok(())
    }

    /// An absent worker cannot spend, but its previous resident reservations
    /// still exclude duplicate payment by the named packet lane.
    pub(super) fn restore_public_reservations(&mut self) -> io::Result<()> {
        if !self.role_publication_policies.is_empty() && !self.rows.is_empty() {
            self.retained_role_worker = bounded_packet(&self.journal.join("resident-duty-key-authority-v1"), 64)?
                .map(|raw| raw.try_into().map(Hash64::from_bytes).map_err(|_| invalid("invalid retained ROLE authority")))
                .transpose()?;
        }
        Ok(())
    }

    fn observe_income(&mut self, native: &dyn ConsensusApi, config: &Config, tip: Hash64) -> io::Result<()> {
        if let Some(policy) = &mut self.policy
            && let Err(error) = policy.observe_reinvestment(&self.journal, native, config, tip)
            && error.kind() != io::ErrorKind::WouldBlock
        {
            return Err(error);
        }
        Ok(())
    }


    pub fn open(root: &Path, genesis: Hash64, allow_extension: bool, v7: Option<(Hash64, Hash64, Hash64)>) -> io::Result<Option<Self>> {
        Self::open_in(root, root, genesis, allow_extension, v7)
    }

    pub(super) fn open_in(
        custody: &Path,
        journal: &Path,
        genesis: Hash64,
        allow_extension: bool,
        v7: Option<(Hash64, Hash64, Hash64)>,
    ) -> io::Result<Option<Self>> {
        let Some(mut plan) = read_fee_plan(&journal.join("common-fees.json"))? else {
            if !journal.join("ready-fees.json").try_exists()? && journal.try_exists()? {
                autonomy_policy::check_inventory(journal, None, None)?;
            }
            return Ok(None);
        };
        if plan.genesis != genesis || plan.maximum_fee_sompi == 0 || (plan.entries.is_empty() && v7.is_none()) {
            return Err(invalid("invalid common TB1 fee authority"));
        }
        // The selected custodian keeps its original key, configuration and signed outbox.
        // Each added packet goes through the same input and packet uniqueness checks below.
        let mut original_v7_inputs = HashMap::new();
        if (allow_extension || v7.is_some()) && let Some(next) = read_fee_plan(&journal.join("common-fees-next.json"))? {
            if next.genesis != plan.genesis
                || next.maximum_fee_sompi != plan.maximum_fee_sompi
                || next.entries.len() <= plan.entries.len()
                || !next.entries.starts_with(&plan.entries)
            {
                return Err(invalid("isolated TB1 fee extension changes the original authority"));
            }
            if let Some((policy, initial_assignment, initial_authority)) = v7 {
                for row in &plan.entries {
                    let point = role::original_fee_input(row, initial_assignment, initial_authority)?;
                    if original_v7_inputs.insert(point, (row.assignment, row.packet.clone())).is_some() {
                        return Err(invalid("duplicate original ROLE fee input"));
                    }
                }
                for row in &next.entries[plan.entries.len()..] {
                    if !role::is_v7_extension(policy, row)? {
                        return Err(invalid("isolated v7 extension changes a different holder authority"));
                    }
                }
            }
            plan = next;
        }
        if plan.entries.is_empty() {
            return Err(invalid("successor-only funding requires dedicated extension inputs"));
        }
        use misaka_palw_remote::tb1_exposure::resident_authority::duty_keys::ISOLATED_SPLIT_FEE_TOKEN;
        let split_role = plan.entries.iter().any(|e| e.packet == ISOLATED_SPLIT_FEE_TOKEN);
        if split_role {
            plan.validate()?;
            if v7.is_some() || !original_v7_inputs.is_empty() {
                return Err(invalid("split ROLE cannot replace a generation reserve"));
            }
        }
        let plan_bytes = borsh::to_vec(&plan)?;
        let plan_id = autonomy_policy::plan_id(&plan_bytes);
        let mut inputs = HashSet::new();
        let mut packets = HashSet::new();
        let mut rows = Vec::new();
        let mut income_rows = HashSet::new();
        let mut resident_policies = HashSet::new();
        let mut resident_job_policies = HashSet::new();
        let mut resident_lease_policies = HashSet::new();
        let mut minimal_randomness_policies = HashSet::new();
        let mut minimal_review_policies = HashSet::new();
        let mut minimal_miner_policies = HashSet::new();
        let mut resident_mining_policies = HashSet::new();
        let mut role_publication_policies = HashSet::new();
        let mut v7_role_sources: HashMap<_, HashSet<_>> = HashMap::new();
        for e in plan.entries {
            if e.outpoint == "ordinary-policy" {
                let policies = match e.packet.as_str() {
                    "fast-cycle-resident.packet" => &mut resident_policies,
                    "resident-job-v2.packet" => &mut resident_job_policies,
                    "resident-cycle-lease-v1.packet" => &mut resident_lease_policies,
                    "minimal-randomness-resident-v2.packet" => &mut minimal_randomness_policies,
                    "minimal-review-resident-v2.packet" => &mut minimal_review_policies,
                    "minimal-miner-resident-v2.packet" => &mut minimal_miner_policies,
                    "resident-mining-group-v2.packet" => &mut resident_mining_policies,
                    ISOLATED_SPLIT_FEE_TOKEN | misaka_palw_remote::tb1_exposure::resident_authority::duty_keys::DUTY_KEY_FEE_TOKEN => &mut role_publication_policies,
                    _ => return Err(invalid("unknown explicit resident funding purpose")),
                };
                if e.assignment == Hash64::default() || !policies.insert(e.assignment) {
                    return Err(invalid("invalid explicit resident fee authority"));
                }
                continue;
            }
            let point = if e.outpoint == "service-income" {
                if is_gc2_packet(&e.packet) {
                    return Err(invalid("earned income cannot replace a native GC2 reservation"));
                }
                income_rows.insert(rows.len());
                None
            } else if e.outpoint == "gc2-reservation" {
                if !is_gc2_packet(&e.packet) {
                    return Err(invalid("GC2 reservation may fund only a named GC2 service packet"));
                }
                None
            } else {
                let point = crate::palw_producer::parse_outpoint(&e.outpoint).map_err(io::Error::other)?;
                if !inputs.insert(point) || kaspa_consensus_core::config::drill::palw_t12_public_genesis_txid_v1(&point.transaction_id)
                {
                    return Err(invalid("duplicate or ineligible fee input"));
                }
                Some(point)
            };
            if !packets.insert((e.assignment, e.packet.clone()))
                || e.packet.is_empty()
                || e.packet.len() > 255
                || !e.packet.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'.')
            {
                return Err(invalid("duplicate or invalid common fee input or packet name"));
            }
            if let Some(generation) = role::fee_generation(&e.packet)? {
                let source = point.ok_or_else(|| invalid("isolated ROLE reserve requires a real named input"))?;
                v7_role_sources.entry((e.assignment, generation)).or_default().insert(source);
                continue;
            }
            rows.push((e.assignment, e.packet, point));
        }
        let payer = libcrux_ml_dsa::ml_dsa_87::generate_key_pair(read_key(&custody.join("ready-fee.seed"))?);
        let policy = autonomy_policy::Policy::mount(journal, genesis, plan_id, &payer.verification_key)?;
        if policy.as_ref().is_some_and(|p| p.has_continuation() && (!split_role || !p.supports_three_lanes())) {
            return Err(invalid("TB1 continuation requires the isolated split fee token"));
        }
        if split_role && !policy.as_ref().is_some_and(|p| p.has_split_sources()) {
            return Err(invalid("split ROLE requires contiguous outputs of one payer transaction and change authority"));
        }
        if !original_v7_inputs.is_empty() && v7_role_sources.is_empty() {
            return Err(invalid("appended v7 publication has no dedicated generation inputs"));
        }
        if !v7_role_sources.is_empty() {
            let roots = v7_role_sources.values().flatten().copied().collect();
            if role_publication_policies.len() != 1 || !v7_role_sources.keys().all(|(id,_)| role_publication_policies.contains(id))
                || !resident_lease_policies.is_empty() || !resident_job_policies.is_empty() || !resident_policies.is_empty()
                || !minimal_randomness_policies.is_empty() || !minimal_review_policies.is_empty()
                || !minimal_miner_policies.is_empty() || !resident_mining_policies.is_empty()
                || policy.as_ref().is_none_or(|p| !p.has_only_sources(&roots))
            {
                return Err(invalid("isolated ROLE reserves require one dedicated payer mandate with the exact generation inputs"));
            }
        }
        let minimal_payments = minimal_payment::Policy::open(journal, genesis, plan_id, &payer.verification_key)?;
        autonomy_policy::check_inventory(journal, policy.as_ref(), minimal_payments.as_ref().map(|p| p.inventory_id()))?;
        if (!resident_lease_policies.is_empty() || !resident_job_policies.is_empty() || !resident_policies.is_empty() || !minimal_randomness_policies.is_empty() || !minimal_review_policies.is_empty() || !minimal_miner_policies.is_empty() || !resident_mining_policies.is_empty() || !role_publication_policies.is_empty()) && policy.is_none() {
            return Err(invalid("resident fee plan requires signed finite operation authority"));
        }
        if !income_rows.is_empty() && policy.as_ref().is_none_or(|policy| !policy.permits_income()) {
            return Err(invalid("service-income fee rows require signed finite income authority"));
        }
        if let Some(p) = &policy {
            p.check_key_pool(journal, split_role, &inputs, &role_publication_policies)?;
        }
        // A static fee plan retains its existing scheduling and disk layout.
        // Restore the hint only after opening every authoritative journal.
        let progress = if policy.is_some() || minimal_payments.is_some() {
            Some(turns::Progress::open(journal, plan_id, rows.len())?)
        } else { None };
        let mut fees = Self {
            _named_scope: crate::palw_tb1_holder::fee_scope::Lease::ordinary(genesis, inputs.iter().copied())?,
            journal: journal.into(),
            retained_role_worker: None,
            batch_cursors: vec![None; rows.len()],
            rows,
            named_packets: packets,
            named_inputs: inputs,
            income_rows,
            resident_policies,
            resident_job_policies,
            resident_lease_policies,
            minimal_randomness_policies,
            minimal_review_policies,
            minimal_miner_policies,
            resident_mining_policies,
            split_role,
            role_publication_policies,
            v7_role_sources,
            original_v7_inputs,
            next: progress.as_ref().map_or(0, turns::Progress::named),
            progress,
            cap: plan.maximum_fee_sompi,
            payer,
            policy,
            minimal_payments,
        };
        if genesis == super::PALW_T12_GENESIS.hash {
            fees.restore_public_reservations()?;
        }
        Ok(Some(fees))
    }
}

fn submitted_packet(root: &Path, assignment: Hash64, name: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
    bounded_packet(&root.join(format!("approved-{assignment}")).join(name), limit)
}

pub(in crate::palw_tb1_holder) fn bounded_packet(path: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !file.metadata()?.is_file() || file.metadata()?.len() > limit as u64 {
        return Err(invalid("invalid signed common TB1 packet"));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(invalid("oversized signed common TB1 packet"));
    }
    Ok(Some(bytes))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Publication {
    Freeze,
    Batch,
    Reference,
}

impl Publication {
    fn permitted(self, native: &dyn ConsensusApi, tip: Hash64, epoch: &CommonVssEpoch, purpose: RecoveryPurpose,
        parent: (u64, u64)) -> io::Result<bool> {
        use kaspa_consensus_core::palw_tb1::split_windows::Service;
        let service = match self {
            Self::Freeze => Service::ShortFreeze,
            Self::Batch => Service::Release,
            Self::Reference => Service::Certificate,
        };
        let round = &epoch.plan.rounds[purpose.ordinal() as usize];
        let event = purpose != RecoveryPurpose::Role && native.palw_tb1_event_service(tip, epoch.assignment)?;
        let candidate = native.palw_tb1_candidate_clock(tip)?;
        if candidate.1 != native.get_virtual_daa_score() { return Ok(false); }
        publication_clock::permits(parent, candidate, round.release_from_daa..round.deadline_exclusive_daa, event, |daa| {
            native.palw_tb1_service_permits(tip, epoch.assignment, purpose, service, daa)
        })
    }

    fn from_name(name: &str) -> Option<(Self, Hash64)> {
        let stem = name.strip_suffix(".packet")?;
        let (stage, raw) = if let Some(round) = stem.strip_prefix("release-batch-") {
            (Self::Batch, round)
        } else if let Some(round) = stem.strip_prefix("freeze-certificate-") {
            (Self::Freeze, round)
        } else {
            (Self::Reference, stem.strip_prefix("certificate-reference-")?)
        };
        let round: Hash64 = raw.parse().ok()?;
        (round.to_string() == raw).then_some((stage, round))
    }
}

/// Compare with the transaction reconstructed under the live fee authority.
/// The carrier signer is deterministic. Comparing the full wire encoding also
/// checks signature, change and mass if a configuration or UTXO changed.
#[cfg(test)]
fn retain_funded_transaction(root: &Path, point: TransactionOutpoint, tx: &Transaction) -> io::Result<()> {
    let name = format!("common-fee-{}-{}.borsh", point.transaction_id, point.index);
    let bytes = borsh::to_vec(tx)?;
    match bounded_packet(&root.join(&name), bytes.len())? {
        Some(previous) if previous == bytes => Ok(()),
        Some(_) => Err(invalid("funded TB1 transaction differs from the signed outbox")),
        None => super::retain_once(root, &name, &bytes),
    }
}

fn is_gc2_packet(name: &str) -> bool {
    misaka_palw_remote::tb1_exposure::resident_authority::legacy::is_gc2_fee_packet(name)
}
fn gc2_packet(root: &Path, native: &dyn ConsensusApi, tip: Hash64, slot: Hash64, name: &str) -> io::Result<Option<Vec<u8>>> {
    use kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::Gc2PublicationAction;
    let reference = match name {
        "gc2-preparation.packet" => Some(Gc2PublicationAction::Preparation),
        "gc2-close.packet" => Some(Gc2PublicationAction::Close),
        "gc2-certificate.packet" => Some(Gc2PublicationAction::Certificate),
        _ => None,
    };
    if let Some(action) = reference {
        return native.palw_gc2_publication_payload_v1(tip, slot, action);
    }
    if !is_gc2_packet(name) {
        return Ok(None);
    }
    let limit = if matches!(name, "gc2-consent.packet" | "gc2-batch.packet") {
        65536
    } else {
        kaspa_consensus_core::palw_tb1::vss_public::funding::MAX_PACKET_BYTES
            .max(kaspa_consensus_core::palw_tb1::ready_carrier::READY_PACKET_BYTES)
    };
    bounded_packet(&root.join(format!("gc2-{slot}-{name}")), limit)
}
#[allow(clippy::too_many_arguments)]
fn gc2_budget_transaction(
    root: &Path,
    native: &dyn ConsensusApi,
    config: &Config,
    tip: Hash64,
    epoch: u64,
    slot: Hash64,
    name: &str,
    packet: &[u8],
    cap: u64,
    payer: &libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair,
    mut policy: Option<&mut autonomy_policy::Policy>,
    spent: &impl Fn(TransactionOutpoint) -> bool,
) -> io::Result<Option<Transaction>> {
    use kaspa_consensus_core::{palw_state_v2::gc2_dealer_publication::Gc2StageFunding, tx::PopulatedTransaction};
    let payer_id = kaspa_hashes::blake2b_512_address_payload(payer.verification_key.as_ref());
    let digest = blake2b_simd::blake2b(packet);
    let mut hints = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if let Some(context) = state.gc2_publication_context(&config.params, tip, slot)? {
            hints = Some(state.gc2_stage_wallet_sources(&context)?);
        }
        Ok(())
    })?;
    let Some(hints) = hints else { return Ok(None) };
    let _lease = kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1(8 * 1024 * 1024)
        .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why.to_string()))?;
    let intent = format!("gc2-fee-{slot}-{name}.inputs");
    let original = bounded_packet(&root.join(&intent), 4 + 64 * 68)?
        .map(|raw| borsh::from_slice::<Vec<TransactionOutpoint>>(&raw))
        .transpose()?;
    if original.as_ref().is_some_and(|v| v.is_empty() || v.len() > 64 || v.iter().enumerate().any(|(i, p)| v[..i].contains(p))) {
        return Err(invalid("GC2 stored sponsor intent lost its unique original source subset"));
    }
    // A crash after committing the payer row but before the GC2 input
    // projection must never cause the selector to sort a different subset.
    let action=action_id(config.params.genesis.hash,slot,name)?;
    let booked=policy.as_deref().map(|p|p.gc2_inputs(action)).transpose()?.flatten();
    if let (Some(saved),Some(held))=(&original,&booked) && saved!=held {
        return Err(invalid("GC2 input projection differs from the original payer reservation"));
    }
    let pinned=original.as_ref().or(booked.as_ref());
    let selected=pinned.map(Vec::as_slice).unwrap_or(&hints);
    let generation=native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
    let mut candidates = Vec::new();
    for point in selected {
        if spent(*point) || kaspa_consensus_core::config::drill::palw_t12_public_genesis_txid_v1(&point.transaction_id) {
            continue;
        }
        if policy.as_deref().is_some_and(|p|p.input_busy(action,*point)){continue;}
        let Some(entry) = job_preflight::selected_coin(native,*point)? else {
            continue;
        };
        if kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key) != Some(payer_id)
            || native.palw_bond_payout_payload_v2(PalwBondKeyV2(*point)).is_some()
            || entry.is_coinbase
                && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                    entry.block_daa_score,
                    native.get_virtual_daa_score(),
                    config.params.coinbase_spend_maturity(),
                    None,
                )
        {
            continue;
        }
        let lock = format!("common-fee-{}-{}", point.transaction_id, point.index);
        if bounded_packet(&root.join(lock), 64)?.is_some_and(|v| v.as_slice() != digest.as_bytes()) {
            continue;
        }
        candidates.push((*point, entry));
    }
    if let Some(original) = pinned {
        if candidates.iter().map(|(p, _)| *p).ne(original.iter().copied()) {
            return Ok(None);
        }
    } else {
        candidates.sort_by_key(|(p, e)| (std::cmp::Reverse(e.amount), p.transaction_id, p.index));
    }
    let mut proofs = Vec::new();
    let mut usable = Vec::new();
    for (point, entry) in candidates {
        let Some(quote) = native.palw_gc2_stage_funding_v1(tip, slot, packet, point)? else { return Ok(None) };
        if quote.sponsor() != payer_id || quote.input() != point || usable.len() >= quote.max_inputs() {
            return Ok(None);
        }
        let fee_cap = cap.min(quote.maximum_fee());
        proofs.push(quote);
        usable.push((point, entry));
        if pinned.is_some_and(|v| usable.len() < v.len()) {
            continue;
        }
        handover_votes::current(native, tip, epoch)?;
        let Some(prepared) = kaspa_pq_validator_core::palw_carrier::prepare_gc2_sponsor_group(
            config,
            &payer.verification_key,
            packet,
            &usable,
            fee_cap,
        )
        .map_err(io::Error::other)?
        else {
            continue;
        };
        let points: Vec<_> = usable.iter().map(|(point, _)| *point).collect();
        let binding = borsh::to_vec(&(
            config.params.genesis.hash,
            config.params.consensus_params_id(),
            config.params.consensus_schedule_id(),
            slot,
            name,
            fee_cap,
            &usable,
            prepared.unsigned_transaction(),
        ))?;
        let current = || -> io::Result<()> {
            job_preflight::check_publication(native,(tip,epoch,generation))?;
            for (point,entry) in &usable {
                if spent(*point) || job_preflight::selected_coin(native,*point)?.as_ref()!=Some(entry){
                    return Err(io::ErrorKind::WouldBlock.into());
                }
            }
            job_preflight::check_publication(native,(tip,epoch,generation))
        };
        current()?;
        if let Some(policy) = policy.as_deref_mut() {
            policy.authorize_change_sources(root, native, config, tip, epoch, &usable)?;
            let record = autonomy_policy::reservation(
                action,
                &binding,
                &usable,
                autonomy_policy::SourceClass::NativeGc2Reservation,
                &prepared,
                tip,
                epoch,
                native.get_virtual_daa_score(),
            )?;
            policy.reserve(root, config, record)?;
        }
        let tx = action_journal::sign_checked(
            root,
            action,
            &binding,
            &format!("gc2-fee-{slot}-{name}.signed"),
            original.is_some(),
            &prepared,
            payer,
            || {
                if let Some(policy) = policy.as_deref() {
                    policy.verify_held(action)?;
                }
                current()
            },
            || {
                current()?;
                super::retain_once(root, &intent, &borsh::to_vec(&points)?)?;
                for point in &points {
                    super::retain_once(root, &format!("common-fee-{}-{}", point.transaction_id, point.index), digest.as_bytes())?;
                }
                current()
            },
        )?;
        current()?;
        Gc2StageFunding::verify_group(
            &config.params,
            &proofs,
            &PopulatedTransaction::new(&tx, usable.iter().map(|(_, entry)| entry.clone()).collect()),
        )?;
        handover_votes::current(native, tip, epoch)?;
        if let Some(policy) = policy.as_deref_mut() {
            policy.note_signed_change(root, action, &tx)?;
        }
        return Ok(Some(tx));
    }
    Ok(None)
}

// Only the local successor's own funded Ready and its reconnect notice
// reach this gate. Public relays and joint Ready do not require custody.
fn check_funded_ready(root: &Path, duty: Option<(Hash64, usize)>, packet: &[u8]) -> io::Result<()> {
    if packet.starts_with(ready_carrier::COMMON_READY_TAG) {
        let (assignment, seat) = duty.ok_or_else(|| invalid("local common Ready lost its selected duty"))?;
        misaka_palw_remote::tb1_exposure::successor_dealer::common::check_local_ready_custody(root, assignment, seat, packet)?;
    }
    Ok(())
}

fn common_control_required(name: &str, payload: &[u8]) -> bool {
    name == "joint-ready.packet" || (name.starts_with("certificate-reference-") && !payload.starts_with(b"TB1CRA01"))
}
fn schedule_reservation_intent(name: &str) -> Option<Hash64> {
    name.strip_prefix("reservation-")?.strip_suffix(".packet")?.parse::<Hash64>().ok()
        .filter(|h| name == format!("reservation-{h}.packet"))
}
fn common_publication_ready(config:&Config, native: &dyn ConsensusApi, tip: Hash64, name: &str, tx: &Transaction) -> io::Result<bool> {
    if name == "joint-ready.packet" {
        use kaspa_consensus_core::palw_tb1::vss_public::successor_ready::COMMON_JOINT_TAG;
        let Some(RoleSource::Common(epoch)) = native.palw_tb1_role_source(tip)? else { return Ok(false); };
        if let Some(view)=native.palw_tb1_edge_projection(tip,epoch.assignment)? {
            let (blue,daa)=native.palw_tb1_candidate_clock(tip)?;
            let joint=view.joint_for_signing(native,&config.params,blue,daa)?;
            if tx.payload!=joint.payload() || !joint_fee::edge_unpaid(native,tip,joint.commitment(),joint.ready_blue())? {
                return Ok(false);
            }
            return misaka_palw_remote::tb1_exposure::worker::certificate::common_control_ready(native,tip,tx);
        }
        let [exec, panel, _] = &epoch.plan.rounds;
        let ready = exec.vss_and_freeze_blue[4].max(panel.vss_and_freeze_blue[4]);
        if tx.payload.strip_prefix(COMMON_JOINT_TAG) != Some(epoch.assignment.as_byte_slice())
            || native.palw_tb1_joint_ready(tip)?.is_some()
            || !joint_fee::unpaid(native, tip, epoch.assignment, ready)?
        {
            return Ok(false);
        }
    }
    if common_control_required(name, &tx.payload) {
        return misaka_palw_remote::tb1_exposure::worker::certificate::common_control_ready(native, tip, tx);
    }
    Ok(true)
}

fn named_binding(
    config: &Config, assignment: Hash64, name: &str, cap: u64, point: TransactionOutpoint,
    entry: &kaspa_consensus_core::tx::UtxoEntry, unsigned: &Transaction,
) -> io::Result<Vec<u8>> {
    borsh::to_vec(&(config.params.genesis.hash, config.params.consensus_params_id(),
        config.params.consensus_schedule_id(), assignment, name, cap, point, entry, unsigned))
}

pub(super) fn action_id(network: Hash64, assignment: Hash64, name: &str) -> io::Result<Hash64> {
    let bytes = borsh::to_vec(&(b"MISAKA/autonomous/funded-action/v1".as_slice(), network, assignment, name))?;
    Ok(Hash64::from_bytes(*blake2b_simd::blake2b(&bytes).as_array()))
}

// The request, reference and disclosure occupy one block. The quote prices
// the full signature script and the actual change of each distinct input.
fn check_final_mass(quotes: &[kaspa_pq_validator_core::palw_carrier::CarrierFeeQuote], limit: u64) -> io::Result<()> {
    if quotes.len() != 3 {
        return Err(invalid("resident Final requires three carrier quotes"));
    }
    check_group_mass(quotes, limit)
}

fn check_group_mass(quotes: &[kaspa_pq_validator_core::palw_carrier::CarrierFeeQuote], limit: u64) -> io::Result<()> {
    let mut remaining = [limit; 3];
    for quote in quotes {
        for (room, mass) in remaining.iter_mut().zip([quote.compute_mass, quote.transient_mass, quote.storage_mass]) {
            *room = room.checked_sub(mass).ok_or_else(|| invalid("resident group exceeds native block Mass"))?;
        }
    }
    Ok(())
}

// Only the existing fee input at this position in a complete, signed
// Final can be deduplicated. Other actions still exclude every pooled spend.
fn saved_final_spend(
    kind: u8, saved: Option<&[Transaction]>, index: usize, point: TransactionOutpoint,
) -> Option<&Transaction> {
    let tx = saved.filter(|txs| matches!(kind, 1 | 5) && txs.len() == 3)?.get(index)?;
    (tx.inputs.len() == 1 && tx.inputs[0].previous_outpoint == point).then_some(tx)
}

impl Exchange {
    fn dispatchable_publication(&mut self, tx: Transaction) -> io::Result<Option<Transaction>> {
        let warning = &mut self.last_warning;
        action_journal::publication_candidate(&self.root, tx, kaspa_core::time::unix_now(), || {
            if warning.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(30)) {
                kaspa_core::warn!("[palw-tb1-holder] RetryBudgetExhausted: funded publication retained for receipt reconciliation");
                *warning = Some(std::time::Instant::now());
            }
        })
    }

    fn funded_resident_group(&mut self,native:&dyn ConsensusApi,config:&Config,tip:Hash64,epoch:u64,
        pool_conflict:&impl Fn(TransactionOutpoint, Option<&Transaction>)->bool)->io::Result<bool>{
        use autonomy_policy::SourceClass;
        let protected = self.fast_cycle.as_ref().map(|w|w.protected_job_sources()).unwrap_or_default();
        let Some(worker)=&mut self.resident_mining else{return Ok(false)};
        let Some(fees)=&mut self.fees else{return Ok(false)};
        if !fees.resident_mining_policies.contains(&worker.id()){return Ok(false)}
        worker.check_successor_payer(&fees.payer.verification_key)?;
        let view = (tip, epoch, native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?);
        job_preflight::check_publication(native, view)?;
        // The scheduler takes a boolean hint. Never let an I/O failure there
        // turn into permission to reserve a different group.
        let read_error = std::cell::Cell::new(None);
        let choice = worker.next_plan(native, &config.params, tip, epoch, fees.payer.verification_key.as_slice(),
            |points, daa| {
                let policy = fees.policy.as_ref().ok_or_else(|| invalid("resident Original lacks signed monetary authority"))?;
                if points.iter().any(|point| pool_conflict(*point, None)) {
                    return Ok(super::resident_mining::OriginalUse::Hold);
                }
                let decision = policy.original_use(points, daa);
                if decision == super::resident_mining::OriginalUse::Fresh && !policy.has_original_capacity() {
                    return Ok(super::resident_mining::OriginalUse::Hold);
                }
                Ok(decision)
            },
            |point, saved, original_fee| {
                (original_fee || !protected.contains(&point)) && !pool_conflict(point, saved)
                    && match job_preflight::selected_coin(native, point) {
                        Ok(entry) => entry.is_some(),
                        Err(error) => { read_error.set(Some(error)); false }
                    }
            })?;
        if let Some(error) = read_error.into_inner() { return Err(error); }
        job_preflight::check_publication(native, view)?;
        let Some(plan) = choice else { return Ok(false) };
        if plan.original.as_ref().is_some_and(|p|p.original_fee_payer!=*fees.payer.verification_key.as_ref()){return Ok(false)}
        let policy=fees.policy.as_mut().ok_or_else(||invalid("resident mining group lacks signed finite monetary authority"))?;
        let saved = worker.saved_members(&plan)?;
        // Recheck the same owner at selection and just before publication.
        // The journal still verifies intent, exact signed bytes and authority.
        let conflicts = |index, point| pool_conflict(point, saved_final_spend(plan.kind, saved, index, point));
        let mut members=Vec::new();let mut used=HashSet::new();let mut total_fee=0u64;
        let mut group_quotes = Vec::new();
        let mut pending_input = 0u64;
        let mut pending_fees = 0u64;
        let mut pending_storage = 0u64;
        let mut order = plan.payloads.iter().enumerate().map(|(index, payload)| {
            let action = action_id(config.params.genesis.hash, worker.id(), &format!("mining-{}-{index}", plan.id))?;
            Ok((index, payload, action))
        }).collect::<io::Result<Vec<_>>>()?;
        if matches!(plan.kind, 1 | 5) {
            // Account for pinned spends first, then price the largest disclosure
            // before an inexpensive member can take its only eligible input.
            order.sort_by_key(|(_, payload, action)| (!policy.has_reservation(*action), std::cmp::Reverse(payload.len())));
        }
        for (index, payload, action) in order {
            let(point,entry,class,prepared)=if let Some(original)=plan.original.as_ref().filter(|_|index==0){
                let point=original.original_fee_input;if conflicts(index, point){return Ok(false)}
                let Some(entry)=job_preflight::selected_coin(native, point)? else{return Ok(false)};
                let Some(authority)=native.palw_fast_job_original_funding_v1(tip,original.offer,payload,point)? else{return Ok(false)};
                if authority.claim()!=original.claim||authority.maximum_fee()!=original.original_fee_maximum{return Err(invalid("resident Original fee changes native signed scope"))}
                job_resources::bind(&self.root, config.params.genesis.hash, original.offer, point, action)?;
                let prepared=kaspa_pq_validator_core::palw_carrier::prepare_native_original_carrier(config,
                    &fees.payer.verification_key,&authority,&entry,payload.clone(),fees.cap).map_err(io::Error::other)?;
                let quote = kaspa_pq_validator_core::palw_carrier::quote_holder_carrier(
                    config, point, &entry, payload, fees.cap.min(authority.maximum_fee()), 0).map_err(io::Error::other)?;
                pending_storage = quote.storage_mass;
                group_quotes.push(quote);
                (point,entry,SourceClass::NativeOriginalReservation,prepared)
            }else{
                let fee_cap = if policy.has_reservation(action) {
                    fees.cap
                } else {
                    fees.cap.min(plan.group_cap.saturating_sub(total_fee)).min(policy.remaining_fees_after(pending_fees))
                };
                let cost = PacketCost { pending_sources: Some(&used), pending_input, pending_storage, ..PacketCost::selected_job(payload, fee_cap) };
                let Some((point,entry,class))=policy.select_ordinary(&self.root,native,config,tip,epoch,action,cost,
                    &|point|conflicts(index, point)||protected.contains(&point)||used.contains(&point)||plan.original.as_ref().is_some_and(|p|p.response_inputs.contains(&point)))? else{return Ok(false)};
                let (prepared, quote) = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier_with_quote(
                    config,&fees.payer.verification_key,point,&entry,payload.clone(),fees.cap).map_err(io::Error::other)?;
                if plan.payloads.len() > 1 || plan.kind == 4 {
                    pending_storage = pending_storage.checked_add(quote.storage_mass).ok_or_else(|| invalid("group storage overflow"))?;
                    group_quotes.push(quote);
                }
                (point,entry,class,prepared)
            };
            let fee=entry.amount.checked_sub(prepared.unsigned_transaction().outputs[0].value).ok_or_else(||invalid("resident group amount underflows"))?;
            if !policy.has_reservation(action) {
                pending_input = pending_input.checked_add(entry.amount).ok_or_else(|| invalid("group input overflow"))?;
                pending_fees = pending_fees.checked_add(fee).ok_or_else(|| invalid("group fee overflow"))?;
            }
            total_fee=total_fee.checked_add(fee).filter(|n|*n<=plan.group_cap).ok_or_else(||invalid("resident carrier group exceeds explicitly authorized total fee"))?;
            let binding=borsh::to_vec(&(b"MISAKA/resident-funded-group-member/v2".as_slice(),config.params.genesis.hash,
                config.params.consensus_params_id(),config.params.consensus_schedule_id(),worker.id(),plan.id,plan.lease,
                index as u32,plan.group_cap,fees.cap,point,&entry,prepared.unsigned_transaction()))?;
            let binding = policy.resident_binding(action, binding, matches!(plan.kind, 1 | 5).then_some(plan.deadline), saved.is_some())?;
            used.insert(point);
            members.push((index, (action, point, entry, class, prepared, binding)));
        }
        // Selection order never changes the signed wire group or journal positions.
        members.sort_by_key(|(index, _)| *index);
        let members: Vec<_> = members.into_iter().map(|(_, member)| member).collect();
        let daa = native.get_virtual_daa_score();
        let records = members.iter().map(|(action, point, entry, class, prepared, binding)| {
            autonomy_policy::reservation(*action, binding, &[(*point, entry.clone())], *class, prepared, tip, epoch, daa)
        }).collect::<io::Result<Vec<_>>>()?;
        if matches!(plan.kind, 1 | 5) {
            check_final_mass(&group_quotes, config.params.max_block_mass)?;
            policy.preflight_final(config, &records)?;
        } else if plan.original.is_some() {
            plan.check_original_window(native)?;
            check_group_mass(&group_quotes, config.params.max_block_mass)?;
            policy.preflight_original(config, &records)?;
        } else {
            check_group_mass(&group_quotes, config.params.max_block_mass)?;
        }
        // A full group ledger must not consume a fresh monetary grant.
        // Other independent duties can still use their own reservations.
        if !worker.publication_room(
            &config.params,
            &plan,
            members.iter().zip(&records).map(|((_, _, _, _, prepared, _), record)| {
                (prepared.unsigned_transaction(), record.signed_bytes)
            }),
        )? {
            kaspa_core::debug!("[palw-tb1-holder] resident group {} waits for journal or publication capacity", plan.id);
            return Ok(false);
        }
        let all_unspent=||->io::Result<()>{
            job_preflight::check_publication(native, view)?;
            plan.check_original_window(native)?;
            let locked=native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?;
            for (index, (_,point,entry,class,_,_)) in members.iter().enumerate() {
                if conflicts(index, *point)||job_preflight::selected_coin(native, *point)?.as_ref()!=Some(entry){return Err(io::ErrorKind::WouldBlock.into())}
                if *class==SourceClass::NativeOriginalReservation{
                    let original=plan.original.as_ref().ok_or_else(||invalid("dedicated Original source lost exact Job"))?;
                    let Some(authority)=native.palw_fast_job_original_funding_v1(tip,original.offer,&plan.payloads[0],*point)? else{return Err(io::ErrorKind::WouldBlock.into())};
                    if authority.claim()!=original.claim||authority.source_amount()!=entry.amount{return Err(io::ErrorKind::WouldBlock.into())}
                }else if locked.contains(point){return Err(io::ErrorKind::WouldBlock.into())}
            }
            let current=worker.preview(native,&config.params,tip,epoch,plan.kind,plan.subject)?.ok_or(io::ErrorKind::WouldBlock)?;
            if current.id!=plan.id||current.payloads!=plan.payloads||current.deadline!=plan.deadline||current.stage!=plan.stage{return Err(io::ErrorKind::WouldBlock.into())}
            job_preflight::check_publication(native, view)
        };
        // A stale member must not consume the group's finite budget.
        all_unspent()?;
        if worker.needs_source(native, &config.params, &plan, || job_preflight::check_publication(native, view))? {
            return Ok(false);
        }
        if matches!(plan.kind, 1 | 5) || plan.original.is_some() {
            policy.reserve_resident_group(&self.root, config, records)?;
        } else if records.len() == 1 {
            policy.reserve(&self.root, config, records.into_iter().next().unwrap())?;
        } else {
            // EXEC plus program disclosures, a material response or an
            // objective pair must not strand a partially booked prefix.
            policy.reserve_ordinary_group(&self.root, config, records)?;
        }
        all_unspent()?;
        let mut transactions=Vec::new();
        for (index, (action,point,entry,class,prepared,binding)) in members.iter().enumerate() {
            let tx = if let Some(previous) = saved {
                action_journal::restore_group_member(&self.root, *action, binding, prepared, &previous[index])?
            } else {
                action_journal::sign_reserved(&self.root,*action,binding,&format!("resident-group-member-{action}.borsh"),
                    prepared, &fees.payer, || {
                        policy.verify_held(*action)?;
                        all_unspent()
                    })?
            };
            if *class==SourceClass::NativeOriginalReservation{
                let original=plan.original.as_ref().ok_or_else(||invalid("Original funding scope disappeared"))?;
                let proof=native.palw_fast_job_original_funding_v1(tip,original.offer,&tx.payload,*point)?.ok_or(io::ErrorKind::WouldBlock)?;
                proof.verify_transaction(&config.params,&kaspa_consensus_core::tx::PopulatedTransaction::new(&tx,vec![entry.clone()]))?;
            }
            policy.note_signed_change(&self.root,*action,&tx)?;transactions.push(tx);
        }
        all_unspent()?;
        worker.publish(native,&config.params,tip,epoch,&plan,transactions, |tx| policy.check_shared_send(tx))
    }
    fn funded_minimal_payment(
        &mut self,native:&dyn ConsensusApi,config:&Config,tip:Hash64,epoch:u64,spent:&impl Fn(TransactionOutpoint)->bool,
    )->io::Result<Option<Transaction>>{
        let Some(fees)=&mut self.fees else{return Ok(None)};
        let Some(policy)=&mut fees.minimal_payments else{return Ok(None)};
        // This grant is independent of the ordinary payer. Recovery failure
        // closes this turn only; Lane::run has already advanced the cursor.
        policy.reload_if_pending(&fees.journal)?;
        handover_votes::current(native, tip, epoch)?;
        policy.check_params(&config.params)?;
        let progress = fees.progress.as_mut().ok_or_else(|| invalid("missing payment scan position"))?;
        let view = (tip, epoch, native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?);
        job_preflight::check_publication(native, view)?;
        let mut page = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if page.is_some() || state.last_point().is_none_or(|p| p.block != tip) {
                return Err(invalid("repeated or mismatched review payment snapshot"));
            }
            page = Some(state.scan_minimal_review_fee(policy.payer(), progress.position.payment)?);
            Ok(())
        })?;
        handover_votes::current(native, tip, epoch)?;
        let page = page.ok_or(io::ErrorKind::WouldBlock)?;
        // The position never authorizes payment. Advance even for an
        // unavailable approval so a later duty gets its own quotation.
        progress.position.payment = page.next;
        let Some(candidate) = page.candidate else { return Ok(None) };
        let (offer, allocation, lease) = (candidate.instruction.offer, candidate.instruction.allocation, candidate.lease);
        if !policy.permits(native, tip, epoch, lease)? { return Ok(None) }
        let Some(estimate) = native.palw_minimal_review_fee_quote_v1(tip, offer, allocation, 0)? else { return Ok(None) };
        if estimate.instruction != candidate.instruction || estimate.input != candidate.input
            || estimate.payer_key != *fees.payer.verification_key.as_ref() || estimate.parent != tip
        {
            return Err(invalid("review fee quote differs from the selected offer, role, input or payer"));
        }
        let action=policy.action(offer,allocation);
        if spent(estimate.input) {return Ok(None)}
        let Some(entry)=job_preflight::selected_coin(native, estimate.input)? else{return Ok(None)};
        let cap=fees.cap.min(policy.cap());
        let price=kaspa_pq_validator_core::palw_carrier::quote_minimal_review_fee_carrier(config,&estimate,&entry,cap).map_err(io::Error::other)?;
        let Some(quote)=native.palw_minimal_review_fee_quote_v1(tip,offer,allocation,price.fee_sompi)? else{return Ok(None)};
        let mut expected=estimate;expected.transaction_fee_sompi=price.fee_sompi;
        expected.change_sompi=expected.change_sompi.checked_sub(price.fee_sompi).ok_or_else(||invalid("minimal quote change underflows"))?;
        if quote!=expected{return Err(io::ErrorKind::WouldBlock.into())}
        let prepared=kaspa_pq_validator_core::palw_carrier::prepare_minimal_review_fee_carrier(
            config,&fees.payer.verification_key,&quote,&entry,cap).map_err(io::Error::other)?;
        let binding=borsh::to_vec(&(b"MISAKA/minimal-review-payment/v2".as_slice(),config.params.genesis.hash,
            config.params.consensus_params_id(),config.params.consensus_schedule_id(),lease,quote.instruction,
            quote.input,&entry,quote.payer_key,quote.recipient,quote.service_sompi,quote.transaction_fee_sompi,quote.change_sompi,
            quote.envelope,cap,prepared.unsigned_transaction()))?;
        job_preflight::check_publication(native, view)?;
        job_resources::bind(&self.root, config.params.genesis.hash, offer, quote.input, action)?;
        if policy.source_busy(action,quote.input){return Ok(None)}
        let action=policy.reserve(&self.root,&config.params,lease,&quote,&binding,&prepared,native.get_virtual_daa_score(),native,tip,epoch)?;
        let tx=action_journal::sign_reserved(&self.root,action,&binding,&format!("minimal-review-payment-{action}.borsh"),
            &prepared,&fees.payer,||{
                policy.verify_row(&self.root, action)?;
                handover_votes::current(native,tip,epoch)?;
                if spent(quote.input)||job_preflight::selected_coin(native, quote.input)?.as_ref()!=Some(&entry)
                    ||native.palw_minimal_review_fee_quote_v1(tip,offer,allocation,quote.transaction_fee_sompi)?.as_ref()!=Some(&quote){
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                job_preflight::check_publication(native, view)
            })?;
        quote.verify_transaction(&config.params,&kaspa_consensus_core::tx::PopulatedTransaction::new(&tx,vec![entry]))?;
        policy.verify_row(&self.root, action)?;
        policy.check_shared_send(&tx)?;
        job_preflight::check_publication(native, view)?;
        // Change remains under the original native fee lock; only the next actual debit
        // receipt can make it the source of a later earned-service quote.
        Ok(Some(tx))
    }
    fn funded_minimal_review(
        &mut self, native:&dyn ConsensusApi, config:&Config, tip:Hash64, epoch:u64,
        spent:&impl Fn(TransactionOutpoint)->bool,
    )->io::Result<Option<Transaction>> {
        let protected = self.fast_cycle.as_ref().map(|w|w.protected_job_sources()).unwrap_or_default();
        let Some(worker)=&mut self.minimal_review else{return Ok(None)};
        // The allocation's inclusion window was checked against a particular
        // candidate. A merge can change that candidate without changing tip.
        let generation = native.palw_producer_read_generation_v1();
        let Some(packet)=worker.fundable_packet(native,tip,epoch)? else{return Ok(None)};
        let clock = CandidateGuard::for_packet(&packet.payload, generation)?;
        clock.check(native)?;
        let Some(fees)=&mut self.fees else{return Ok(None)};
        let worker_policy=worker.id();
        // A P2/fast-cycle fee token does not authorize this new carrier purpose.
        if !(if packet.is_miner(){&fees.minimal_miner_policies}else{&fees.minimal_review_policies}).contains(&worker_policy){return Ok(None)}
        let policy=fees.policy.as_mut().ok_or_else(||invalid("minimal collector lacks explicit monetary authority"))?;
        let action=action_id(config.params.genesis.hash,worker_policy,&format!("minimal-review-{}",packet.action))?;
        let Some((point,entry,source_class))=policy.select_ordinary(&self.root,native,config,tip,epoch,action,PacketCost::selected_job(&packet.payload, fees.cap),&|p|spent(p)||protected.contains(&p))? else{return Ok(None)};
        let prepared=kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(
            config,&fees.payer.verification_key,point,&entry,packet.payload.clone(),fees.cap).map_err(io::Error::other)?;
        let binding=borsh::to_vec(&(b"MISAKA/minimal-review-funded/v2".as_slice(),
            config.params.genesis.hash,config.params.consensus_params_id(),config.params.consensus_schedule_id(),
            worker_policy,&packet,point,&entry,fees.cap,prepared.unsigned_transaction()))?;
        let reservation = autonomy_policy::reservation(action,&binding,&[(point,entry.clone())],source_class,
            &prepared,tip,epoch,native.get_virtual_daa_score())?;
        let view = (tip, epoch, generation.ok_or(io::ErrorKind::WouldBlock)?);
        if job_preflight::selected_coin(native, point)?.as_ref() != Some(&entry) || spent(point) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        job_preflight::check_publication(native, view)?;
        clock.check(native)?;
        policy.reserve(&self.root,config,reservation)?;
        let tx=action_journal::sign_reserved(&self.root,action,&binding,&format!("minimal-review-funded-{action}.borsh"),
            &prepared,&fees.payer,||{
                policy.verify_held(action)?;
                handover_votes::current(native,tip,epoch)?;
                if spent(point)||job_preflight::selected_coin(native, point)?.as_ref()!=Some(&entry)
                    ||native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&point)
                    ||worker.disposition(native,tip,epoch,&packet.payload,true)?!=super::minimal_review::Disposition::Ready {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                job_preflight::check_publication(native, view)?;
                clock.check(native)
            })?;
        policy.note_signed_change(&self.root,action,&tx)?;
        job_preflight::check_publication(native, view)?;
        Ok(Some(tx))
    }
    fn funded_fast_lease(
        &mut self,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        epoch: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<Option<Transaction>> {
        let Some(worker) = &mut self.fast_cycle else { return Ok(None) };
        let generation = native.palw_producer_read_generation_v1();
        let packet = match worker.fundable_lease(native, tip, epoch) {
            Ok(Some(packet)) => packet,
            Ok(None) => return Ok(None),
            Err(error) if lease_capacity_hold(&error) => {
                // This read-only admission probe did not enter the funding
                // journal. Keep existing duties moving on the same stable view.
                handover_votes::current(native, tip, epoch)?;
                if native.is_consensus_in_transitional_ibd_state() || native.palw_producer_read_generation_v1() != generation {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                if self.last_warning.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(30)) {
                    kaspa_core::warn!("[palw-tb1-holder] lease capacity held at {tip}: {error}");
                    self.last_warning = Some(std::time::Instant::now());
                }
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let worker_policy = packet.policy;
        let guard = CandidateGuard::for_resident(&packet.payload, generation, config)?;
        guard.check(native)?;
        let Some(fees) = &mut self.fees else { return Ok(None) };
        if !fees.resident_lease_policies.contains(&worker_policy) {
            return Ok(None);
        }
        let policy = fees.policy.as_mut().ok_or_else(|| invalid("lease funding lacks explicit signed monetary authority"))?;
        policy.fund_resident(
            &self.root, native, config, tip, epoch, worker_policy, ResidentPacket::Lease(&packet), guard, None,
            &fees.payer, fees.cap, &|point| spent(point) || worker.protects_job_source(point),
            || {
                if !native.palw_fast_cycle_lease_preflight_v1(tip, &packet.lease)? {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Ok(())
            },
        )
    }

    fn funded_fast_job(
        &mut self,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        epoch: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool,
        demand: Option<Demand>,
    ) -> io::Result<Option<Transaction>> {
        let Some(worker) = &mut self.fast_cycle else { return Ok(None) };
        let generation = native.palw_producer_read_generation_v1();
        if demand.is_some_and(|d| generation != Some(d.generation)) { return Ok(None); }
        let Some(fees) = &mut self.fees else { return Ok(None) };
        if let Some(policy) = fees.policy.as_mut() {
            policy.refresh_job_budget(&self.root)?;
        }
        let mut funding = JobFunding { fees, config, spent, selected: None, demand };
        let Some((worker_policy, packet)) = worker.fundable_job(native, tip, epoch, &mut funding)? else { return Ok(None) };
        // Applies also to retained packets with no fresh quote. The static
        // KEY pool is pinned for this policy. Recheck mutable spends again
        // in the signing callback below.
        if funding.conflicts(&packet.offer) {
            return Ok(None);
        }
        let quote = funding.selected;
        let trial = misaka_palw_remote::tb1_exposure::resident_authority::ResidentJobTrialV1 {
            template: packet.template, ordinal: packet.ordinal, offer: packet.offer.clone(),
        };
        let root = &self.root;
        job_resources::recheck(root, &config.params, native, tip, epoch, worker_policy, &trial)?;
        let guard = CandidateGuard::for_resident(&packet.payload, generation, config)?;
        guard.check(native)?;
        if !(if packet.offer.version == 2 { &fees.resident_job_policies } else { &fees.resident_policies }).contains(&worker_policy) {
            return Ok(None);
        }
        let policy = fees.policy.as_mut().ok_or_else(|| invalid("job funding lacks explicit signed monetary authority"))?;
        policy.fund_resident(
            &self.root, native, config, tip, epoch, worker_policy, ResidentPacket::Job(&packet), guard, quote.as_ref(),
            &fees.payer, fees.cap, &|point| spent(point) || worker.protects_job_source(point),
            || {
                job_resources::recheck(root, &config.params, native, tip, epoch, worker_policy, &trial)?;
                if job_preflight::conflicted(&packet.offer, &|point| spent(point)
                    || crate::palw_tb1_holder::fee_scope::key_in_use(config.params.genesis.hash, point))
                    || !super::fast_cycle::job_packet_ready(native, &config.params, tip, epoch, &packet)?
                {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Ok(())
            },
        )
    }

    fn funded_fast_cycle(
        &mut self,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        epoch: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<Option<Transaction>> {
        use kaspa_consensus_core::palw_fast_worker_v1::{PacketDispositionV1, packet_disposition};
        let Some(worker) = &mut self.fast_cycle else { return Ok(None) };
        let Some((worker_policy, holder, packet)) = worker.fundable_packet(native, tip, epoch)? else { return Ok(None) };
        let Some(fees) = &mut self.fees else { return Ok(None) };
        // This explicit entry is itself inside the payer-signed fee-plan hash.
        // A legacy static packet plan never authorizes recurring spending.
        let mut purpose=None;
        native.palw_tb1_read_schedule_state(tip,tip,&mut|state|{
            let Some((cycle,_))=state.fast_vss_round(packet.round)? else{return Ok(())};
            if cycle.plan.lease!=packet.lease||cycle.plan.cycle_sequence!=packet.sequence{
                return Err(invalid("resident fee changes original native randomness scope"))
            }
            purpose=Some(cycle.plan.version==2);Ok(())
        })?;
        handover_votes::current(native,tip,epoch)?;
        let Some(review)=purpose else{return Ok(None)};
        let authorized=if review{&fees.minimal_randomness_policies}else{&fees.resident_policies};
        if !authorized.contains(&worker_policy){return Ok(None)}
        let policy = fees.policy.as_mut().ok_or_else(|| invalid("resident funding lacks explicit signed monetary authority"))?;
        policy.fund_resident(
            &self.root, native, config, tip, epoch, worker_policy, ResidentPacket::Cycle(&packet), CandidateGuard(None), None, &fees.payer, fees.cap,
            &|point| spent(point) || worker.protects_job_source(point),
            || {
                if packet_disposition(
                    native, &config.params, tip, epoch, packet.lease, packet.sequence, packet.round, holder, &packet.payload,
                )? != PacketDispositionV1::Ready {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Ok(())
            },
        )
    }

    pub(in crate::palw_tb1_holder) fn check_standby_scope(
        &self,
        grant: &misaka_palw_remote::tb1_exposure::resident_authority::enrollment::Mandate,
        daa: u64,
    ) -> io::Result<()> {
        let worker = self.duty_keys.as_ref().ok_or_else(|| invalid("missing standby duty authority"))?;
        let fees = self.fees.as_ref().ok_or_else(|| invalid("missing standby fee plan"))?;
        let policy = fees.policy.as_ref().ok_or_else(|| invalid("missing standby payer authority"))?;
        if worker.id() != grant.duty_policy || policy.sponsor_id() != grant.fee_policy
            || !fees.role_publication_policies.contains(&worker.id()) || !policy.admission_window().contains(&daa)
            || daa >= grant.expires_daa || self.deferred_duty.is_some() || self.additional_successor.is_some()
        {
            return Err(invalid("standby requires one active common holder and its original payer"));
        }
        policy.check_continuation_send(daa)?;
        worker.check_staged_custody()?;
        let super::Settings::Follow(peers) = &self.settings else {
            return Err(invalid("standby requires the rotating common peer directory"));
        };
        peers.check_standby(worker.endpoint_id())
    }

    pub(in crate::palw_tb1_holder) fn require_operation_policy(
        &self,
        params: &kaspa_consensus_core::config::params::Params,
        has_archive: bool,
    ) -> io::Result<()> {
        let policy = self.fees.as_ref().and_then(|fees| fees.policy.as_ref());
        if self.fees.as_ref().is_some_and(|fees| fees.split_role)
            && !self.duty_keys.as_ref().is_some_and(|worker| worker.isolated_generation())
        {
            return Err(invalid("split ROLE funding is only available to an isolated v4 Holder"));
        }
        if let Some(worker) = self.duty_keys.as_ref().filter(|w| w.staged_duty()) {
            let fees = self.fees.as_ref().ok_or_else(|| invalid("ordinary Testnet12 duty lacks common-fees.json"))?;
            worker.check_staged_funding(&fees.role_publication_policies, !fees.v7_role_sources.is_empty(),
                policy.map(|p| p.admission_window()))?;
            // Do not strand signed packets or earlier obligations if fresh intake is unavailable.
            if !has_archive {
                kaspa_core::warn!("[palw-tb1-holder] no managed archive configured, new Testnet12 duty bindings disabled");
            }
            if let Err(error) = worker.check_staged_custody() {
                kaspa_core::warn!("[palw-tb1-holder] new Testnet12 duty bindings require existing custody keys: {error}");
            }
        }
        if params.palw_fast_final600.is_some() && policy.is_none() {
            return Err(invalid("FastFinal600 requires a verified signed autonomous operation policy before activation"));
        }
        if let Some(worker) = &self.resident_mining {
            let fees = self.fees.as_ref().filter(|fees| fees.resident_mining_policies.contains(&worker.id()))
                .ok_or_else(|| invalid("resident publication lacks its exact approved group fee policy"))?;
            worker.check_successor_payer(&fees.payer.verification_key)?;
        }
        if let Some(policy) = policy { policy.check_configured(params)?; }
        if let Some(policy) = self.fees.as_ref().and_then(|fees|fees.minimal_payments.as_ref()) { policy.check_params(params)?; }
        Ok(())
    }

    fn funding_scopes(&self) -> impl Iterator<Item = &Fees> {
        let additional = self.additional_successor.as_ref().and_then(|s| s.active.as_ref()).map(|(_, fees)| fees);
        self.fees.iter().chain(additional)
    }

    // Use the same candidate clock as the Lease/Job signing path. Earned
    // outputs and change depend on the virtual UTXO set even on unclocked packets.
    pub(in crate::palw_tb1_holder) fn funded_guard(
        &self, tx: &Transaction, generation: Option<u64>, config: &Config,
    ) -> io::Result<CandidateGuard> {
        let reused = self.funding_scopes().any(|fees| fees.policy.as_ref().is_some_and(|p| p.spends_income(tx) || p.spends_change(tx)));
        if reused || (self.schedule.enabled() && schedule_fee::publication(&tx.payload)) {
            return generation.map(|n| CandidateGuard(Some(n))).ok_or_else(|| io::ErrorKind::WouldBlock.into());
        }
        CandidateGuard::for_resident(&tx.payload, generation, config)
    }

    // Signature origins belong to the individual payer scopes, including
    // the additional successor; only dispatch attempts use the holder root.
    fn check_funded_send(&self, tx: &Transaction, daa: u64) -> io::Result<()> {
        let duty = self.current_assignment.map(|s| s.assignment).zip(self.selected_seat);
        if let Some(publication) = self.edge_outbox.iter().find(|item|item.packet()==tx.payload.as_slice()) {
            publication.recheck(&self.root, duty)?;
        } else {
            check_funded_ready(&self.root, duty, &tx.payload)?;
        }
        let enrollment = tx.payload.starts_with(kaspa_consensus_core::palw_tb1::common_role::intent::JOIN);
        let mut covered = false;
        if let Some(payer)=&self.edge_payer { payer.check_shared_send(tx)?; }
        for fees in self.funding_scopes() {
            if let Some(policy) = &fees.minimal_payments {
                policy.check_shared_send(tx)?;
            }
            if let Some(policy) = &fees.policy {
                policy.check_shared_send(tx)?;
                if enrollment && policy.check_enrollment_send(&fees.journal, tx, daa)? {
                    if covered { return Err(invalid("ambiguous enrollment payer")); }
                    covered = true;
                }
                policy.check_income_send(&fees.journal, tx, daa)?;
                policy.check_change_send(&fees.journal, tx, daa)?;
                policy.check_role_send(&fees.journal, tx, daa)?;
            }
        }
        if enrollment && !covered { return Err(invalid("missing enrollment payer reservation")); }
        Ok(())
    }

    pub(in crate::palw_tb1_holder) fn reserve_funded_send(
        &self, native: &dyn ConsensusApi, config: &Config, tx: &Transaction, now_ms: u64, daa: u64, tip: Hash64, epoch: u64,
        start: &super::StartDispatch,
    ) -> io::Result<SendPermit> {
        let recheck = || {
            if kaspa_consensus_core::palw_fast_final600::offer::is_payload(&tx.payload) {
                let view = (tip, epoch, native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?);
                job_preflight::check_publication(native, view)?;
                self.fast_cycle.as_ref().ok_or_else(||invalid("missing Job owner at dispatch"))?
                    .check_job_send(native, tip, epoch, tx)?;
                let payer = self.fees.as_ref().and_then(|fees| fees.policy.as_ref())
                    .ok_or_else(|| invalid("missing Job payer at dispatch"))?;
                payer.check_job_source_at_send(&self.root, native, config, tip, epoch, tx)?;
                job_preflight::check_publication(native, view)?;
            }
            self.check_funded_send(tx, daa)?;
            start.check(native, tip, epoch, daa, &tx.payload)
        };
        recheck()?;
        let projection=|publish|->io::Result<()> {
            for policy in self.funding_scopes().filter_map(|fees|fees.policy.as_ref()).chain(self.edge_payer.iter()) {
                if let Some(dir)=policy.signing_directory(tx) {
                    action_journal::forward(&self.root,dir,tx,publish)?;
                }
            }
            Ok(())
        };
        projection(false)?;
        // Opening another payer's journal can span a publication change.
        start.check(native, tip, epoch, daa, &tx.payload)?;
        let permit = if let [input] = tx.inputs.as_slice()
            && self.funding_scopes().any(|fees| fees.policy.as_ref().is_some_and(|p| p.relay_input(input.previous_outpoint))) {
            action_journal::reserve_key_at(&self.root, tx, now_ms, action_journal::KeySender::Primary, tip)?
        } else {
            action_journal::reserve_send_at(&self.root, tx, now_ms, tip, "holder")?
        };
        if permit == SendPermit::Ready {
            // A failed recheck leaves this attempt charged as unknown.
            projection(true)?;
            recheck()?;
        }
        Ok(permit)
    }

    /// Select only an artifact the worker authenticated on the current branch.
    /// The operator's packet token is never interpreted as a filesystem path.
    fn authorized_packet(
        &mut self,
        config: &Config,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        blue: u64,
        epoch: &CommonVssEpoch,
        name: &str,
        seat: usize,
    ) -> io::Result<Option<Vec<u8>>> {
        let dir = self.root.join(format!("common-tb1-{}", epoch.assignment));
        let on_branch = |cut: Option<Hash64>| -> io::Result<bool> {
            match cut {
                Some(cut) => native.is_chain_ancestor_of(cut, tip).map_err(io::Error::other),
                None => Ok(false),
            }
        };
        if name == "role-freeze.packet" {
            let terms = if epoch.epoch_number == 1 {
                Some(super::read_configuration(&self.root.join("initial-role-terms.borsh"))?)
            } else {
                None
            };
            return native.palw_tb1_role_freeze_payload(tip, epoch.assignment, terms.as_ref());
        }
        if name == "epoch-start.packet" {
            return native.palw_tb1_epoch_start_payload(tip, epoch.assignment);
        }
        if name == "joint-ready.packet" {
            use kaspa_consensus_core::palw_tb1::vss_public::successor_ready::{COMMON_JOINT_TAG, selected_purpose_ready_cut};
            let [exec, panel, _] = &epoch.plan.rounds;
            let (next, daa) = native.palw_tb1_candidate_clock(tip)?;
            if blue < exec.vss_and_freeze_blue[4].max(panel.vss_and_freeze_blue[4])
                || !in_phase(blue, next, exec.vss_and_freeze_blue[5].saturating_sub(1))
                || daa >= exec.release_from_daa
                || native.palw_tb1_joint_ready(tip)?.is_some()
            {
                return Ok(None);
            }
            for purpose in [RecoveryPurpose::Exec, RecoveryPurpose::Panel] {
                let start = epoch.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue[0];
                if selected_purpose_ready_cut(native, tip, purpose, blue.saturating_sub(start))?
                    .is_none_or(|cut| cut.round != epoch.round_ref(purpose) || cut.qualified_dealers().count() < 3)
                {
                    return Ok(None);
                }
            }
            let ready = exec.vss_and_freeze_blue[4].max(panel.vss_and_freeze_blue[4]);
            if !joint_fee::unpaid(native, tip, epoch.assignment, ready)? {
                return Ok(None);
            }
            if let Some(reason) = joint_fee::calendar_refusal(native, &config.params, tip, blue, epoch.assignment, (next, daa))? {
                if self.last_warning.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(30)) {
                    kaspa_core::warn!("[palw-tb1-holder] joint Ready fee withheld assignment={} tip={tip} candidate Blue={next} DAA={daa} EXEC Blue={} release DAA={}: {reason}",
                        epoch.assignment, exec.vss_and_freeze_blue[5], exec.release_from_daa);
                    self.last_warning = Some(std::time::Instant::now());
                }
                return Ok(None);
            }
            return Ok(Some([COMMON_JOINT_TAG.as_slice(), epoch.assignment.as_byte_slice()].concat()));
        }
        for (i, purpose) in RecoveryPurpose::ORDERED.into_iter().enumerate() {
            let round = epoch.round_ref(purpose);
            let times = epoch.plan.rounds[i].vss_and_freeze_blue;
            for dealer in 0..4 {
                if (times[3]..times[4]).contains(&blue)
                    && name == format!("ready-packet-{round}-{dealer}-{seat}")
                    && on_branch(self.ready_cuts[i][dealer])?
                {
                    let Some(raw) = handover_votes::read_record::<{ ready_carrier::COMMON_READY_PACKET_BYTES }>(&dir.join(name))?
                    else {
                        return Ok(None);
                    };
                    let (next, daa) = native.palw_tb1_candidate_clock(tip)?;
                    if next <= blue || !funding::can_fund_public_phase(&epoch.plan, purpose, 3, (next, daa)) {
                        return Ok(None);
                    }
                    if ready_carrier::check_common_ready_packet_at(&raw, epoch, purpose, next) != Some((dealer, seat)) {
                        return Err(invalid("selected common Ready packet differs"));
                    }
                    check_funded_ready(&self.root, Some((epoch.assignment, seat)), &raw)?;
                    return Ok(Some(raw.to_vec()));
                }
                let Some(phase) = times[..4].windows(2).position(|w| (w[0]..w[1]).contains(&blue)) else { continue };
                for index in 0..3 {
                    if name != format!("vss-{round}-{dealer}-{seat}-{phase}-{index}.packet") {
                        continue;
                    }
                    let (next, daa) = native.palw_tb1_candidate_clock(tip)?;
                    if next <= blue || !funding::can_fund_public_phase(&epoch.plan, purpose, phase, (next, daa)) {
                        return Ok(None);
                    }
                    if !on_branch(self.common_public_cuts[i][phase][dealer])? {
                        return Ok(None);
                    }
                    let file =
                        match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(dir.join(name)) {
                            Ok(file) => file,
                            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                            Err(e) => return Err(e),
                        };
                    if !file.metadata()?.is_file() {
                        return Err(invalid("invalid common VSS packet file"));
                    }
                    let mut raw = Vec::new();
                    file.take(funding::MAX_PACKET_BYTES as u64 + 1).read_to_end(&mut raw)?;
                    let cut = raw
                        .get(72..136)
                        .and_then(|v| v.try_into().ok())
                        .map(Hash64::from_bytes)
                        .ok_or_else(|| invalid("missing signed VSS phase cut"))?;
                    if funding::check_packet(&raw, epoch, purpose, blue, tip, cut) != Some((dealer, seat, phase as u8))
                        || !on_branch(Some(cut))?
                        || native.get_header(cut).map_err(io::Error::other)?.blue_score != times[phase]
                    {
                        return Err(invalid("selected common VSS packet differs"));
                    }
                    return Ok(Some(raw));
                }
            }
        }
        if let Some(ballot) = &self.ballot
            && self.ballot_visible(native, tip, import)
            && name == format!("{}.packet", ballot.statement.parent_authority)
        {
            let Some(raw) = handover_votes::read_packet(&ballot.directory.join(name))? else { return Ok(None) };
            ballot.statement.verify_packet(&ballot.opening, &epoch.keys, &raw)?;
            if native.palw_tb1_handover_preview(tip, &raw)?.is_none() {
                return Ok(None);
            }
            return Ok(Some(raw));
        }
        Ok(None)
    }

    pub(in crate::palw_tb1_holder) fn funded(
        &mut self,
        native: &dyn ConsensusApi,
        config: &Config,
        pool_conflict: impl Fn(TransactionOutpoint, Option<&Transaction>) -> bool,
    ) -> io::Result<Option<(Hash64, u64, Transaction)>> {
        let spent = |point| pool_conflict(point, None);
        if !self.has_funding() {
            return Ok(None);
        }
        let tip = native.get_sink();
        let (status, _) = native.pruning_import_status().map_err(io::Error::other)?;
        handover_votes::current(native, tip, status.epoch)?;
        // Only the primary ordinary grant is shared by the lanes below.
        // Each separate authority reloads on entry to its own turn.
        if let Some(fees) = &mut self.fees {
            fees.reload_ordinary_if_pending()?;
        }
        handover_votes::current(native, tip, status.epoch)?;
        let owner_root = self.root.join("resident-duty-owner");
        let owner = match std::fs::symlink_metadata(&owner_root) {
            Ok(meta) if meta.is_dir() => super::duty_keys::serve_owner(
                &owner_root, native, &config.params, tip, status.epoch, self.new_payload_admission),
            Ok(_) => Err(invalid("resident duty owner requires a private directory")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        };
        if let Err(error) = owner {
            if error.kind() != io::ErrorKind::WouldBlock &&
                self.last_warning.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(30)) {
                kaspa_core::warn!("[palw-tb1-holder] separate duty owner: {error}");
                self.last_warning = Some(std::time::Instant::now());
            }
        }
        handover_votes::current(native, tip, status.epoch)?;
        if self.duty_keys.is_none() && self.new_payload_admission {
            if let Some(pending) = &mut self.deferred_duty {
                let activated = match pending.activate(native, config, tip, status.epoch, &spent) {
                    Ok(result) => result,
                    Err(error) => {
                        if self.last_warning.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(30)) {
                            kaspa_core::warn!("[palw-tb1-holder] pending selected successor: {error}");
                            self.last_warning = Some(std::time::Instant::now());
                        }
                        false
                    }
                };
                if activated {
                    let worker = super::duty_keys::Worker::open(&self.root, &config.params)?
                        .ok_or_else(|| invalid("activated holder authority is missing"))?;
                    let fees = Fees::open(&self.root, config.params.genesis.hash, false, Some(worker.initial_fee_scope()))?
                        .ok_or_else(|| invalid("activated holder fee authority is missing"))?;
                    self.fees = Some(fees);
                    self.duty_keys = Some(worker);
                    self.deferred_duty = None;
                }
            }
        }
        // Observe the last accepted spend even when no new Job arrives.
        // A stale snapshot may be retried. Journal errors stay fail-closed.
        if let Some(fees) = &mut self.fees {
            fees.observe_income(native, config, tip)?;
        }
        // This is a separate heartbeat mailbox. Never defer its immediate
        // child behind an ordinary fee transaction, or overwrite it twice
        // during one pass. The role close still owns the first fee slot.
        let immediate = self.resident_mining.as_mut().is_some_and(|worker|
            worker.immediate_source(native, &config.params, tip));
        if immediate {
            self.funded_resident_group(native, config, tip, status.epoch, &pool_conflict)?;
        }
        // A signed close has only one eligible parent. Give its payer a
        // single attempt before the other lanes can return a transaction.
        // A missing or throttled publication must not starve accepted work.
        if self.selected_seat.is_some()
            && let Some(current) = self.current_assignment
            && current.import_epoch == status.epoch
            && let Some(fees) = &self.fees
            && let Some(index) = fees.rows.iter().position(|(id, name, _)| *id == current.assignment && name == "role-freeze.packet")
            && let Some(tx) = self.funded_fee_rows(native, config, tip, status.epoch, &spent, Some(index))?
        {
            return Ok(Some(tx));
        }
        // The parent-specific close above keeps priority. When both
        // authorizations are live, alternate first service even if one
        // journal has a steady backlog. A slot can emit only one carrier.
        let first = self.incumbent_first;
        if self.additional_successor.is_some() && self.duty_keys.is_some() {
            self.incumbent_first = !first;
        }
        for incumbent in [first, !first] {
            handover_votes::current(native, tip, status.epoch)?;
            let result = if incumbent {
                if self.fees.is_none() || self.duty_keys.is_none() { continue; }
                self.funded_role(native, config, tip, status.epoch, &spent)
            } else {
                if self.additional_successor.is_none() { continue; }
                self.funded_successor(native, config, tip, status.epoch, &spent)
            };
            match result {
                Ok(Some(tx)) => return Ok(Some((tip, status.epoch, tx))),
                Ok(None) => (),
                Err(error) => {
                    // The separate journal remains closed to this action.
                    // Existing obligations still use their original guards.
                    if self.last_warning.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(30)) {
                        let duty = if incumbent { "incumbent" } else { "successor" };
                        kaspa_core::warn!("[palw-tb1-holder] {duty} ROLE publication: {error}");
                        self.last_warning = Some(std::time::Instant::now());
                    }
                }
            }
        }
        let Some(fees) = self.fees.as_ref() else { return Ok(None) };
        let mut first = fees.progress.as_ref().map_or(turns::Lane::default(), |p| p.position.lane);
        let mut job_turn = turns::JobTurn::default();
        let result = first.run(|lane| {
            use turns::Lane;
            handover_votes::current(native, tip, status.epoch)?;
            let tx = match lane {
                Lane::Lease => self.funded_fast_lease(native, config, tip, status.epoch, &spent)?,
                Lane::Group if immediate => return Ok(None),
                Lane::Group => {
                    // This worker stages a separate authenticated group. Its
                    // publication path still owns exact ordering and retries.
                    if let Some(worker) = self.resident_mining.as_mut() {
                        worker.discard_follow_on_turn();
                    }
                    let published = self.funded_resident_group(native, config, tip, status.epoch, &pool_conflict)?;
                    // Only change the order of one already authorized Job
                    // probe. Never synthesize a request per locked reward.
                    let requested = self.resident_mining.as_mut()
                        .and_then(|w| w.take_follow_on_turn(native, tip, status.epoch));
                    let eligible = !published && self.new_payload_admission
                        && requested.and_then(|d| self.fast_cycle.as_ref()?.follow_on_policy(native, tip, status.epoch, d))
                            .is_some_and(|id| self.fees.as_ref().is_some_and(|f| f.resident_job_policies.contains(&id)));
                    if !job_turn.take(eligible) { return Ok(None); }
                    self.funded_fast_job(native, config, tip, status.epoch, &spent, requested)?
                }
                Lane::Payment => self.funded_minimal_payment(native, config, tip, status.epoch, &spent)?,
                Lane::Review => self.funded_minimal_review(native, config, tip, status.epoch, &spent)?,
                Lane::Cycle => self.funded_fast_cycle(native, config, tip, status.epoch, &spent)?,
                Lane::Job if !job_turn.take(true) => return Ok(None),
                Lane::Job => self.funded_fast_job(native, config, tip, status.epoch, &spent, None)?,
                Lane::Named => return self.funded_fee_rows(native, config, tip, status.epoch, &spent, None),
            };
            let Some(tx) = tx else { return Ok(None) };
            Ok(self.dispatchable_publication(tx)?.map(|tx| (tip, status.epoch, tx)))
        });
        // No new spending after an error in this poll. On the next one even
        // a permanently blocked duty cannot monopolize the ordinary worker.
        let fees = self.fees.as_mut().ok_or_else(|| invalid("funding scope changed during publication"))?;
        if let Some(progress) = &mut fees.progress {
            progress.position.lane = first;
            let saved = progress.save(&fees.journal, fees.next);
            if let Err(error) = saved {
                // The scheduler is a hint. Preserve the original failure if a
                // signing or journal operation failed in the same pass.
                if result.is_ok() { return Err(error); }
                kaspa_core::warn!("[palw-tb1-holder] funding cursor: {error}");
            }
        }
        let selected = result?;
        if selected.is_some() {
            handover_votes::current(native, tip, status.epoch)?;
        } else if self.new_payload_admission && !fees.resident_job_policies.is_empty()
            && let Some(policy) = &mut fees.policy
            && let Err(error) = policy.prime_idle_income(&fees.journal, native, tip, status.epoch)
            && error.kind() != io::ErrorKind::WouldBlock
        {
            return Err(error);
        }
        Ok(selected)
    }

    fn funded_successor(
        &mut self, native: &dyn ConsensusApi, config: &Config, tip: Hash64, import: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<Option<Transaction>> {
        let Some(mut additional) = self.additional_successor.take() else { return Ok(None) };
        let result = (|| -> io::Result<Option<Transaction>> {
            if self.new_payload_admission
                && let Some(pending) = &mut additional.pending
                && pending.activate(native, config, tip, import, spent)?
            {
                additional.restore(&self.root, &config.params)?;
            }
            let Some((worker, fees)) = &mut additional.active else { return Ok(None); };
            // Keep a damaged successor journal inside the ROLE failure
            // boundary. The main payer's distinct inputs remain eligible.
            fees.reload_ordinary_if_pending()?;
            handover_votes::current(native, tip, import)?;
            fees.observe_income(native, config, tip)?;
            self.funded_role_with(worker, fees, native, config, tip, import, spent)
        })();
        self.additional_successor = Some(additional);
        result
    }

    fn funded_fee_rows(
        &mut self,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        import: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool,
        close_row: Option<usize>,
    ) -> io::Result<Option<(Hash64, u64, Transaction)>> {
        let fees = self.fees.as_ref().ok_or_else(|| invalid("fee authority disappeared"))?;
        let head = native.get_header(tip).map_err(io::Error::other)?;
        let common_active = config.params.palw_tb1_common_roles_active_at(head.daa_score);
        let gc2_active = config.params.isolated_gc2_profile_at(head.daa_score).is_some();
        if !common_active && !gc2_active {
            return Ok(None);
        }
        let epoch = if common_active { native.palw_tb1_role_source(tip)? } else { None };
        // Funding runs independently of tick. A missing read cannot enable
        // this assignment, but unrelated retained fees keep their turn.
        let mut edge = None;
        let mut blocked = None;
        let mut read_error = None;
        if let Some(RoleSource::Common(current)) = &epoch {
            match super::edge_review::selected(native, tip, import, current) {
                Ok(None) => (),
                Ok(Some(projection)) => {
                    blocked = Some(current.assignment);
                    edge = Some(projection);
                }
                Err(error) => {
                    blocked = Some(current.assignment);
                    read_error = Some(error);
                }
            }
        }
        let count = fees.rows.len();
        let (start, attempts) = close_row.map_or((fees.next, count), |index| (index, 1));
        let mut scan = schedule_fee::Scan::default();
        for offset in 0..attempts {
            let index = (start + offset) % count;
            let generation = native.palw_producer_read_generation_v1();
            let fees = self.fees.as_mut().unwrap();
            let schedule_row = schedule_fee::Row::lookup(&fees.rows[index].1);
            if close_row.is_none() {
                if !scan.visit(&mut fees.next, (index + 1) % count, fees.rows[index].2.is_some(), schedule_row)
                    || fees.rows[index].1 == "role-freeze.packet" {
                    continue;
                }
            } else {
                let Some(source @ RoleSource::Common(_)) = &epoch else { return Ok(None) };
                if !role_freeze_due(source.schedule(), head.blue_score, native.palw_tb1_candidate_clock(tip)?) {
                    return Ok(None);
                }
            }
            let (assignment, name, point) = &fees.rows[index];
            // Never fall back to the old round clock for a selected booking.
            // Only an explicit named input with a live policy can enter here.
            if name.starts_with(edge_booking::PREFIX) {
                let (Some(projection), Some(RoleSource::Common(current)), Some(point)) = (edge.as_ref(), &epoch, *point)
                    else { continue };
                if fees.income_rows.contains(&index) || close_row.is_some() { continue; }
                let (owner, token) = (*assignment, name.clone());
                let protected = |p| spent(p) || self.fast_cycle.as_ref().is_some_and(|worker| worker.protects_job_source(p));
                let (purpose, dealer, sender) = edge_booking::role_spec(&token)?;
                if edge_booking::reserved_frame(fees,config.params.genesis.hash,current.assignment,&token)? != Some(owner) {
                    continue;
                }
                let local = if self.selected_seat == Some(sender.into()) {
                    if !self.current_assignment.is_some_and(|s| s.matches(current.assignment,current.activated_at,import)) {
                        continue;
                    }
                    let name = format!("vss-{}-{dealer}-{sender}-2-0.packet", projection.round(purpose)?);
                    if let Some(policy) = fees.policy.as_ref() {
                        for worker in &fees.role_publication_policies {
                            if policy.has_reservation(role::resident_action(config.params.genesis.hash,*worker,current.assignment,&name)?) {
                                return Err(invalid("resident already reserved selected consistency publication"));
                            }
                        }
                    }
                    Some((self.root.as_path(),self.edge_outbox.as_slice()))
                } else { None };
                if let Some(tx) = edge_booking::pay_consistency(fees, &self.root, config, native, tip, import,
                    owner, &token, point, projection, current, local, &protected)? {
                    return Ok(Some((tip, import, tx)));
                }
                continue;
            }
            let booking = edge_booking::descriptor_id(name);
            if booking.is_some() && (blocked != Some(*assignment) || edge.is_some()
                || !read_error.as_ref().is_some_and(|e| e.kind() == io::ErrorKind::WouldBlock)
                || point.is_none() || fees.income_rows.contains(&index) || fees.policy.is_none()) {
                continue;
            }
            // A successful booking selects the ROLE contract. The separate
            // SCHEDULE plan still owns its own reservations and publications.
            // No packet can use the edge's protected payment grant here.
            let selected_schedule = blocked == Some(*assignment) && schedule_row.is_some();
            if selected_schedule {
                let Some(projection) = edge.as_ref() else { continue };
                projection.check_view(native)?;
                if !common_active || config.params.palw_tx_profile_at(head.daa_score).is_none() {
                    continue;
                }
            }
            let edge_key = if blocked == Some(*assignment) && booking.is_none() && !selected_schedule {
                let Some(projection) = edge.as_ref() else { continue };
                let Some(seat) = (0..4u8).find(|s| *name == format!("duty-key-{s}.packet")) else { continue };
                if point.is_none() || fees.income_rows.contains(&index) || fees.policy.is_none() { continue; }
                Some((projection, seat))
            } else {
                None
            };
            let assignment = *assignment;
            let point = *point;
            let name = name.clone();
            // An earlier resident action may already own this exact packet,
            // even if its input is absent from the pool or the tip moved.
            let worker = match self.duty_keys.as_ref() {
                Some(worker) if role::ordinary_v3(worker) => Some(worker.id()),
                None => fees.retained_role_worker,
                _ => None,
            };
            if let Some(id) = worker.filter(|id| fees.role_publication_policies.contains(id)) {
                let lane = fees.ordinary_role_lane(config.params.genesis.hash, id, assignment, &name)?;
                if lane == role::Lane::Conflict
                    && self.last_warning.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(30))
                {
                    kaspa_core::warn!("[palw-tb1-holder] conflicting fee reservations retained for {assignment} {name}");
                    self.last_warning = Some(std::time::Instant::now());
                }
                if lane != role::Lane::Named { continue; }
            }
            let earned_income = fees.income_rows.contains(&index);
            // Defer named service-income discovery until the exact packet
            // exists. Native GC2 reservations and fixed inputs stay separate.
            if point.is_none() && !earned_income {
                if !gc2_active {
                    continue;
                }
                let Some(packet) = gc2_packet(&self.root, native, tip, assignment, &name)? else {
                    continue;
                };
                let signer = self.fees.as_mut().unwrap();
                if let Some(tx) = gc2_budget_transaction(
                    &self.root,
                    native,
                    config,
                    tip,
                    import,
                    assignment,
                    &name,
                    &packet,
                    signer.cap,
                    &signer.payer,
                    signer.policy.as_mut(),
                    spent,
                )? {
                    return Ok(Some((tip, import, tx)));
                }
                continue;
            };
            let fixed = if let Some(point) = point {
                if spent(point) || self.fast_cycle.as_ref().is_some_and(|worker| worker.protects_job_source(point)) {
                    continue;
                }
                let Some(entry) = job_preflight::selected_coin(native,point)? else { continue };
                Some((point, entry))
            } else {
                None
            };
            let mut gc2_funding = None;
            let mut schedule_conflict_seat = None;
            let packet = if let Some(id) = booking {
                let Some((point, ref entry)) = fixed else { continue };
                let protected = |p| spent(p) || self.fast_cycle.as_ref().is_some_and(|worker| worker.protects_job_source(p));
                let Some(wire) = edge_booking::prepare(fees, &self.root, config, native, tip, import,
                    assignment, &name, id, point, entry, self.new_payload_admission, &protected)? else { continue };
                wire
            } else if name == super::gc2::c1::FEE_NAME {
                let Some(profile) = config.params.isolated_gc2_profile_at(head.daa_score).filter(|p| p.manifest().version == 2) else {
                    continue;
                };
                // The authoritative ordinary wallet set includes protected PALW principal,
                // service escrow, and every outstanding original PLAN3 sponsor coin.
                if let Some((point, _)) = fixed
                    && native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&point)
                {
                    continue;
                }
                let Some((_, raw)) = super::gc2::c1::checked_frame(&self.root, native, (tip, import), assignment, profile)?
                else {
                    continue;
                };
                if !super::c1_payment_needed(native, &config.params, tip, import, &raw)? {
                    continue;
                }
                raw
            } else if is_gc2_packet(&name) {
                let Some((point, ref entry)) = fixed else { continue };
                if !gc2_active {
                    continue;
                }
                let packet = gc2_packet(&self.root, native, tip, assignment, &name)?;
                let Some(packet) = packet else { continue };
                let Some(quote) = native.palw_gc2_stage_funding_v1(tip, assignment, &packet, point)? else { continue };
                if kaspa_hashes::blake2b_512_address_payload(fees.payer.verification_key.as_ref()) != quote.sponsor()
                    || kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key)
                        != Some(quote.sponsor())
                {
                    return Err(invalid("GC2 configured payer differs from the original PLAN2 sponsor"));
                }
                gc2_funding = Some(quote);
                packet
            } else if !common_active {
                continue;
            } else if let Some(seat) = (0..4u8).find(|s| name == format!("conflict-{s}.packet")) {
                use kaspa_consensus_core::palw_tb1::release_batch_carrier::common_conflict::MAX_PAYLOAD;
                let mut selected = None;
                for path in [
                    self.root.join(format!("common-tb1-{assignment}")).join(&name),
                    self.root.join(format!("schedule-conflict-{assignment}-{seat}.packet")),
                    self.root.join(format!("approved-{assignment}")).join(&name),
                ] {
                    if let Some(packet) = bounded_packet(&path, MAX_PAYLOAD)?
                        && native.palw_tb1_conflict_funding_preview(tip, &packet)? == Some((assignment, seat))
                    {
                        if kaspa_consensus_core::palw_tb1::release_batch_carrier::common_conflict::is_schedule_evidence(&packet) {
                            schedule_conflict_seat = Some(seat);
                        }
                        selected = Some(packet);
                        break;
                    }
                }
                let Some(packet) = selected else { continue };
                packet
            } else if let Some(schedule_fee::Row::Opening(intent)) = schedule_row {
                let Some(policy) = config.params.palw_winner_schedule_policy() else { continue };
                let limit = usize::try_from(policy.flow_cap.wire_bytes).unwrap_or(usize::MAX);
                let Some(packet) = submitted_packet(&self.root, assignment, &name, limit.min(config.params.max_block_mass as usize))?
                else {
                    continue;
                };
                if native.palw_schedule_reservation_preview(tip, &packet)? != Some((assignment, intent)) {
                    continue;
                }
                packet
            } else if let Some(schedule_fee::Row::Publication(_)) = schedule_row {
                let (blue, daa) = native.palw_tb1_candidate_clock(tip)?;
                if blue <= head.blue_score || daa < head.daa_score { continue; }
                let Some(packet) = self.schedule.payable_packet(tip, import, assignment, &name, blue, daa) else { continue };
                packet
            } else if name.starts_with("schedule-") {
                continue;
            } else if let Some(seat) = (0..4u8).find(|s| name == format!("duty-key-{s}.packet")) {
                use kaspa_consensus_core::palw_tb1::common_keys::SCHEDULE_PAYLOAD_LEN;
                let Some(packet) = submitted_packet(&self.root, assignment, &name, SCHEDULE_PAYLOAD_LEN)? else { continue };
                if !native.palw_tb1_check_duty_key_packet(tip, assignment, seat, &packet)? {
                    continue;
                }
                packet
            } else if let Some(approval) = name
                .strip_prefix("recovery-")
                .and_then(|s| s.strip_suffix(".packet"))
                .and_then(|s| s.parse::<Hash64>().ok())
                .filter(|id| name == format!("recovery-{id}.packet"))
            {
                use kaspa_consensus_core::palw_tb1::common_rebootstrap::{
                    BODY_LEN, CommonRecovery, MAX_FUNDING_CARRIER_BYTES, key_bound_signed_preview,
                };
                if native.palw_tb1_common_initial_recovery(tip)?.is_some() || native.palw_tb1_initial_recovery(tip)?.is_some() {
                    continue;
                }
                let Some(packet) = submitted_packet(&self.root, assignment, &name, MAX_FUNDING_CARRIER_BYTES)? else { continue };
                let (blue, daa) = native.palw_tb1_candidate_clock(tip)?;
                let (approved, preview) = key_bound_signed_preview(&packet, &config.params, daa, blue).map_err(io::Error::other)?;
                let scheduled = borsh::from_slice::<CommonRecovery>(&preview[..BODY_LEN])?.assignment();
                if !recovery_fee_ready(
                    (approved, scheduled),
                    (approval, assignment),
                    kaspa_consensus_core::palw_tb1::common_rebootstrap::calendar::check_signed_parent(
                        &config.params, preview, head.daa_score,
                    ),
                    || Ok(native.palw_tb1_common_recovery_preview(tip, preview, Some((daa, blue)), None)?.1),
                )? {
                    continue;
                }
                packet
            } else if let Some((stage, round)) = Publication::from_name(&name) {
                // ROLE publication belongs to the current handover. For EXEC and PANEL
                // a previous cohort may still owe publication under its own PREPARED.
                let historical;
                let (source, current_assignment) = match &epoch {
                    Some(RoleSource::Common(current)) if current.assignment == assignment => (current, true),
                    _ => {
                        let Some(original) = native.palw_tb1_prepared_mining_epoch(tip, assignment)? else { continue };
                        if !original.has_selected_joint() && !super::edge_review::legacy(native, tip, assignment)? { continue; }
                        historical = original;
                        (&historical, false)
                    }
                };
                let Some(purpose) = RecoveryPurpose::ORDERED.into_iter().find(|p| source.round_ref(*p) == round) else { continue };
                if source.assignment != assignment {
                    continue;
                }
                if !stage.permitted(native, tip, source, purpose, (head.blue_score, head.daa_score))? {
                    continue;
                }
                if current_assignment {
                    if self.current_assignment.is_none_or(|s| s.assignment != assignment) || self.selected_seat.is_none() {
                        continue;
                    }
                } else {
                    if matches!(purpose, RecoveryPurpose::Role) {
                        continue;
                    }
                    let Some(seat) = self.common_journals.mining_seat(source) else { continue };
                    let close = match stage {
                        Publication::Freeze => self.scheduled_mining_close(native, tip, assignment, purpose)?,
                        _ => self.publication_close(native, tip, source, purpose)?.map(|gate| gate.block),
                    };
                    let Some(close) = close else { continue };
                    if native.palw_tb1_funded_mining_duty(tip, assignment, seat, close, purpose)?.is_none() {
                        continue;
                    }
                }
                let publication = match stage {
                    Publication::Freeze => {
                        if native.palw_tb1_short_freeze(tip, round)?.is_some() {
                            continue;
                        }
                        self.freeze_exchange.funded_packet(
                            (tip, import),
                            source,
                            purpose,
                            &self.root.join(format!("common-tb1-{assignment}")),
                        )?
                    }
                    Publication::Batch | Publication::Reference => {
                        let Some(gate) = self.publication_close(native, tip, source, purpose)? else { continue };
                        if matches!(stage, Publication::Batch) {
                            super::release_packets::batch(&self.root, native, (tip, import), source, purpose, gate)?
                        } else {
                            super::release_packets::reference(
                                native,
                                tip,
                                source,
                                purpose,
                                gate,
                                &mut self.fees.as_mut().unwrap().batch_cursors[index],
                            )?
                        }
                    }
                };
                let Some(packet) = publication else { continue };
                packet
            } else {
                let Some(RoleSource::Common(epoch)) = &epoch else { continue };
                if epoch.assignment != assignment || self.current_assignment.is_none_or(|s| s.assignment != assignment) {
                    continue;
                }
                let Some(seat) = self.selected_seat else { continue };
                let Some(packet) = self.authorized_packet(config, native, tip, import, head.blue_score, epoch, &name, seat)? else {
                    continue;
                };
                packet
            };
            if let Some(row) = schedule_row {
                row.check(&packet, selected_schedule)?;
                CandidateGuard(Some(generation.ok_or(io::ErrorKind::WouldBlock)?)).check(native)?;
                handover_votes::current(native, tip, import)?;
            }
            let (point, entry) = if earned_income {
                if fixed.is_some() || gc2_funding.is_some() || edge_key.is_some() {
                    return Err(invalid("service income cannot substitute a fixed or reserved fee source"));
                }
                let action = action_id(config.params.genesis.hash, assignment, &name)?;
                let signer = self.fees.as_mut().unwrap();
                let policy = signer.policy.as_mut().ok_or_else(|| invalid("service income authority disappeared"))?;
                let unavailable = |p| spent(p) || self.fast_cycle.as_ref().is_some_and(|worker| worker.protects_job_source(p));
                let cost = PacketCost::single(&packet, signer.cap);
                let selected = policy.select_named_income(&signer.journal, native, config, tip, import, action, cost, &unavailable)?;
                scan.probed_income(generation, native)?;
                handover_votes::current(native, tip, import)?;
                let Some(source) = selected else { continue };
                source
            } else {
                fixed.ok_or_else(|| invalid("missing named fee input"))?
            };
            if native.palw_bond_payout_payload_v2(PalwBondKeyV2(point)).is_some()
                || (entry.is_coinbase
                    && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                        entry.block_daa_score,
                        native.get_virtual_daa_score(),
                        config.params.coinbase_spend_maturity(),
                        None,
                    ))
            {
                return Err(invalid("bonded or immature common TB1 fee input"));
            }
            // Ordinary fee authority cannot spend protected principal or an immature
            // award. A GC2-specific quote alone may authorize its own reserved source.
            if gc2_funding.is_none()
                && native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&point) != edge_key.is_some()
            {
                continue;
            }
            handover_votes::current(native, tip, import)?;
            let lock = format!("common-fee-{}-{}", point.transaction_id, point.index);
            let clock = if schedule_row.is_some()
                || self.fees.as_ref().and_then(|fees| fees.policy.as_ref()).is_some_and(|p| p.reuses_source(point)) {
                CandidateGuard(Some(generation.ok_or(io::ErrorKind::WouldBlock)?))
            } else {
                CandidateGuard::for_packet(&packet, generation)?
            };
            clock.check(native)?;
            let packet_digest = blake2b_simd::blake2b(&packet);
            let reserved = bounded_packet(&self.root.join(&lock), 64)?.is_some();
            let fees = self.fees.as_mut().unwrap();
            let cap = gc2_funding.as_ref().map_or(fees.cap, |funding| fees.cap.min(funding.maximum_fee()));
            // All fee pricing and owner checks happen without a signing key.
            let (prepared, quote) = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier_with_quote(
                config,
                &fees.payer.verification_key,
                point,
                &entry,
                packet,
                cap,
            )
            .map_err(io::Error::other)?;
            let action = action_id(config.params.genesis.hash, assignment, &name)?;
            let ordinary = gc2_funding.is_none();
            if ordinary {
                use kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::fees::HolderQuote;
                let unsigned = prepared.unsigned_transaction();
                // packet was moved into pricing. Compare its independently
                // captured digest before borrowing the prepared payload.
                if blake2b_simd::blake2b(&unsigned.payload) != packet_digest {
                    return Err(invalid("TB1 fee preparation changed the requested packet"));
                }
                HolderQuote {
                    reservation: action,
                    payer_address: kaspa_hashes::blake2b_512_address_payload(fees.payer.verification_key.as_slice()),
                    packet: &unsigned.payload,
                    unsigned,
                    fee: quote.fee_sompi,
                    change: quote.change_sompi,
                    cap,
                }.check_action(action, point, &entry, native.get_virtual_daa_score(), config.params.coinbase_spend_maturity())?;
            }
            let binding = named_binding(config, assignment, &name, cap, point, &entry, prepared.unsigned_transaction())?;
            let legacy = format!("common-fee-{}-{}.borsh", point.transaction_id, point.index);
            let is_original_named_fee = uses_original_source(&fees.original_v7_inputs, point, assignment, &name)?;
            if edge_key.is_some() && (is_original_named_fee || !ordinary) { continue; }
            let check_edge = |tx: &kaspa_consensus_core::tx::Transaction, signed: bool| -> io::Result<()> {
                let Some((projection, seat)) = edge_key else { return Ok(()) };
                clock.check(native)?;
                handover_votes::current(native, tip, import)?;
                if native.is_consensus_in_transitional_ibd_state() || spent(point)
                    || job_preflight::selected_coin(native,point)?.as_ref() != Some(&entry)
                    || native.palw_bond_payout_payload_v2(PalwBondKeyV2(point)).is_some()
                    || !native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&point)
                    || !native.palw_tb1_check_duty_key_packet(tip, assignment, seat, &tx.payload)?
                    || tx.mass() != quote.storage_mass
                {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                projection.check_role_fee_grant(native, tx, signed)?;
                clock.check(native)?;
                handover_votes::current(native, tip, import)
            };
            check_edge(prepared.unsigned_transaction(), false)?;
            if is_original_named_fee || schedule_row.is_some() { check_role_source(native, point, &entry, spent)?; }
            // The merge set can change without advancing the selected tip.
            // Reprice no expired opening: repeat native TX eligibility (including
            // the protected calendar) after fee selection and before any debit.
            let opening = &prepared.unsigned_transaction().payload;
            use kaspa_consensus_core::palw_state_v2::exec_carrier::control::{RESERVE, RESERVE_V2};
            if let Some(seat) = schedule_conflict_seat {
                clock.check(native)?;
                if native.palw_tb1_conflict_funding_preview(tip, opening)? != Some((assignment, seat)) {
                    continue;
                }
                handover_votes::current(native, tip, import)?;
                clock.check(native)?;
            }
            if opening.starts_with(RESERVE) || opening.starts_with(RESERVE_V2) {
                let intent = schedule_reservation_intent(&name).ok_or_else(|| invalid("unnamed SCHEDULE reservation"))?;
                clock.check(native)?;
                if native.palw_schedule_reservation_preview(tip, opening)? != Some((assignment, intent)) {
                    continue;
                }
                handover_votes::current(native, tip, import)?;
                clock.check(native)?;
            }
            let mut fee_policy = fees.policy.as_mut().filter(|_| !is_original_named_fee);
            if let Some(policy) = fee_policy.as_deref_mut() {
                policy.authorize_change_sources(&self.root, native, config, tip, import, &[(point, entry.clone())])?;
                let class = if edge_key.is_some() {
                    autonomy_policy::SourceClass::NativeTb1Reservation
                } else if earned_income {
                    autonomy_policy::SourceClass::EarnedServiceIncome
                } else if gc2_funding.is_some() {
                    autonomy_policy::SourceClass::NativeGc2Reservation
                } else {
                    autonomy_policy::SourceClass::SpendableNative
                };
                let record = autonomy_policy::reservation(
                    action,
                    &binding,
                    &[(point, entry.clone())],
                    class,
                    &prepared,
                    tip,
                    import,
                    native.get_virtual_daa_score(),
                )?;
                clock.check(native)?;
                policy.reserve(&self.root, config, record)?;
            }
            clock.check(native)?;
            // A stale observation before Intent must not create an
            // uncertain signing record. Never apply ordinary spend rules
            // to GC2's explicitly reserved sponsor input.
            let current = || -> io::Result<()> {
                handover_votes::current(native, tip, import)?;
                if let Some(policy) = fee_policy.as_deref() {
                    policy.verify_held(action)?;
                }
                if edge_key.is_some() {
                    check_edge(prepared.unsigned_transaction(), false)?;
                } else if ordinary || is_original_named_fee {
                    check_role_source(native, point, &entry, spent)?;
                    if native.palw_bond_payout_payload_v2(PalwBondKeyV2(point)).is_some() {
                        return Err(io::ErrorKind::WouldBlock.into());
                    }
                }
                clock.check(native)?;
                handover_votes::current(native, tip, import)
            };
            let tx = action_journal::sign_checked(
                &self.root, action, &binding, &legacy, reserved, &prepared, &fees.payer, current, || {
                    current()?;
                    super::retain_once(&self.root, &lock, packet_digest.as_bytes())?;
                    clock.check(native)?;
                    handover_votes::current(native, tip, import)
                },
            )?;
            check_edge(&tx, true)?;
            if let Some(quote) = gc2_funding {
                let carrier = kaspa_consensus_core::tx::PopulatedTransaction::new(&tx, vec![entry]);
                quote.verify_transaction(&config.params, &carrier)?;
            }
            handover_votes::current(native, tip, import)?;
            if let Some(policy) = fee_policy {
                policy.note_signed_change(&self.root, action, &tx)?;
            }
            if name == "epoch-start.packet" {
                clock.recheck_start(native, &prepared.unsigned_transaction().payload, &tx.payload)?;
            }
            if !common_publication_ready(config, native, tip, &name, &tx)? {
                continue;
            }
            if schedule_row.is_some() {
                // An exhausted send remains immutable. Let a subsequent
                // authorized round use this turn without spending a retry.
                clock.check(native)?;
                let Some(tx) = self.dispatchable_publication(tx)? else { continue };
                handover_votes::current(native, tip, import)?;
                clock.check(native)?;
                return Ok(Some((tip, import, tx)));
            }
            handover_votes::current(native, tip, import)?;
            if close_row.is_some()
                && !action_journal::group_ready(&self.root, std::slice::from_ref(&tx), kaspa_core::time::unix_now())?
            {
                return Ok(None);
            }
            return Ok(Some((tip, import, tx)));
        }
        if let Some(error) = read_error { return Err(error); }
        Ok(None)
    }
}

// The selected parent can stay fixed while a merge changes the candidate.
// Pin the publication generation across fee preparation, signing and dispatch.
#[derive(Clone, Copy)]
pub(in crate::palw_tb1_holder) struct CandidateGuard(Option<u64>);

impl CandidateGuard {
    /// Bind independent intake to the prepared candidate through signing and submission.
    /// The lease tag is shared with v1. Its Borsh body starts with version.
    fn for_resident(packet: &[u8], generation: Option<u64>, config: &Config) -> io::Result<Self> {
        use kaspa_consensus_core::palw_fast_final600::{cycle, offer};
        let candidate_clock = super::fast_cycle::uses_intake_clock(&config.params);
        let clock_bound_lease = packet.strip_prefix(cycle::LEASE_TAG).is_some_and(|body| {
            if body.starts_with(&1u16.to_le_bytes()) {
                return super::fast_cycle::has_resident_cut(&config.params);
            }
            candidate_clock && (body.starts_with(&cycle::CycleLeaseV1::INDEPENDENT.to_le_bytes())
                || body.starts_with(&cycle::CycleLeaseV1::RESIDENT.to_le_bytes())
                || body.starts_with(&cycle::CycleLeaseV1::CERTIFIED_SUCCESSOR.to_le_bytes()))
        });
        // A shared capacity or KEY reservation forces offer_scores to
        // read the child even for a legacy offer. Keep that generation
        // until submission so a reorg cannot release an obsolete hold.
        let protected_offer = config.params.palw_tb1_generation.is_some_and(|r| r.protected_key_intake || r.shared_job_capacity)
            && (packet.starts_with(offer::TAG) || packet.starts_with(offer::REVIEW_TAG));
        if protected_offer || clock_bound_lease || (candidate_clock && packet.starts_with(offer::REVIEW_TAG)) {
            return generation.map(|n| Self(Some(n))).ok_or_else(|| io::ErrorKind::WouldBlock.into());
        }
        Self::for_packet(packet, generation)
    }

    pub(in crate::palw_tb1_holder) fn for_packet(packet: &[u8], generation: Option<u64>) -> io::Result<Self> {
        use kaspa_consensus_core::palw_tb1::{common_keys, common_rebootstrap, common_role::handover, vss_public};
        use kaspa_consensus_core::palw_state_v2::exec_carrier::control::{RESERVE, RESERVE_V2};
        let clock_bound = kaspa_consensus_core::palw_tb1::release_batch_carrier::common_conflict::is_schedule_evidence(packet)
            || [RESERVE, RESERVE_V2,
            kaspa_consensus_core::palw_state_v2::tb1_booking_carrier::TAG, b"TB1SFR01", b"TB1REL03", b"TB1CRT01", b"TB1PCF01", b"TB1CRA01",
            b"TB1CRF01", handover::TAG, handover::authorization::TAG, common_rebootstrap::KEY_BOUND_TAG,
            kaspa_consensus_core::palw_tb1::common_role::intent::JOIN, kaspa_consensus_core::palw_tb1::common_role::intent::WITHDRAW,
            common_keys::TAG, common_keys::SPLIT_TAG, common_keys::EVENT_TAG, common_keys::SCHEDULE_TAG,
            ready_carrier::COMMON_READY_TAG, vss_public::COMMON_TAG, vss_public::successor_ready::COMMON_JOINT_TAG,
            handover::generation::edge_contract::anchor::observed_joint::TAG,
            kaspa_consensus_core::palw_minimal_review_v1::APPROVAL_TAG]
            .iter().any(|tag| packet.starts_with(*tag));
        if !clock_bound { return Ok(Self(None)); }
        generation.map(|n| Self(Some(n))).ok_or_else(|| io::ErrorKind::Unsupported.into())
    }

    // A durable signed start can only be restored for the very same opening
    // rebuilt from the selected parent under this candidate generation.
    fn recheck_start(self, native: &dyn ConsensusApi, selected: &[u8], restored: &[u8]) -> io::Result<()> {
        use kaspa_consensus_core::palw_tb1::common_role::handover::TAG;
        self.check(native)?;
        if self.0.is_none() || !selected.starts_with(TAG) || restored != selected {
            return Err(invalid("restored epoch start differs from selected handover"));
        }
        Ok(())
    }

    pub(in crate::palw_tb1_holder) fn check(self, native: &dyn ConsensusApi) -> io::Result<()> {
        if self.0.is_some() && native.palw_producer_read_generation_v1() != self.0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

// A preview may intentionally project a future window. Only an active
// selected parent lets this fee row reach input selection and signing.
// Keep the approval ID distinct from the successor assignment ID.
fn recovery_fee_ready(
    signed: (Hash64, Hash64),
    expected: (Hash64, Hash64),
    parent: Result<(), &'static str>,
    preview: impl FnOnce() -> io::Result<Hash64>,
) -> io::Result<bool> {
    if signed != expected {
        return Err(invalid("initial common recovery differs from the approved fee plan"));
    }
    if parent.is_err() {
        return Ok(false);
    }
    if preview()? != expected.0 {
        return Err(invalid("initial common recovery differs from the approved fee plan"));
    }
    Ok(true)
}

fn in_phase(parent: u64, candidate: u64, last: u64) -> bool {
    parent < candidate && candidate <= last
}

fn role_freeze_due(
    schedule: &kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryRound,
    parent_blue: u64,
    (blue, daa): (u64, u64),
) -> bool {
    parent_blue < blue && schedule.accepts_role_freeze_at(blue, daa)
}

#[cfg(test)]
mod tests {
    #[test]
    fn projected_recovery_cannot_fund_before_the_selected_parent_activates() {
        let grant = (Hash64::from_u64_word(1), Hash64::from_u64_word(2));
        let reversed = (grant.1, grant.0);
        let inactive = Err("inactive selected parent");
        assert!(!recovery_fee_ready(grant, grant, inactive, || panic!("preview cannot activate the parent")).unwrap());
        assert!(recovery_fee_ready(reversed, grant, inactive, || unreachable!()).is_err());
        assert!(recovery_fee_ready(grant, grant, Ok(()), || Ok(grant.0)).unwrap());
        assert!(recovery_fee_ready(grant, grant, Ok(()), || Ok(grant.1)).is_err());
        let unavailable = recovery_fee_ready(grant, grant, Ok(()), || Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(unavailable.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn lease_wait_only_yields_on_a_typed_preflight_capacity_refusal() {
        use kaspa_consensus_core::palw_state_v2::fast_cycle::LeaseCapacityHold;
        use std::io;
        for hold in [LeaseCapacityHold::Range, LeaseCapacityHold::Work, LeaseCapacityHold::Preparation, LeaseCapacityHold::Collateral] {
            assert!(super::lease_capacity_hold(&io::Error::new(io::ErrorKind::InvalidData, hold)));
            assert!(!super::lease_capacity_hold(&io::Error::new(io::ErrorKind::InvalidData, hold.to_string())));
            assert!(!super::lease_capacity_hold(&io::Error::other(hold)));
        }
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::PermissionDenied, io::ErrorKind::UnexpectedEof] {
            assert!(!super::lease_capacity_hold(&kind.into()));
        }
    }

    use super::*;

    #[test]
    fn interrupted_minimal_payment_yields_to_an_independent_job_on_next_poll() {
        use turns::Lane;
        let mut next = Lane::Payment;
        let mut visit = |lane| match lane {
            Lane::Payment => Err(io::Error::new(io::ErrorKind::InvalidData, "pending payment image")),
            Lane::Job => Ok(Some(lane)),
            _ => Ok(None),
        };
        assert_eq!(next.run(&mut visit).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(next, Lane::Review);
        assert_eq!(next.run(&mut visit).unwrap(), Some(Lane::Job));
    }

    #[test]
    fn resident_final_checks_three_signed_carriers_on_each_mass_axis() {
        use kaspa_pq_validator_core::palw_carrier::CarrierFeeQuote;
        let quotes = vec![CarrierFeeQuote {
            fee_sompi: 1, change_sompi: 2, compute_mass: 30, transient_mass: 30, storage_mass: 30,
        }; 3];
        assert!(check_final_mass(&quotes, 90).is_ok());
        assert!(check_final_mass(&quotes[..2], 90).is_err());
        for axis in 0..3 {
            let mut over = quotes.clone();
            match axis {
                0 => over[2].compute_mass += 1,
                1 => over[2].transient_mass += 1,
                _ => over[2].storage_mass += 1,
            }
            assert!(check_final_mass(&over, 90).is_err());
        }
    }

    #[test]
    fn dag_replay_exception_is_limited_to_the_original_final_member() {
        use kaspa_consensus_core::tx::TransactionInput;
        let source = |i| TransactionOutpoint::new(Hash64::from_u64_word(3), i);
        let mut group: Vec<_> = (0..3).map(|i| {
            let mut tx = Transaction::default();
            tx.inputs.push(TransactionInput::new(source(i), vec![1], 0, 0));
            tx.finalize();
            tx
        }).collect();
        for (i, tx) in group.iter().enumerate() {
            assert_eq!(saved_final_spend(1, Some(&group), i, source(i as u32)), Some(tx));
            assert_eq!(saved_final_spend(5, Some(&group), i, source(i as u32)), Some(tx));
        }
        for kind in [0, 2, 3, 4] {
            assert!(saved_final_spend(kind, Some(&group), 0, source(0)).is_none());
        }
        assert!(saved_final_spend(1, None, 0, source(0)).is_none());
        assert!(saved_final_spend(1, Some(&group[..2]), 0, source(0)).is_none());
        assert!(saved_final_spend(1, Some(&group), 1, source(0)).is_none());
        group[0].inputs.push(TransactionInput::new(source(9), vec![2], 0, 0));
        assert!(saved_final_spend(1, Some(&group), 0, source(0)).is_none());
    }

    #[test]
    fn role_freeze_priority_uses_exact_candidate_even_across_blue_jumps() {
        let round = kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryRound {
            vss_and_freeze_blue: [3167, 3168, 3169, 3170, 3171, 3172],
            release_from_daa: 1600,
            deadline_exclusive_daa: 1650,
            freeze_policy: Hash64::from_bytes([7; 64]),
        };
        for parent in [3170, 3171] {
            assert!(role_freeze_due(&round, parent, (3172, 1599)));
            for clock in [(3171, 1599), (3173, 1599), (3172, 1600), (u64::MAX, 1599)] {
                assert!(!role_freeze_due(&round, parent, clock));
            }
        }
        assert!(!role_freeze_due(&round, 3172, (3172, 1599)));
        assert!(in_phase(3168, 3171, 3171));
        assert!(!in_phase(3168, 3172, 3171));
        assert!(!in_phase(3171, 3171, 3171));
    }

    #[test]
    fn independent_intake_pins_the_publication_generation() {
        use kaspa_consensus_core::palw_fast_final600::{cycle, offer};
        struct Moved;
        impl ConsensusApi for Moved {
            fn palw_producer_read_generation_v1(&self) -> Option<u64> { Some(8) }
        }
        let mut params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        assert!(!params.is_paid_devnet());
        let legacy = Config::new(params.clone());
        params.palw_resident_service_v3 = Some(100);
        let resident = Config::new(params);
        let lease = |version: u16| [cycle::LEASE_TAG.as_slice(), &version.to_le_bytes()].concat();
        for packet in [lease(1), lease(cycle::CycleLeaseV1::INDEPENDENT), lease(cycle::CycleLeaseV1::RESIDENT), lease(cycle::CycleLeaseV1::CERTIFIED_SUCCESSOR), offer::REVIEW_TAG.to_vec()] {
            assert!(CandidateGuard::for_resident(&packet, None, &legacy).unwrap().check(&Moved).is_ok());
            assert!(CandidateGuard::for_resident(&packet, None, &resident).is_err());
            assert!(CandidateGuard::for_resident(&packet, Some(7), &resident).unwrap().check(&Moved).is_err());
            CandidateGuard::for_resident(&packet, Some(8), &resident).unwrap().check(&Moved).unwrap();
        }
        CandidateGuard::for_resident(offer::TAG, None, &resident).unwrap().check(&Moved).unwrap();
    }

    #[test]
    fn clock_bound_fee_needs_publication_generation() {
        for tag in [b"TB1SFR01", b"TB1REL03", b"TB1CRT01", b"TB1PCF01", b"TB1CRA01",
            b"TB1EBK01", b"TB1CRF01", b"TB1CHO01", b"TB1HCR01", b"TB1RCV03", b"TB1JRD02", b"TB1JRD03", b"TB1RDY03", b"TB1VSP03",
            b"TB1KEY02", b"TB1KEY03", b"TB1KEY05", b"TB1KEY06", b"TB1RIN01", b"TB1ROU01"] {
            assert!(CandidateGuard::for_packet(tag, None).is_err());
            assert_eq!(CandidateGuard::for_packet(tag, Some(3)).unwrap().0, Some(3));
        }
        struct Generation(Option<u64>);
        impl ConsensusApi for Generation {
            fn palw_producer_read_generation_v1(&self) -> Option<u64> { self.0 }
        }
        let guard = CandidateGuard::for_packet(b"TB1CRF01payload", Some(3)).unwrap();
        assert!(guard.check(&Generation(Some(3))).is_ok());
        for current in [Some(4), Some(5), None] {
            assert_eq!(guard.check(&Generation(current)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
            let key = CandidateGuard::for_packet(b"TB1KEY02payload", Some(3)).unwrap();
            assert_eq!(key.check(&Generation(current)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
        assert!(CandidateGuard::for_packet(b"unrelated", None).unwrap().check(&Generation(None)).is_ok());
    }

    #[test]
    fn schedule_conflict_funding_requires_a_quote_and_an_unchanged_child_generation() {
        struct View;
        impl ConsensusApi for View {
            fn palw_producer_read_generation_v1(&self) -> Option<u64> { Some(7) }
            fn palw_tb1_check_conflict_packet(&self, tip: Hash64, _: &[u8]) -> io::Result<Option<(Hash64, u8)>> {
                Ok(Some((tip, 1)))
            }
        }
        let tip = Hash64::from_u64_word(22);
        let packet = b"TB1CEV02TB1REL01";
        assert_eq!(View.palw_tb1_check_conflict_packet(tip, packet).unwrap(), Some((tip, 1)));
        assert_eq!(View.palw_tb1_conflict_funding_preview(tip, packet).unwrap(), None);
        assert!(CandidateGuard::for_packet(packet, None).is_err());
        assert!(CandidateGuard::for_packet(packet, Some(6)).unwrap().check(&View).is_err());
        CandidateGuard::for_packet(packet, Some(7)).unwrap().check(&View).unwrap();
        let ordinary = b"TB1CEV02TB1REL03";
        assert_eq!(View.palw_tb1_conflict_funding_preview(tip, ordinary).unwrap(), Some((tip, 1)));
        assert!(CandidateGuard::for_packet(ordinary, None).unwrap().0.is_none());
    }

    #[test]
    fn both_schedule_openings_keep_the_quoted_generation_until_dispatch() {
        use kaspa_consensus_core::palw_state_v2::exec_carrier::control::{CANCEL, RELEASE, RESERVE, RESERVE_V2};
        struct View(u64);
        impl ConsensusApi for View {
            fn palw_producer_read_generation_v1(&self) -> Option<u64> { Some(self.0) }
        }
        for tag in [RESERVE, RESERVE_V2] {
            assert!(CandidateGuard::for_packet(tag, None).is_err());
            let guard = CandidateGuard::for_packet(tag, Some(4)).unwrap();
            guard.check(&View(4)).unwrap();
            assert_eq!(guard.check(&View(5)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
        for tag in [CANCEL, RELEASE] {
            assert!(CandidateGuard::for_packet(tag, None).unwrap().0.is_none());
        }
    }

    #[test]
    fn reopening_epoch_start_keeps_the_same_candidate_and_opening() {
        struct View(u64);
        impl ConsensusApi for View {
            fn palw_producer_read_generation_v1(&self) -> Option<u64> { Some(self.0) }
        }
        let packet = b"TB1CHO01selected";
        let guard = CandidateGuard::for_packet(packet, Some(3)).unwrap();
        assert!(guard.recheck_start(&View(3), packet, packet).is_ok());
        assert!(guard.recheck_start(&View(3), packet, b"TB1CHO01changed").is_err());
        assert!(guard.recheck_start(&View(4), packet, packet).is_err());
        assert!(CandidateGuard(None).recheck_start(&View(3), packet, packet).is_err());
    }

    #[test]
    fn minimal_approval_cannot_cross_a_candidate_change_before_dispatch() {
        use kaspa_consensus_core::palw_minimal_review_v1::{APPROVAL_TAG, miner::MINER_ADMISSION_TAG};
        struct View(Option<u64>);
        impl ConsensusApi for View {
            fn palw_producer_read_generation_v1(&self) -> Option<u64> { self.0 }
        }
        let mut payload = APPROVAL_TAG.to_vec();
        payload.extend_from_slice(b"retained approval");
        assert!(CandidateGuard::for_packet(&payload, None).is_err());
        // A collector can retain its exact bytes. Its earlier eligibility
        // cannot survive a generation change during fee or journal I/O.
        let before = CandidateGuard::for_packet(&payload, Some(7)).unwrap();
        before.check(&View(Some(7))).unwrap();
        for next in [Some(8), None] {
            assert_eq!(before.check(&View(next)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
        let rechecked = CandidateGuard::for_packet(&payload, Some(8)).unwrap();
        rechecked.check(&View(Some(8))).unwrap();
        assert!(CandidateGuard::for_packet(MINER_ADMISSION_TAG, None).unwrap().check(&View(None)).is_ok());
    }

    #[test]
    fn only_the_local_common_ready_requires_its_release_share() {
        use kaspa_consensus_core::palw_tb1::{
            qualification::{Tb1Ready, Tb1VssEnd},
            vss_public::successor_ready::{COMMON_JOINT_TAG, common_round_ref},
        };
        let root = tempfile::tempdir().unwrap();
        for packet in [COMMON_JOINT_TAG.as_slice(), b"TB1RDY01", b"TB1RDY02", b"TB1VSP03", b"TB1REL03"] {
            check_funded_ready(root.path(), None, packet).unwrap();
        }
        let assignment = Hash64::from_bytes([9; 64]);
        let round = common_round_ref(assignment, RecoveryPurpose::Role);
        let mut packet = ready_carrier::common_ready_message(&Tb1Ready {
            round_ref: round.as_byte_slice(), dealer_slot: 2, holder_slot: 3,
            end: Tb1VssEnd { end_anchor: [7; 64], transcript_root: [8; 64] }, signature: &[], position: 0,
        }).unwrap();
        packet.resize(ready_carrier::COMMON_READY_PACKET_BYTES, 0);
        assert!(check_funded_ready(root.path(), None, &packet).is_err());
        let error = check_funded_ready(root.path(), Some((assignment, 3)), &packet).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn common_control_gate_is_preserved_for_joint_ready_and_non_role_certificates() {
        assert!(common_control_required("joint-ready.packet", b"TB1CRA01"));
        assert!(common_control_required("certificate-reference-checked.packet", b"TB1EXE01"));
        assert!(common_control_required("certificate-reference-checked.packet", b"TB1CRA0"));
        assert!(!common_control_required("certificate-reference-checked.packet", b"TB1CRA01"));
        assert!(!common_control_required("ready-packet-checked", b"TB1RDY01"));
        assert!(!common_control_required("epoch-start.packet", b"TB1HCR01"));
    }
    #[test]
    fn publication_names_bind_the_stage_and_full_round() {
        let id = Hash64::from_u64_word(3);
        for (name, stage) in [
            ("release-batch", Publication::Batch),
            ("certificate-reference", Publication::Reference),
            ("freeze-certificate", Publication::Freeze),
        ] {
            assert_eq!(Publication::from_name(&format!("{name}-{id}.packet")), Some((stage, id)));
            assert_eq!(Publication::from_name(&format!("{name}-{id}.packet.old")), None);
        }
        assert_eq!(Publication::from_name("release-batch-2.packet"), None);
        assert_eq!(Publication::from_name(&format!("unknown-certificate-{id}.packet")), None);
    }

    #[test]
    fn gc2_panel_c1_wallet_requires_named_ordinary_coin_and_reprices_retries_identically() {
        use kaspa_consensus_core::{
            mldsa87_primitives::p2pkh_mldsa87_spk,
            palw_gc2::certificate::{HEADER_BYTES, MAGIC, VOTE_BYTES},
            subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            tx::UtxoEntry,
        };
        use libcrux_ml_dsa::ml_dsa_87;
        let root = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let point = TransactionOutpoint::new(h(883), 4);
        let slot = h(801);
        assert!(!is_gc2_packet(super::super::gc2::c1::FEE_NAME));
        let plan = |point: &str| {
            serde_json::json!({"genesis":h(8),"maximum_fee_sompi":2_000_000,"entries":[
            {"assignment":slot,"packet":super::super::gc2::c1::FEE_NAME,"outpoint":point}]})
        };
        std::fs::write(root.path().join("common-fees.json"), serde_json::to_vec(&plan("gc2-reservation")).unwrap()).unwrap();
        assert!(matches!(Fees::open(root.path(),h(8),false,None),Err(e) if e.kind()==io::ErrorKind::InvalidData));
        use std::os::unix::fs::PermissionsExt;
        let seed = root.path().join("ready-fee.seed");
        std::fs::write(&seed, [95; 32]).unwrap();
        std::fs::set_permissions(&seed, std::fs::Permissions::from_mode(0o600)).unwrap();
        let named = format!("{}:{}", point.transaction_id, point.index);
        std::fs::write(root.path().join("common-fees.json"), serde_json::to_vec(&plan(&named)).unwrap()).unwrap();
        let plan = Fees::open(root.path(), h(8), false, None).unwrap().unwrap();
        assert_eq!(plan.rows, vec![(slot, super::super::gc2::c1::FEE_NAME.to_string(), Some(point))]);
        let payer = plan.payer;
        let script = p2pkh_mldsa87_spk(&kaspa_hashes::blake2b_512_address_payload(payer.verification_key.as_ref()).as_bytes());
        let entry = UtxoEntry::new(5_000_000, script, 1, false);
        let config = Config::new(kaspa_consensus_core::config::params::palw_t12_shipped_params());
        // Wallet boundary only: the native collector independently checks each
        // vote's real original assignment before yielding this canonical frame.
        let mut payload = MAGIC.to_vec();
        payload.extend_from_slice(&1u16.to_le_bytes());
        for id in [h(1), h(2), h(3), h(4)] {
            payload.extend_from_slice(id.as_byte_slice());
        }
        payload.extend_from_slice(&3u16.to_le_bytes());
        for id in [11u8, 12, 13] {
            payload.extend_from_slice(&[id; 64]);
            let voter = ml_dsa_87::generate_key_pair([id; 32]);
            let sig = ml_dsa_87::sign(&voter.signing_key, b"wallet-test-fixture", b"MISAKA/test/wallet", [id; 32]).unwrap();
            payload.extend_from_slice(sig.as_slice());
        }
        assert_eq!(payload.len(), HEADER_BYTES + 3 * VOTE_BYTES);
        let fund =
            |cap| kaspa_pq_validator_core::palw_carrier::fund_holder_carrier(&config, &payer, point, &entry, payload.clone(), cap);
        let tx = fund(2_000_000).unwrap();
        let fee = entry.amount - tx.outputs[0].value;
        assert_eq!(tx.inputs.len(), 1);
        assert_eq!(tx.inputs[0].previous_outpoint, point);
        assert_eq!(tx.subnetwork_id, SUBNETWORK_ID_PALW_LIFECYCLE);
        assert_eq!(tx.payload, payload);
        assert_eq!(tx.outputs[0].script_public_key, entry.script_public_key);
        assert!(fee > 0 && fee <= 2_000_000);
        assert!(fund(fee - 1).is_err());
        retain_funded_transaction(root.path(), point, &tx).unwrap();
        let retry = fund(fee).unwrap();
        assert_eq!(borsh::to_vec(&retry).unwrap(), borsh::to_vec(&tx).unwrap());
        retain_funded_transaction(root.path(), point, &retry).unwrap();
        let mut changed = retry;
        changed.payload.push(0);
        changed.finalize();
        assert!(retain_funded_transaction(root.path(), point, &changed).is_err());
    }

    #[test]
    fn restart_reopens_identical_transaction_and_rejects_changed_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let point = TransactionOutpoint { transaction_id: Hash64::from_u64_word(3), index: 0 };
        let mut tx = Transaction::default();
        retain_funded_transaction(dir.path(), point, &tx).unwrap();
        retain_funded_transaction(dir.path(), point, &tx).unwrap();
        tx.payload.push(1);
        assert!(retain_funded_transaction(dir.path(), point, &tx).is_err());
        tx.payload.clear();
        retain_funded_transaction(dir.path(), point, &tx).unwrap();
    }

    #[test]
    fn isolated_fee_extension_preserves_original_inputs_and_custody() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let hash = Hash64::from_u64_word;
        let old = root.join("common-fees.json");
        let next = root.join("common-fees-next.json");
        let entry = |name, index| serde_json::json!({"assignment":hash(2),"packet":name,"outpoint":format!("{}:{index}",hash(3))});
        let plan = |genesis, cap, entries: Vec<serde_json::Value>| serde_json::json!({"genesis":genesis,"maximum_fee_sompi":cap,"entries":entries});
        let store = |path: &Path, data: serde_json::Value| std::fs::write(path, serde_json::to_vec(&data).unwrap()).unwrap();
        let original = entry("ready-a", 0);
        let additional = entry("ready-b", 1);
        store(&old, plan(hash(1), 50, vec![original.clone()]));
        let pinned = std::fs::read(&old).unwrap();
        let seed = root.join("ready-fee.seed");
        std::fs::write(&seed, [91; 32]).unwrap();
        std::fs::set_permissions(&seed, std::fs::Permissions::from_mode(0o600)).unwrap();
        store(&next, plan(hash(1), 50, vec![original.clone(), additional.clone()]));
        let initial = Fees::open(root, hash(1), false, None).unwrap().unwrap();
        let extended = Fees::open(root, hash(1), true, None).unwrap().unwrap();
        assert_eq!((initial.rows.len(), extended.rows.len()), (1, 2));
        assert_eq!(initial.rows, extended.rows[..1]);
        assert_eq!(initial.payer.verification_key.as_ref(), extended.payer.verification_key.as_ref());
        for (genesis, cap, entries) in [
            (hash(1), 50, vec![additional.clone(), original.clone()]),
            (hash(1), 50, vec![original.clone()]),
            (hash(1), 51, vec![original.clone(), additional.clone()]),
            (hash(2), 50, vec![original.clone(), additional]),
            (hash(1), 50, vec![original.clone(), entry("ready-b", 0)]),
            (hash(1), 50, vec![original.clone(), entry("ready-a", 1)]),
        ] {
            store(&next, plan(genesis, cap, entries));
            assert!(matches!(Fees::open(root, hash(1), true, None), Err(e) if e.kind()==io::ErrorKind::InvalidData));
        }
        assert_eq!(pinned, std::fs::read(old).unwrap());
    }

    #[test]
    fn missing_authority_is_idle_and_ambiguous_inputs_fail_before_loading_payer() {
        let dir = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word;
        assert!(Fees::open(dir.path(), id(1), false, None).unwrap().is_none());
        let point = format!("{}:1", id(3));
        for (first, second) in [("ready-a", "ready-b"), ("ready-a", "ready-a"), ("../key", "ready-a")] {
            let entries = [first, second].map(|packet| serde_json::json!({"assignment":id(2), "packet":packet, "outpoint":point}));
            let plan = serde_json::json!({"genesis":id(1),"maximum_fee_sompi":1000,"entries":entries});
            std::fs::write(dir.path().join("common-fees.json"), serde_json::to_vec(&plan).unwrap()).unwrap();
            assert!(matches!(Fees::open(dir.path(), id(1), false, None),Err(e) if e.kind()==io::ErrorKind::InvalidData));
        }
    }
}
