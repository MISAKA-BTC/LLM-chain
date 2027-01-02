//! Produce or independently replay a registered HEX64 Original at a pinned public chain point.
use kaspa_consensus_core::tx::{TransactionOutpoint, UtxoEntry};
use misaka_palw_sdk::state_carriage_rpc::read_with_transport_retry;
use std::io::Read;
#[path = "paid_hex64_packet_journal.rs"]
mod packet_journal;
mod canonical_work;
mod court_reporter;
pub use misaka_palw_remote::tb1_exposure::exec_input::court_direct;
mod watch;
pub mod original_window;
pub mod exec_payment;
mod fresh;
pub(crate) use fresh::{FreshCandidate, check_fresh_candidate_disclosure, parse_fresh_candidate};
use misaka_palw_remote::registered_artifact;
pub use misaka_palw_remote::registered_artifact::ModelFetchPending;
use kaspa_consensus_core::{
    Hash64,
    config::{Config, params::Params},
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_model_market_v1::moe2::{
        award_reference::{Moe2AwardReference, Moe2AwardSource},
        settlement::Moe2ExecSlot,
    },
    palw_prompt_ids_v1::prompt_token_ids_root_v1,
    palw_qf1::{attempt, decoder_spec::DecoderSpec},
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2},
    palw_tb1::{exec_close_carrier::ExecCloseCarrier, exec_registration::*, panel_reply_carrier::*, qf1_original_carrier::*},
    palw_tokenizer_rendering_v1::palw_tokenizer_raw_commitment_v1,
};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::tb1_exposure::exec_input::material_request::{LOCAL_ORIGINAL_DOMAIN, LocalOriginalBody};
use misaka_palw_tir_exec::{
    TirExecutor,
    node::{TirArtifactV1, decoder_trace::DecoderPositionTrace, decoder_work::DecoderWork},
    readout::DecoderReadout,
};
use serde::Deserialize;
use std::{fs::File, io::{BufWriter, Write}, path::{Path, PathBuf}};

pub mod worker_timing;
// Producer proposals and immutable selected replay inputs remain different
// types. Both retain all 512 bits; only legacy execution renders attempt32.
enum WorkerInput {
    Legacy(Vec<u32>),
    Proposed { runtime: kaspa_consensus_core::palw_gc2::runtime::Runtime, input: kaspa_consensus_core::palw_gc2::runtime::ProposedInput },
    Selected { _runtime: kaspa_consensus_core::palw_gc2::runtime::Runtime, input: kaspa_consensus_core::palw_gc2::runtime::DerivedInput },
}
impl WorkerInput {
    fn tokens(&self) -> &[u32] {
        match self { Self::Legacy(ids) => ids, Self::Proposed { input, .. } => input.tokens(), Self::Selected { input, .. } => input.tokens() }
    }
    fn gc2_journal(&self) -> Option<serde_json::Value> {
        let (context, attempt, work) = match self {
            Self::Legacy(_) => return None,
            Self::Proposed { input, .. } => (input.context_id(), input.canonical_attempt(), input.work_key()),
            Self::Selected { input, .. } => (input.context_id(), input.canonical_attempt(), input.work_key()),
        };
        Some(serde_json::json!({"inputProfile":"gc2-byte64-v1","canonicalAttempt":attempt,"executionContext":context,"workKey":work}))
    }
    fn proposed_binding(&self, claim: Hash64, body: &LocalOriginalBody)
        -> Result<Option<kaspa_consensus_core::palw_gc2::runtime::OriginalBinding>, Box<dyn std::error::Error>> {
        match self {
            Self::Legacy(_) => Ok(None),
            Self::Proposed { runtime, input } => Ok(Some(runtime.proposed_original_binding(input, claim, body.counts, body.roots, body.ticket)
                .map_err(|e| format!("GC2 owner declaration differs from actual work: {e:?}"))?)),
            Self::Selected { .. } => Err("selected replay input cannot create a new Original declaration".into()),
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    #[serde(skip)]
    online: bool,
    #[serde(default)]
    close_block: SourceBody,
    slot: u64,
    artifact: Option<PathBuf>,
    tokenizer: Option<PathBuf>,
    job: Option<PathBuf>,
    /// Optional local copies to compare with the disclosure in the certified EXEC close.
    base: Option<PathBuf>,
    frame: Option<PathBuf>,
    operation: Operation,
}

/// Existing requests name a JSON block file. A hash selects authenticated
/// retained Court material, or the node's verified block body when online.
#[derive(Clone, Deserialize, Default)]
#[serde(untagged, deny_unknown_fields)]
enum SourceBody {
    #[default]
    #[serde(skip)]
    Discover,
    File(PathBuf),
    Selected { block_hash: Hash64 },
    #[serde(skip)]
    Loaded(Box<kaspa_consensus_core::block::Block>),
}

impl SourceBody {
    async fn resolve_online(
        &mut self, client: &kaspa_wrpc_client::KaspaRpcClient, state: &PalwChainStateV2,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if let Self::Selected { block_hash } = self {
            let block = match state.qf1_retained_source_body(*block_hash)? {
                Some(block) => block,
                None => fetch_authenticated_body(client, *block_hash).await?,
            };
            *self = Self::Loaded(Box::new(block));
        }
        Ok(())
    }

    fn open(self, state: &PalwChainStateV2) -> Result<kaspa_consensus_core::block::Block, Box<dyn std::error::Error>> {
        match self {
            Self::Discover => Err("close_block is required outside registered miner discovery".into()),
            Self::File(path) => accepted_body(&path, 64 << 20),
            Self::Loaded(block) => Ok(*block),
            Self::Selected { block_hash } => state.qf1_retained_source_body(block_hash)?
                .ok_or_else(|| format!("missing retained body {block_hash}; supply a block file for offline use").into()),
        }
    }
}

/// Public commitments used to match independent worker authorizations before registration.
#[derive(Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobOpening {
    token_root: Hash64,
    source: Option<Hash64>,
    tokenizer: Option<Hash64>,
}

impl JobOpening {
    pub fn matches_token_ids(&self, ids: &[u32]) -> Result<bool, Box<dyn std::error::Error>> {
        Ok(self.token_root == prompt_token_ids_root_v1(ids)?)
    }

    pub fn from_files(job: &Path, tokenizer: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        Self::open_files(job, tokenizer).map(|(opening, _)| opening)
    }

    fn open_files(job: &Path, tokenizer: &Path) -> Result<(Self, Vec<u32>), Box<dyn std::error::Error>> {
        let job = read(job, 32 << 10)?;
        let tokenizer = read(tokenizer, 32 << 20)?;
        let ids = misaka_palw_base0::tokenizer::QwenTokenizer::from_json(&tokenizer)?
            .encode_without_specials(std::str::from_utf8(&job)?)?;
        Ok((Self {
            token_root: prompt_token_ids_root_v1(&ids)?,
            source: Some(Hash64::from_bytes(*blake2b_simd::blake2b(&job).as_array())),
            tokenizer: Some(palw_tokenizer_raw_commitment_v1(&tokenizer)),
        }, ids))
    }
}

impl Request {
    fn job_opening(&self) -> Result<JobOpening, Box<dyn std::error::Error>> {
        self.open_tokens().map(|(opening, _)| opening)
    }

    fn open_tokens(&self) -> Result<(JobOpening, Vec<u32>), Box<dyn std::error::Error>> {
        if let Operation::Final { job_token_ids: Some(ids), .. } | Operation::Award { job_token_ids: Some(ids), .. } = &self.operation {
            if self.job.is_some() || self.tokenizer.is_some() {
                return Err("choose the prior job token opening or the original job and tokenizer".into());
            }
            return Ok((JobOpening { token_root: prompt_token_ids_root_v1(ids)?, source: None, tokenizer: None }, ids.clone()));
        }
        JobOpening::open_files(self.job.as_deref().ok_or("missing signed job source")?,
            self.tokenizer.as_deref().ok_or("missing registered tokenizer")?)
    }

    fn load(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        Ok(serde_json::from_slice(&read(path, 64 << 10)?)?)
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct PanelResponsibilityFunding {
    bond: TransactionOutpoint,
    owner_seed: PathBuf,
    fee: Funding,
}

// Local, unsigned authority only. The wire always carries a concrete u64.
#[derive(Clone, Copy, Deserialize)]
#[serde(untagged)]
enum SupplierLot {
    Fixed(u64),
    Selected(NextSupplierLot),
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum NextSupplierLot {
    NextSelected,
}

impl SupplierLot {
    fn resolve(self, sequence: u64, shared_producer: bool) -> Result<u64, &'static str> {
        // before_court reserves the producer first. An automatic offer must
        // authorize a dedicated bond, never absorb another reservation.
        let next = sequence.checked_add(if shared_producer { 2 } else { 1 }).ok_or("supplier lot overflow")?;
        match self {
            Self::Fixed(lot) if lot == next => Ok(lot),
            Self::Fixed(_) => Err("fixed supplier lot differs from selected BMR1 sequence"),
            Self::Selected(_) if shared_producer => Err("automatic supplier lot requires a distinct bond"),
            Self::Selected(NextSupplierLot::NextSelected) => Ok(next),
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct SupplierOffer {
    signer_seed: PathBuf,
    bond: kaspa_consensus_core::tx::TransactionOutpoint,
    lot: SupplierLot,
    principal: u64,
    maximum_total_fee: u64,
    max_until_exclusive: u64,
    response_inputs: [kaspa_consensus_core::tx::TransactionOutpoint; 2],
    /// Offline preview in signed input order. Online preparation reads both
    /// values from the pinned node, regardless of these optional previews.
    response_utxos: Option<[UtxoEntry; 2]>,
    response_fees: [u64; 2],
    reuse_response_change: bool,
    publication_fee: Funding,
}

impl SupplierOffer {
    fn reviewed_lot(&self, state: &PalwChainStateV2, producer: PalwBondKeyV2) -> Result<u64, Box<dyn std::error::Error>> {
        let bond = PalwBondKeyV2(self.bond);
        state.bond(&bond).ok_or("missing supplier bond")?;
        let sequence = state.bmr1_source_checked_v1(bond)?.map_or(0, |source| source.sequence);
        Ok(self.lot.resolve(sequence, bond == producer)?)
    }
}

#[derive(Clone, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    /// Full read-only replay. No key, funding, panel assignment or carrier.
    ObserveOriginal {
        claim: Hash64,
        observation_id: Hash64,
        #[serde(skip)]
        original_block: SourceBody,
    },
    MaterialRequest {
        claim: Hash64,
        #[serde(default)]
        original_block: SourceBody,
        openings: Vec<kaspa_consensus_core::palw_tb1::panel_material::PublicOpening>,
        direct: Option<court_direct::Options>,
        #[serde(default)]
        public_dispute: bool,
        fees: [Funding; 2],
    },
    MaterialRequestStatus {
        claim: Hash64,
        actor: Hash64,
        opening: Option<kaspa_consensus_core::palw_tb1::panel_material::PublicOpening>,
    },
    MaterialReply { claim: Hash64, actor: Hash64, request_block: Hash64, payload: PathBuf, fees: [Funding; 2] },
    Challenge {
        original_block: SourceBody,
        evidence: Challenge,
        /// If present, fund the selected seat's notice. The Court disclosure
        /// may then be submitted separately with its own fee inputs.
        notice_panel_seed: Option<PathBuf>,
        fees: [Funding; 2],
    },
    Mine {
        owner_seed: PathBuf,
        producer_seed: PathBuf,
        producer_bond: kaspa_consensus_core::tx::TransactionOutpoint,
        supplier: Option<SupplierOffer>,
        fees: [Funding; 3],
    },
    Original {
        owner_seed: PathBuf,
        producer_seed: PathBuf,
        producer_bond: kaspa_consensus_core::tx::TransactionOutpoint,
        supplier: Option<SupplierOffer>,
        fees: [Funding; 3],
    },
    Award {
        #[serde(default)]
        original_block: SourceBody,
        source_block: Option<PathBuf>,
        source_authority: Option<SourceAuthority>,
        job_token_ids: Option<Vec<u32>>,
        fees: [Funding; 3],
    },
    Final {
        #[serde(default)]
        original_block: SourceBody,
        job_token_ids: Option<Vec<u32>>,
        fees: [Funding; 3],
    },
    Replay {
        #[serde(default)]
        original_block: SourceBody,
        panel_seed: PathBuf,
        replay_directory: Option<PathBuf>,
        history_filing_directory: Option<PathBuf>,
        responsibility: Option<PanelResponsibilityFunding>,
        fees: [Funding; 2],
    },
}

pub fn check_fee_inputs(state: &PalwChainStateV2, fees: &[Funding]) -> Result<(), &'static str> {
    check_stage_inputs(state, fees, None)
}

fn check_stage_inputs(state: &PalwChainStateV2, fees: &[Funding], reply: Option<Hash64>) -> Result<(), &'static str> {
    if fees.iter().any(|fee| state.qf1_supplier_input_reserved(fee.point)) {
        let funding = reply.and_then(|claim| state.qf1_current_supplier_reply_funding(claim))
            .ok_or("fee input is reserved for a pending supplier response")?;
        if !fees.iter().map(|fee| fee.point).eq(funding.inputs) {
            return Err("signed reply and reference must use the owning Claim's current pair");
        }
    }
    for (i, fee) in fees.iter().enumerate() {
        if state.bond(&PalwBondKeyV2(fee.point)).is_some() {
            return Err("paid HEX64 fees require UTXOs outside registered bonds");
        }
        if fees[..i].iter().any(|previous| previous.point == fee.point) {
            return Err("paid HEX64 fee inputs must be distinct");
        }
    }
    Ok(())
}

#[derive(Clone, Deserialize)]
#[serde(tag = "relation", rename_all = "snake_case", deny_unknown_fields)]
enum Challenge {
    TirLane { witness: PathBuf },
    ExecInput { disclosure: PathBuf },
    End { opening: PathBuf },
    EarlyEos { opening: PathBuf },
    PositionGeometry { position: u32, headers: PathBuf, record: PathBuf, trace_path: PathBuf },
    Geometry { position: u32, occurrence: u32, node: u16, lane: u32, tile: PathBuf },
    Readout { position: u32, lane: u32, tile: PathBuf, row: PathBuf },
    Decision { position: u32, selected: u32, candidate: u32, chosen_tile: PathBuf, candidate_tile: PathBuf, answer_path: PathBuf },
}

impl Challenge {
    fn disclosure(
        self,
    ) -> Result<(kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation, Vec<u8>), Box<dyn std::error::Error>> {
        use kaspa_consensus_core::{
            palw_qf1::{hex64_terminal::MAX_READOUT_OPENING_BYTES, hex64_tiles::MAX_TICKET_TILE_BYTES},
            palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation,
        };
        let mut wire = Vec::new();
        let tile = |wire: &mut Vec<u8>, path: &Path| -> Result<(), Box<dyn std::error::Error>> {
            let bytes = read(path, MAX_TICKET_TILE_BYTES)?;
            wire.extend_from_slice(&u32::try_from(bytes.len())?.to_le_bytes());
            wire.extend_from_slice(&bytes);
            Ok(())
        };
        let relation = match self {
            Self::TirLane { witness } => {
                wire = read(&witness, kaspa_consensus_core::palw_qf1::hex64_history::MAX_LOCAL_FILING_BYTES)?;
                if !wire.starts_with(b"PALWHCW1") { return Err("expected a complete local TIR witness".into()); }
                Qf1TerminalRelation::TirLane
            }
            Self::ExecInput { disclosure } => {
                wire = read(&disclosure, Qf1TerminalRelation::ExecInput.max_disclosure_bytes())?;
                Qf1TerminalRelation::ExecInput
            }
            Self::End { opening } => {
                wire = read(&opening, Qf1TerminalRelation::End.max_disclosure_bytes())?;
                Qf1TerminalRelation::End
            }
            Self::EarlyEos { opening } => {
                wire = read(&opening, Qf1TerminalRelation::EarlyEos.max_disclosure_bytes())?;
                Qf1TerminalRelation::EarlyEos
            }
            Self::PositionGeometry { position, headers, record, trace_path } => {
                wire.push(1);
                wire.extend(position.to_le_bytes());
                let headers = read(&headers, 4 * 72)?;
                if headers.len() != 4 * 72 {
                    return Err("expected four HEX64 work commitments".into());
                }
                wire.extend(headers);
                let bytes = read(&record, MAX_TICKET_TILE_BYTES)?;
                wire.extend(u16::try_from(bytes.len())?.to_le_bytes());
                wire.extend(bytes);
                wire.extend(read(&trace_path, 64 * 64)?);
                Qf1TerminalRelation::TraceGeometry
            }
            Self::Geometry { position, occurrence, node, lane, tile } => {
                wire.push(0);
                wire.extend(position.to_le_bytes());
                wire.extend(occurrence.to_le_bytes());
                wire.extend(node.to_le_bytes());
                wire.extend(lane.to_le_bytes());
                wire.extend(read(&tile, MAX_TICKET_TILE_BYTES)?);
                Qf1TerminalRelation::TraceGeometry
            }
            Self::Readout { position, lane, tile: numerical, row } => {
                wire.extend(position.to_le_bytes());
                wire.extend(lane.to_le_bytes());
                tile(&mut wire, &numerical)?;
                wire.extend(read(&row, MAX_READOUT_OPENING_BYTES)?);
                Qf1TerminalRelation::ReadoutChunk
            }
            Self::Decision { position, selected, candidate, chosen_tile, candidate_tile, answer_path } => {
                for value in [position, selected, candidate] {
                    wire.extend(value.to_le_bytes());
                }
                tile(&mut wire, &chosen_tile)?;
                tile(&mut wire, &candidate_tile)?;
                wire.extend(read(&answer_path, 32 * 64)?);
                Qf1TerminalRelation::DecodeDecision
            }
        };
        Ok((relation, wire))
    }
}

fn infer(
    artifact: &TirArtifactV1,
    descriptor: Hash64,
    attempt: [u8; 32],
    tokens: &[u32],
    limit: u32,
    eos: Option<u32>,
    mut journal: Option<&mut dyn Write>,
    mut archive: Option<(&mut File, u32)>,
    observation: Option<&misaka_palw_remote::tb1_exposure::runtime_events::Observation>,
) -> Result<(LocalOriginalBody, Vec<u32>), Box<dyn std::error::Error>> {
    let (&first, rest) = tokens.split_first().ok_or("empty HEX64 input")?;
    let source = DecoderReadout::resolve(artifact.plan())?;
    let mut work = DecoderWork::new(attempt, descriptor.as_bytes(), tokens, source.width)?;
    artifact.check_weights_unmodified()?;
    let mut exec = TirExecutor::new(artifact.plan(), artifact.params())?;
    let mut remaining = rest.iter().copied();
    let mut token = first;
    let mut generated = Vec::new();
    let mut row = Vec::new();
    let mut archive_offset = 0u64;
    let inference = observation.map(|o| o.begin("inference_started", "inference_finished", concat!(file!(), "::infer")));
    loop {
        let pos = exec.pos();
        let next = remaining.next();
        let mut trace = DecoderPositionTrace::new(pos);
        if let Some((_, limit)) = &archive { trace.retain_position(*limit); }
        if next.is_some() {
            exec.step(token, &mut trace)?;
        } else {
            trace.observe_readout(source.slot);
            source.step_with_trace(&mut exec, token, &mut row, &mut trace)?;
        }
        let (tiles, root) = trace.commitment(&descriptor.as_bytes())?;
        let first_tile = trace.readout_first_tile();
        work.position(pos, tiles, root, first_tile.map(|index| (index, row.as_slice())))?;
        if let Some(out) = journal.as_deref_mut() {
            let mut entry = serde_json::json!({"position":pos,"token":token,"tiles":tiles,"root":root,
                "readoutFirstTile":first_tile,"readoutHex":first_tile.map(|_| hex(&row))});
            if let Some((file, _)) = archive.as_mut() {
                let bytes = trace.take_position_archive().ok_or("missing captured position")?;
                file.write_all(&bytes)?;
                entry["tileOffset"] = archive_offset.into();
                archive_offset = archive_offset.checked_add(bytes.len() as u64).ok_or("tile offset overflow")?;
            }
            write_replay_row(out, &entry)?;
        }
        if let Some(input) = next {
            token = input;
            continue;
        }
        let (_, logits) = exec.logits();
        if logits.len() == 0 {
            return Err("empty HEX64 logits".into());
        }
        let mut best = 0;
        for index in 1..logits.len() {
            if logits.get(index) > logits.get(best) {
                best = index;
            }
        }
        token = u32::try_from(best)?;
        generated.push(token);
        if Some(token) == eos || generated.len() == limit as usize {
            break;
        }
    }
    let result = work.finish(&generated, eos, limit)?;
    if let Some(phase) = inference { phase.finish("ok", None, None); }
    artifact.check_weights_unmodified()?;
    Ok((LocalOriginalBody { counts: result.counts, roots: result.roots, ticket: result.ticket }, generated))
}

fn write_replay_row(out: &mut dyn Write, row: &serde_json::Value) -> std::io::Result<()> {
    serde_json::to_writer(&mut *out, row)?;
    out.write_all(b"\n")
}

fn retain_record(file: tempfile::NamedTempFile, directory: &Path, name: &str) -> std::io::Result<PathBuf> {
    use std::{io::Read, os::unix::fs::OpenOptionsExt};
    let path = directory.join(name);
    file.as_file().sync_all()?;
    match file.persist_noclobber(&path) {
        Ok(_) => (),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
            let mut pending = File::open(e.file.path())?;
            let mut saved = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&path)?;
            let remaining = pending.metadata()?.len();
            if !saved.metadata()?.is_file() || saved.metadata()?.len() != remaining {
                return Err(std::io::Error::other("conflicting G14 duty record"));
            }
            let mut a = [0; 8192];
            let mut b = [0; 8192];
            loop {
                let n = pending.read(&mut a)?;
                if n == 0 { break; }
                saved.read_exact(&mut b[..n])?;
                if a[..n] != b[..n] { return Err(std::io::Error::other("conflicting G14 duty record")); }
            }
        }
        Err(e) => return Err(e.error),
    }
    File::open(directory)?.sync_all()?;
    Ok(path)
}

#[derive(Debug)]
pub struct CourtHandoff {
    pub terminal_request: bool,
    pub claim: Hash64,
    pub original: Hash64,
    pub path: PathBuf,
}

impl std::fmt::Display for CourtHandoff {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Court handoff for {} retained at {}", self.claim, self.path.display())
    }
}
impl std::error::Error for CourtHandoff {}

fn retain_court_handoff(root: &Path, claim: Hash64, original: Hash64, filing: Option<&[u8]>) -> std::io::Result<PathBuf> {
    let directory = root.join(claim.to_string());
    std::fs::create_dir_all(&directory)?;
    File::open(root)?.sync_all()?;
    let mut file = tempfile::NamedTempFile::new_in(&directory)?;
    let name = if let Some(payload) = filing {
        file.write_all(payload)?;
        format!("history-{original}.filing")
    } else { format!("terminal-{original}.request") };
    retain_record(file, &directory, &name)
}

// Keep the signing decision with the seat's key, independently of where an
// operator puts a large trace or the request JSON.
fn reserve_panel_result(seed_path: &Path, duty: &[u8; 64], approves: bool) -> std::io::Result<()> {
    let key = seed_path.canonicalize()?;
    let directory = key.parent().ok_or_else(|| std::io::Error::other("missing signer directory"))?;
    let mut record = tempfile::NamedTempFile::new_in(directory)?;
    record.write_all(if approves { b"approve" } else { b"mismatch" })?;
    retain_record(record, directory, &format!("g14-decision-{}", hex(duty)))?;
    Ok(())
}

// The native reply marker includes the signature bytes. Keep the first
// successfully persisted randomized signature so retries reproduce that marker.
fn retained_panel_approval(
    seed_path: &Path, duty: &[u8; 64], panel: &ml_dsa_87::MLDSA87KeyPair,
) -> std::io::Result<ml_dsa_87::MLDSA87Signature> {
    use std::{io::{Error, ErrorKind}, os::unix::fs::OpenOptionsExt};
    reserve_panel_result(seed_path, duty, true)?;
    let seed = seed_path.canonicalize()?;
    let directory = seed.parent().ok_or_else(|| Error::other("missing signer directory"))?;
    let path = directory.join(format!("g14-approval-{}", hex(duty)));
    let message = replay_message(duty, actor_id(&panel.verification_key));
    let open = || File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&path);
    let mut saved = match open() {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let sig = ml_dsa_87::sign(&panel.signing_key, &message, REPLAY_SIGNATURE_DOMAIN, randomness()?)
                .map_err(|_| Error::other("G14 signature"))?;
            let mut pending = tempfile::NamedTempFile::new_in(directory)?;
            pending.write_all(sig.as_slice())?;
            pending.as_file().sync_all()?;
            match pending.persist_noclobber(&path) {
                Ok(_) => (),
                Err(e) if e.error.kind() == ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.error),
            }
            open()?
        }
        Err(e) => return Err(e),
    };
    let mut bytes = [0; 4627];
    let metadata = saved.metadata()?;
    if !metadata.is_file() || metadata.len() != bytes.len() as u64 {
        return Err(Error::other("invalid retained G14 approval size"));
    }
    saved.read_exact(&mut bytes)?;
    let signature = ml_dsa_87::MLDSA87Signature::new(bytes);
    ml_dsa_87::verify(&panel.verification_key, &message, REPLAY_SIGNATURE_DOMAIN, &signature)
        .map_err(|_| Error::other("retained G14 approval differs from the duty or seat"))?;
    File::open(directory)?.sync_all()?;
    Ok(signature)
}

/// Reopen the G14 work and Court state at the DAA used for this Final review.
#[derive(Debug)]
pub struct FinalNotReady;

impl std::fmt::Display for FinalNotReady {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("Final requires approved replay, satisfied Original contract and eligible funded work")
    }
}
impl std::error::Error for FinalNotReady {}

pub fn review_final(
    params: &Params, state: &PalwChainStateV2, parent: Hash64, daa: u64, source: Moe2AwardSource<'_>,
    close: &kaspa_consensus_core::block::Block, original: &kaspa_consensus_core::block::Block, disclosure: &[u8],
) -> Result<[u8; 64], Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{palw_state_v2::Qf1TerminalUpdate, palw_tb1::qf1_work_carrier::resolve_final_work};
    if !params.palw_fow1_public_final_active_at(daa) {
        return Err("public FOW1 Final is inactive".into());
    }
    let (_, deadline) = state.qf1_original_receipt(source.reference.claim).ok_or("missing Final Original")?;
    let post_final = daa < deadline
        && state.permits_early_paid_final(params, source.reference.claim, source.reference.close)?;
    if (daa < deadline && !post_final) || state.tb1_exec_certificate(source.reference.close).is_none() {
        return wait_for_final(state, parent, source, close);
    }
    let selected = state.last_point().filter(|point| point.block == parent).ok_or("Final review parent changed")?;
    let ready = final_reservation_ready(selected.daa_score, daa, |at| source.reference.check_parent_reservation(state, at))?;
    // Follow the same Original-bound consumption lookup as Final admission.
    // A GC2 container label alone does not identify the accepted attempt.
    source.reference.check_parent_unspent(state)?;
    if !ready {
        return wait_for_final(state, parent, source, close);
    }
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let work = resolve_final_work(&network.as_bytes(), state, source, close, original, disclosure)
        .map_err(|why| format!("invalid HEX64 Final disclosure: {why:?}"))?;
    if let Some(marker) = Qf1TerminalUpdate::fow1_final_marker(state, parent, daa, &work, params.palw_current_protocol_cut()) {
        return Ok(marker);
    }
    wait_for_final(state, parent, source, close)
}

// A merge can cross the EXEC or deferred award expiry in the template
// alone. Recheck the exact same reservation on the committed parent. This
// can only defer review, never authorize the late template or move a cutoff.
fn final_reservation_ready(
    parent_daa: u64, candidate_daa: u64, check: impl Fn(u64) -> Result<(), &'static str>,
) -> Result<bool, &'static str> {
    if candidate_daa < parent_daa {
        return Err("Final candidate predates its selected parent");
    }
    match check(candidate_daa) {
        Ok(()) => Ok(true),
        Err(_) if parent_daa < candidate_daa && check(parent_daa).is_ok() => Ok(false),
        Err(reason) => Err(reason),
    }
}

fn wait_for_final(
    state: &PalwChainStateV2, parent: Hash64, source: Moe2AwardSource<'_>, close: &kaspa_consensus_core::block::Block,
) -> Result<[u8; 64], Box<dyn std::error::Error>> {
    // The reservation can outlive the signed Final window. A Court hold
    // cannot move that window. Only the committed parent can end the wait.
    let claim = source.reference.claim;
    if state.qf1_has_post_final_contract(claim) && state.minimal_selected_work(claim)?.is_none() {
        let receipt = state.tb1_exec_close_receipt(source.reference.close).ok_or("missing Final EXEC receipt")?;
        let (_, registration, _) = ExecCloseCarrier::read_accepted_registration(close, &receipt, source.reference.slot)
            .map_err(|_| "invalid Final EXEC registration")?;
        let terms = registration.post_final.ok_or("missing signed Final window")?;
        let point = state.last_point().filter(|p| p.block == parent).ok_or("Final review parent changed")?;
        return Err(pending_final_error(point.daa_score, terms.last_final_daa));
    }
    Err(FinalNotReady.into())
}

fn pending_final_error(parent_daa: u64, last_final_daa: u64) -> Box<dyn std::error::Error> {
    if parent_daa > last_final_daa {
        "selected parent passed the signed Final deadline".into()
    } else {
        FinalNotReady.into()
    }
}

pub fn prepare(params: &Params, state: &PalwChainStateV2, path: &Path) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    prepare_at(params, state, path, None)
}

/// Online callers also pin the selected child that commits the supplied parent state.
pub fn prepare_at(params: &Params, state: &PalwChainStateV2, path: &Path, pinned_block: Option<Hash64>)
    -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    prepare_offline(params, state, path, pinned_block, None)
}

pub fn prepare_at_header(params: &Params, state: &PalwChainStateV2, path: &Path, header: &kaspa_rpc_core::RpcHeader)
    -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    prepare_offline(params, state, path, Some(header.hash), Some(InclusionClock::after(header.blue_score, header.daa_score)))
}

fn prepare_offline(
    params: &Params, state: &PalwChainStateV2, path: &Path, pinned_block: Option<Hash64>, clock: Option<InclusionClock>,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    // No online reviewer means no suspension. Preserve the synchronous API even
    // inside a runtime, and fail closed if an offline path ever starts waiting.
    use std::task::{Context, Poll, Waker};
    let mut preparation = Box::pin(prepare_with_tip(params, state, path, Request::load(path)?, pinned_block, clock, None, None, None, None, None));
    match preparation.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => Err("offline HEX64 preparation unexpectedly requires asynchronous work".into()),
    }
}

pub async fn fetch_authenticated_body(
    client: &kaspa_wrpc_client::KaspaRpcClient, hash: Hash64,
) -> Result<kaspa_consensus_core::block::Block, Box<dyn std::error::Error>> {
    use kaspa_rpc_core::api::rpc::RpcApi;
    let block = kaspa_consensus_core::block::Block::try_from(read_with_transport_retry(|| client.get_block(hash, true)).await?)?;
    kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, hash)
        .map_err(|e| format!("cannot authenticate the requested block {hash}: {e:?}"))?;
    Ok(block)
}

#[derive(Debug)]
pub struct CandidateTipChanged;
impl std::fmt::Display for CandidateTipChanged {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { out.write_str("selected tip changed during template review") }
}
impl std::error::Error for CandidateTipChanged {}

/// A merge can put the candidate beyond the G14 window while the
/// selected tip still permits a child at its own DAA.
#[derive(Debug)]
pub struct ApprovalClockWait;

impl std::fmt::Display for ApprovalClockWait {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("only the candidate has reached the G14 approval deadline")
    }
}
impl std::error::Error for ApprovalClockWait {}

pub fn check_approval_clock(
    tip_daa: Option<u64>, candidate_daa: u64, hard_end: u64, duty_deadline: u64,
) -> Result<u64, Box<dyn std::error::Error>> {
    let end = hard_end.min(duty_deadline);
    if tip_daa.is_some_and(|daa| daa > candidate_daa) {
        return Err("G14 candidate predates its selected tip".into());
    }
    if candidate_daa < end {
        return Ok(end);
    }
    if tip_daa.is_some_and(|daa| daa < end) {
        return Err(ApprovalClockWait.into());
    }
    Err("G14 approval outside the selected Court adjudication window".into())
}

/// A new winner can be reconsidered on the same certified EXEC. Never used
/// for a replay, an existing duty, an expired registration or a different vote.
#[derive(Debug)]
pub struct MiningTemporarilyPaused;
impl std::fmt::Display for MiningTemporarilyPaused {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("mining temporarily paused for this certified EXEC")
    }
}
impl std::error::Error for MiningTemporarilyPaused {}

/// Merge parents can push a template across PANEL close before the selected
/// tip rules out every child. Only the latter can expire the saved job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelClockWait {
    first_blue: u64,
    daa: u64,
}
impl std::fmt::Display for PanelClockWait {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("candidate reached PANEL close before the selected tip")
    }
}
impl std::error::Error for PanelClockWait {}

impl PanelClockWait {
    pub fn new(tip_blue: u64, (blue, daa): (u64, u64), close: u64) -> Option<Self> {
        let first_blue = tip_blue.checked_add(1)?;
        (first_blue < close && blue >= close).then_some(Self { first_blue, daa })
    }

    // Only the slot check uses the lower bound. Never admit a packet or
    // substitute an earlier DAA for any contract or funding check.
    fn check(self, window: std::ops::Range<u64>, slot: impl FnOnce(u64) -> Result<(), &'static str>,
        review: impl FnOnce(u64) -> Result<(), &'static str>) -> Result<(), &'static str> {
        slot(self.first_blue)?;
        if !window.contains(&self.daa) { return Err("Original intake closed"); }
        review(self.daa)
    }

    pub fn review_winner(self, params: &Params, state: &PalwChainStateV2, registration: &ExecRegistration<'_>,
        reference: Moe2AwardReference, close_daa: u64, producer: impl FnOnce() -> Result<PalwBondKeyV2, &'static str>,
    ) -> Result<(), &'static str> {
        let ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, .. } = registration.profile else {
            return Err("winner requires a registered HEX64 decoder");
        };
        if !registration.ticket_qualified_panel || state.tb1_hex64_descriptor(reference.close, accepted) != Some(descriptor) {
            return Err("registration differs from the certified winner descriptor");
        }
        self.check(registration.open_daa..registration.deadline_exclusive_daa,
            |blue| Qf1OriginalAdmission::check_certified_slot_open(state, reference.close, reference.slot, blue),
            |daa| {
                check_winner_funding(reference, state, daa, registration, close_daa)?;
                let key = producer()?;
                if paused_winner(params, state, registration, reference.close, daa, || Ok(key))? { return Ok(()); }
                check_winner_horizons(registration, daa)?;
                let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
                    return Err("winner mining requires native state rules");
                };
                check_winner_intake_authority(state, &bundle.state, params.palw_current_protocol_cut(), daa,
                    (registration.class_id, accepted, descriptor), key)
            })
    }
}

fn paused_window(winner: bool, window: std::ops::Range<u64>, daa: u64, paused: impl FnOnce() -> bool) -> bool {
    winner && window.contains(&daa) && paused()
}

/// Check whether a stopped winner may wait, never whether it may submit.
/// The caller authenticates the slot and funding on the same selected state.
pub fn paused_winner(
    params: &Params, state: &PalwChainStateV2, registration: &ExecRegistration<'_>, close: Hash64, daa: u64,
    producer: impl FnOnce() -> Result<PalwBondKeyV2, &'static str>,
) -> Result<bool, &'static str> {
    let ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, .. } = registration.profile else {
        return Ok(false);
    };
    if !paused_window(registration.ticket_qualified_panel, registration.open_daa..registration.deadline_exclusive_daa, daa, || {
        state.tb1_hex64_descriptor(close, accepted) == Some(descriptor)
            && state.model_mining_temporarily_paused_at_cut(registration.class_id, registration.model_root,
                accepted, descriptor, daa, params.palw_current_protocol_cut())
    }) {
        return Ok(false);
    }
    check_winner_horizons(registration, daa)?;
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err("winner mining requires native state rules");
    };
    let key = producer()?;
    if !state.bond(&key).is_some_and(|bond| bonded_beneficiary(&key, bond.payout_payload) == registration.beneficiary
        && kaspa_consensus_core::palw_state_v2::palw_bond_may_take_work_v2(bond, bundle.state.min_collateral_sompi())) {
        return Err("paused winner producer cannot take this work");
    }
    Ok(true)
}

fn original_signing_bond<'a>(
    state: &'a PalwChainStateV2, registration: &ExecRegistration<'_>, key: PalwBondKeyV2,
    owner: &ml_dsa_87::MLDSA87KeyPair, producer: &ml_dsa_87::MLDSA87KeyPair,
) -> Result<&'a kaspa_consensus_core::palw_state_v2::PalwBondStateV2, &'static str> {
    let bond = state.bond(&key).ok_or("missing producer bond")?;
    if owner.verification_key.as_slice() != registration.owner
        || producer.verification_key.as_slice() != bond.pubkey.as_slice()
        || bonded_beneficiary(&key, bond.payout_payload) != registration.beneficiary
    {
        return Err("Original signing authority differs");
    }
    Ok(bond)
}

fn check_candidate_sink(expected: Hash64, observed: Hash64) -> Result<(), Box<dyn std::error::Error>> {
    if observed != expected { return Err(CandidateTipChanged.into()); }
    Ok(())
}

/// wRPC carries this local template preparation fault as server text.
/// Never classify capacity, unreadable storage or submission errors as retries.
pub fn claim_template_retry_ms(reason: &kaspa_rpc_core::error::RpcError, attempt: usize) -> Option<u64> {
    use kaspa_consensus_core::{errors::block::RuleError, palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1};
    let kaspa_rpc_core::error::RpcError::RpcSubsystem(message) = reason else { return None };
    if message != &RuleError::LocalNativeStateContextUnavailable(PalwSourceBootstrapContextFaultV1::HistoryUnavailable).to_string() {
        return None;
    }
    [50, 100, 200].get(attempt).copied()
}

pub async fn candidate_clock(
    client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, header: &kaspa_rpc_core::RpcHeader, fee: &Funding,
) -> Result<(u64, u64), Box<dyn std::error::Error>> {
    reviewed_candidate_clock(client, params, header, fee, false).await
}

async fn reviewed_candidate_clock(
    client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, header: &kaspa_rpc_core::RpcHeader, fee: &Funding,
    claim_group: bool,
) -> Result<(u64, u64), Box<dyn std::error::Error>> {
    let block = reviewed_candidate_block(client, params, header, fee, claim_group).await?;
    Ok((block.header.blue_score, block.header.daa_score))
}

pub(crate) async fn reviewed_candidate_block(
    client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, header: &kaspa_rpc_core::RpcHeader, fee: &Funding,
    claim_group: bool,
) -> Result<kaspa_consensus_core::block::Block, Box<dyn std::error::Error>> {
    use kaspa_rpc_core::api::rpc::RpcApi;
    let address = kaspa_txscript::extract_script_pub_key_address(&fee.output.script_public_key, params.prefix())?;
    let mut attempt = 0;
    let template = loop {
        match read_with_transport_retry(|| client.get_block_template(address.clone(), Vec::new())).await {
            Ok(template) => break template,
            Err(reason) if claim_group => {
                let Some(ms) = claim_template_retry_ms(&reason, attempt) else { return Err(reason.into()) };
                attempt += 1;
                tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                check_candidate_sink(header.hash, read_with_transport_retry(|| client.get_block_dag_info()).await?.sink)?;
            }
            Err(reason) => return Err(reason.into()),
        }
    };
    let block = kaspa_consensus_core::block::Block::try_from(template.block)?;
    check_candidate_sink(header.hash, read_with_transport_retry(|| client.get_block_dag_info()).await?.sink)?;
    if !template.is_synced || !block.header.direct_parents().contains(&header.hash)
        || block.header.blue_score <= header.blue_score || block.header.daa_score < header.daa_score
    {
        return Err("paid HEX64 preparation requires a synchronized candidate following the selected tip".into());
    }
    Ok(block)
}

async fn read_supplier_inputs(
    client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, state: &PalwChainStateV2,
    bond: PalwBondKeyV2, inputs: [TransactionOutpoint; 2], tip: Hash64,
) -> Result<[UtxoEntry; 2], Box<dyn std::error::Error>> {
    use kaspa_rpc_core::api::rpc::RpcApi;
    if inputs[0] == inputs[1] { return Err("supplier response inputs must be distinct".into()); }
    if read_with_transport_retry(|| client.get_block_dag_info()).await?.sink != tip { return Err(CandidateTipChanged.into()); }
    if inputs.iter().any(|&point| state.qf1_supplier_input_reserved(point)) {
        return Err("response funding is already assigned to a selected Claim".into());
    }
    if !state.minimal_supplier_pair_free(params, inputs)? {
        return Err("response inputs overlap a selected obligation or pending supplier payment".into());
    }
    let owner = state.bond(&bond).ok_or("missing material supplier bond")?;
    let payload = kaspa_hashes::blake2b_512_address_payload(&owner.pubkey);
    let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&payload.as_bytes());
    let address = kaspa_txscript::extract_script_pub_key_address(&script, params.prefix())?;
    let mut found = [None, None];
    let mut cursor = String::new();
    loop {
        let page = read_with_transport_retry(|| client.get_utxos_by_address_page(address.clone(), cursor.clone(), 128)).await?;
        for row in page.entries {
            let point = TransactionOutpoint::from(row.outpoint);
            if let Some(i) = inputs.iter().position(|input| *input == point)
                && found[i].replace(UtxoEntry::from(row.utxo_entry)).is_some() { return Err("duplicate indexed response input".into()); }
        }
        if found.iter().all(Option::is_some) || page.next_cursor.is_empty() { break; }
        if page.next_cursor == cursor { return Err("response input index cursor stalled".into()); }
        cursor = page.next_cursor;
    }
    if read_with_transport_retry(|| client.get_block_dag_info()).await?.sink != tip { return Err(CandidateTipChanged.into()); }
    let [Some(response), Some(reference)] = found else { return Err("both signed supplier inputs must be unspent".into()); };
    Ok([response, reference])
}

pub async fn check_submitted_supplier_inputs(
    client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, state: &PalwChainStateV2,
    (terms, funding, local): (kaspa_consensus_core::palw_tb1::material_supplier::SupplierTerms,
        kaspa_consensus_core::palw_tb1::material_supplier::SupplierFunding,
        kaspa_consensus_core::palw_tb1::winner_capacity::LocalEvidencePolicy), tip: Hash64,
) -> Result<(), Box<dyn std::error::Error>> {
    let entries = read_supplier_inputs(client, params, state, terms.bond, funding.inputs, tip).await?;
    if !funding.covers_registration(params, state, terms, local,
        |input| funding.inputs.iter().position(|outpoint| outpoint == input).map(|i| entries[i].clone())) {
        return Err("response inputs cannot fund all admitted material turns with protected change".into());
    }
    Ok(())
}

/// The selected header commits its parent's state, so its own Original may not
/// yet be visible in the authenticated slot index.
pub async fn prepare_online(
    client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, state: &PalwChainStateV2,
    path: &Path, header: &kaspa_rpc_core::RpcHeader,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let bytes = read(path, 64 << 10)?;
    prepare_online_bytes(client,params,state,path,header,&bytes).await
}

/// Inspect both fallback UTXOs on the same local request bytes used below.
pub fn direct_fallback_fees(bytes: &[u8]) -> Result<Option<[Funding;2]>, Box<dyn std::error::Error>> {
    let request:serde_json::Value=serde_json::from_slice(bytes)?;
    if request["operation"]["stage"]!="material_request" || request["operation"]["direct"].is_null(){return Ok(None);}
    let Operation::MaterialRequest { fees,.. }=serde_json::from_slice::<Request>(bytes)?.operation else {
        return Err("invalid direct acquisition".into());
    };
    Ok(Some(fees))
}

pub async fn prepare_online_bytes(
    client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, state: &PalwChainStateV2,
    path: &Path, header: &kaspa_rpc_core::RpcHeader, bytes:&[u8],
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    if bytes.len()>64<<10 { return Err("oversized local HEX64 request".into()); }
    if serde_json::from_slice::<serde_json::Value>(bytes)?.get("court_reporter").is_some() {
        return court_reporter::prepare(client, params, state, header.hash, &bytes).await;
    }
    prepare_online_request(client, params, state, path, header, serde_json::from_slice(&bytes)?, None).await
}

/// The miner's local authorization selects a slot and funding. The selected close
/// is supplied by the worker only after matching the signed registration transaction.
#[derive(Clone)]
pub struct MinerAuthorization {
    request: Request,
    path: PathBuf,
}

/// The same public grants consumed by the Mine operation. No signer is opened.
pub struct PublicMinerFunding<'a> {
    pub carriers: &'a [Funding; 3],
    pub publication: Option<&'a Funding>,
    pub replies: Option<[TransactionOutpoint; 2]>,
    pub reply_ceiling: u64,
}

impl MinerAuthorization {
    pub fn public_funding(&self) -> Result<PublicMinerFunding<'_>, &'static str> {
        let Operation::Mine { supplier, fees, .. } = &self.request.operation else {
            return Err("expected miner authorization");
        };
        let offer = supplier.as_ref();
        Ok(PublicMinerFunding {
            carriers: fees,
            publication: offer.map(|s| &s.publication_fee),
            replies: offer.map(|s| s.response_inputs),
            reply_ceiling: offer.map_or(0, |s| s.maximum_total_fee),
        })
    }

    pub fn load(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        Self::from_bytes(path, &read(path, 64 << 10)?)
    }

    pub fn from_bytes(path: &Path, bytes: &[u8]) -> Result<Self, Box<dyn std::error::Error>> {
        let request: Request = serde_json::from_slice(bytes)?;
        if !matches!(&request.close_block, SourceBody::Discover) {
            return Err("followed miner request must leave close_block to selected registration discovery".into());
        }
        if !matches!(&request.operation, Operation::Mine { .. }) {
            return Err("following a registration requires a mine authorization".into());
        }
        Ok(Self { request, path: path.to_owned() })
    }

    pub fn job_opening(&self) -> Result<JobOpening, Box<dyn std::error::Error>> {
        self.request.job_opening()
    }

    pub fn inspect_funding(&self, registration_owner: Hash64, spent: &mut std::collections::HashSet<TransactionOutpoint>)
        -> Result<Hash64, Box<dyn std::error::Error>> {
        let Operation::Mine { owner_seed, producer_seed, producer_bond, supplier, fees } = &self.request.operation else {
            return Err("expected miner authorization".into());
        };
        let owner = ml_dsa_87::generate_key_pair(seed(owner_seed)?);
        if actor_id(&owner.verification_key) != registration_owner { return Err("registration and miner authorize different owners".into()); }
        let producer = ml_dsa_87::generate_key_pair(seed(producer_seed)?);
        for fee in fees { fee.inspect_payer(spent)?; }
        if let Some(offer) = supplier {
            if matches!(offer.lot, SupplierLot::Selected(_)) && *producer_bond == offer.bond {
                return Err("automatic supplier lot requires a distinct bond".into());
            }
            if matches!(offer.lot, SupplierLot::Fixed(0)) { return Err("zero supplier lot".into()); }
            seed(&offer.signer_seed)?;
            offer.publication_fee.inspect_payer(spent)?;
            for input in offer.response_inputs {
                if !spent.insert(input) { return Err("supplier response input overlaps initial fee authority".into()); }
            }
        }
        self.check_protected_bonds(spent)?;
        Ok(actor_id(&producer.verification_key))
    }

    pub fn protected_bonds(&self) -> Result<impl Iterator<Item = TransactionOutpoint>, Box<dyn std::error::Error>> {
        let Operation::Mine { producer_bond, supplier, .. } = &self.request.operation else { return Err("expected miner authorization".into()); };
        Ok(std::iter::once(*producer_bond).chain(supplier.as_ref().map(|s| s.bond)))
    }

    pub fn check_protected_bonds(&self, funds: &std::collections::HashSet<TransactionOutpoint>) -> Result<(), Box<dyn std::error::Error>> {
        let Operation::Mine { producer_bond, supplier, .. } = &self.request.operation else { return Err("expected miner authorization".into()); };
        if funds.contains(producer_bond) { return Err("producer bond used for carrier fees".into()); }
        if supplier.as_ref().is_some_and(|offer| funds.contains(&offer.bond)) { return Err("supplier bond used for carrier fees".into()); }
        Ok(())
    }

    pub fn archive_owner_seed(&self) -> Result<[u8; 32], Box<dyn std::error::Error>> {
        let Operation::Mine { owner_seed, .. } = &self.request.operation else {
            return Err("expected miner authorization".into());
        };
        seed(owner_seed)
    }

    pub fn slot(&self) -> u64 { self.request.slot }

    /// A paid EXEC close and its program/payee carriers precede the Original.
    /// None may consume an input the miner still needs when its ticket wins.
    pub fn check_registration_funding(
        &self, state: &PalwChainStateV2, registration_inputs: impl IntoIterator<Item = TransactionOutpoint>,
    ) -> Result<(), &'static str> {
        let Operation::Mine { producer_bond, fees, supplier, .. } = &self.request.operation else {
            return Err("expected miner authorization");
        };
        let supplier = supplier.as_ref();
        let later = fees.iter().map(|fee| fee.point)
            .chain(supplier.map(|offer| offer.publication_fee.point))
            .chain(supplier.into_iter().flat_map(|offer| offer.response_inputs));
        let mut used = std::collections::HashSet::new();
        for point in registration_inputs.into_iter().chain(later) {
            if !used.insert(point) {
                return Err("EXEC registration, Original and supplier response require distinct funding inputs");
            }
            if point == *producer_bond || supplier.is_some_and(|offer| point == offer.bond)
                || state.bond(&PalwBondKeyV2(point)).is_some() || state.qf1_supplier_input_reserved(point) {
                return Err("miner funding input is a bond or reserved for Court");
            }
        }
        Ok(())
    }

    pub fn check_supplier_sequence(&self, params: &Params, state: &PalwChainStateV2, daa: u64)
        -> Result<(), Box<dyn std::error::Error>> {
        if let Operation::Mine { supplier: Some(offer), producer_bond, .. } = &self.request.operation {
            if params.palw_bmr1_policy.is_some_and(|p| daa >= p.from_daa) {
                offer.reviewed_lot(state, PalwBondKeyV2(*producer_bond))?;
            } else if matches!(offer.lot, SupplierLot::Selected(_)) {
                return Err("automatic supplier lot requires active BMR1".into());
            }
        }
        Ok(())
    }

    pub fn check_proposed_slot(&self, params: &Params, state: &PalwChainStateV2, close: &ExecCloseCarrier<'_>)
        -> Result<(), Box<dyn std::error::Error>> {
        let (bytes, registration) = close.proposed_registration(self.slot()).map_err(|e| format!("invalid proposed miner slot: {e:?}"))?;
        self.check_slot_terms(params, state, bytes, registration).map(|_| ())
    }

    /// Match the owner's planned slot and price the future Original before
    /// reserving a signature. The actual carrier is still checked on submission.
    pub fn check_unsigned_slot(&self, params: &Params, state: &PalwChainStateV2, context: &[u8])
        -> Result<(Hash64, Hash64, PalwBondKeyV2), Box<dyn std::error::Error>> {
        let row = ExecRegistration::inspect_context(context).map_err(|e| format!("invalid unsigned miner slot: {e:?}"))?;
        self.check_slot_terms(params, state, context.len(), row)
    }

    fn check_slot_terms(&self, params: &Params, state: &PalwChainStateV2, bytes: usize, registration: ExecRegistration<'_>)
        -> Result<(Hash64, Hash64, PalwBondKeyV2), Box<dyn std::error::Error>> {
        let (owner, producer, bond_key) = self.mining_actors(state)?;
        let bond = state.bond(&bond_key).ok_or("missing Original producer bond")?;
        if owner != actor_id(&ml_dsa_87::MLDSA87VerificationKey::new(*registration.owner))
            || registration.beneficiary != bonded_beneficiary(&bond_key, bond.payout_payload) {
            return Err("proposed registration differs from authorized miner owner or producer beneficiary".into());
        }
        self.check_original_mass(params, bytes, registration.gc2_terms.map(|_| registration.job_tokens))?;
        Ok((owner, producer, bond_key))
    }

    /// Price the miner's single-input, single-change Original carriers before paying for registration.
    fn check_original_mass(&self, params: &Params, context_bytes: usize, gc2_tokens: Option<u32>) -> Result<(), &'static str> {
        use kaspa_consensus_core::mass::{UtxoCell, calc_storage_mass};
        let Operation::Mine { fees, supplier, .. } = &self.request.operation else { return Err("expected miner authorization"); };
        let masses = match gc2_tokens {
            Some(tokens) => kaspa_consensus_core::palw_tb1::winner_capacity::miner_original_carrier_masses_gc2(params, context_bytes, tokens, supplier.is_some())?,
            None => kaspa_consensus_core::palw_tb1::winner_capacity::miner_original_carrier_masses(params, context_bytes, supplier.is_some())?,
        };
        let mut totals = [0u64; 3];
        for (funding, mass) in fees.iter().chain(supplier.iter().map(|offer| &offer.publication_fee)).zip(masses) {
            if kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&funding.output.script_public_key).is_none() {
                return Err("Original carrier requires ML-DSA-87 payer change");
            }
            let fee = kaspa_pq_validator_core::relay_fee_for_compute_mass(mass.compute_mass);
            if fee > funding.fee_cap { return Err("Original carrier fee exceeds its initial authorization"); }
            let input = kaspa_consensus_core::tx::TransactionOutput::new(funding.output.value, funding.output.script_public_key.clone());
            let mut change = input.clone();
            change.value = input.value.checked_sub(fee).filter(|value| *value > 0).ok_or("Original fee leaves no change")?;
            let storage = calc_storage_mass(false, [UtxoCell::from(&input)].into_iter(), [UtxoCell::from(&change)].into_iter(),
                params.storage_mass_parameter).ok_or("Original storage Mass unavailable")?;
            if storage > kaspa_consensus_core::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS {
                return Err("Original carrier exceeds standard storage Mass");
            }
            for (sum, axis) in totals.iter_mut().zip([mass.compute_mass, mass.transient_mass, storage]) {
                *sum = sum.checked_add(axis).ok_or("Original group Mass overflow")?;
                if *sum > params.max_block_mass { return Err("Original group exceeds native block Mass"); }
            }
        }
        Ok(())
    }

    pub fn mining_actors(&self, state: &PalwChainStateV2) -> Result<(Hash64, Hash64, PalwBondKeyV2), Box<dyn std::error::Error>> {
        let Operation::Mine { owner_seed, producer_seed, producer_bond, .. } = &self.request.operation else {
            return Err("expected miner authorization".into());
        };
        let owner = ml_dsa_87::generate_key_pair(seed(owner_seed)?);
        let producer = ml_dsa_87::generate_key_pair(seed(producer_seed)?);
        let bond = PalwBondKeyV2(*producer_bond);
        if state.bond(&bond).is_none_or(|row| row.pubkey.as_slice() != producer.verification_key.as_slice()) {
            return Err("Original producer differs from its selected bond".into());
        }
        Ok((actor_id(&owner.verification_key), actor_id(&producer.verification_key), bond))
    }
}

pub async fn mine_selected_registration(
    client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, state: &PalwChainStateV2,
    authorization: MinerAuthorization, header: &kaspa_rpc_core::RpcHeader, close: kaspa_consensus_core::block::Block,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    mine_selected_registration_timed(client, params, state, authorization, header, close, None).await
}

pub async fn mine_selected_registration_timed(
    client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, state: &PalwChainStateV2,
    authorization: MinerAuthorization, header: &kaspa_rpc_core::RpcHeader, close: kaspa_consensus_core::block::Block,
    timing: Option<&mut worker_timing::WorkerTiming>,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let MinerAuthorization { mut request, path } = authorization;
    request.close_block = SourceBody::Loaded(Box::new(close));
    prepare_online_request(client, params, state, &path, header, request, timing).await
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceAuthority {
    pub directory: PathBuf,
    pub max_requests: u16,
    /// New local grants bind the source producer's own RPC. Older grants
    /// may watch another node and have no producer readiness information.
    #[serde(default)]
    pub expected_producer_peer: Option<String>,
    /// Shared by all reservations in the same isolated genesis and directory.
    #[serde(default)]
    pub session_max_requests: Option<u16>,
}

#[derive(Debug)]
struct ProducerSyncPending;
impl std::fmt::Display for ProducerSyncPending {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { out.write_str("source producer is not synchronized") }
}
impl std::error::Error for ProducerSyncPending {}

#[derive(Debug)]
struct AwardExportPending;
impl std::fmt::Display for AwardExportPending {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("MOE3 export awaits reward and settled-anchor maturity")
    }
}
impl std::error::Error for AwardExportPending {}

impl SourceAuthority {
    pub fn temporarily_unavailable(e: &(dyn std::error::Error + 'static)) -> bool {
        e.is::<ProducerSyncPending>() || e.is::<AwardExportPending>() || e.downcast_ref::<kaspa_rpc_core::error::RpcError>()
            .is_some_and(kaspa_wrpc_client::error::rpc_error_is_transient_transport)
    }


    /// Both pre-sign and each submission attempt must still use the approved
    /// producer. An already funded award does not need another BASE draw.
    pub async fn verify_producer(
        client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, expected: &str, tip: Hash64,
    ) -> Result<kaspa_rpc_core::GetPalwNodeStatusResponse, Box<dyn std::error::Error>> {
        use kaspa_rpc_core::api::rpc::RpcApi;
        let status = read_with_transport_retry(|| client.get_palw_node_status()).await?;
        let info = read_with_transport_retry(|| client.get_info()).await?;
        Self::check_producer(params, &status, expected, &info.p2p_id, info.is_synced)?;
        // A failed final read must restart the complete identity check.
        let sink = client.get_block_dag_info().await?.sink;
        check_candidate_sink(tip, sink)?;
        Ok(status)
    }

    pub fn check_producer(
        params: &Params, status: &kaspa_rpc_core::GetPalwNodeStatusResponse, expected: &str, peer: &str, synced: bool,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if expected.trim().is_empty() || expected != peer {
            return Err("source producer peer changed".into());
        }
        if status.genesis_hash != params.genesis.hash.to_string()
            || status.consensus_params_id != params.consensus_params_id().to_string()
            || status.consensus_schedule_id != params.consensus_schedule_id().to_string()
        {
            return Err("source producer profile changed".into());
        }
        if !synced { return Err(ProducerSyncPending.into()); }
        Ok(())
    }
}

/// Initial role authority fixes local keys, fees and slot. Both block identities
/// are resolved from the authorized assignment at each selected state.
pub struct AssignmentClaimAuthorization {
    bytes: Vec<u8>,
    path: PathBuf,
    pub slot: u64,
    pub actor: Option<Hash64>,
    pub award: bool,
    pub source_authority: Option<SourceAuthority>,
}

impl AssignmentClaimAuthorization {
    pub fn load(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let bytes = read(path, 64 << 10)?;
        let request: Request = serde_json::from_slice(&bytes)?;
        let award = matches!(&request.operation, Operation::Award { .. });
        let mut source_authority = None;
        let actor = match &request.operation {
            Operation::Replay { original_block: SourceBody::Discover, panel_seed, .. } => {
                let panel = ml_dsa_87::generate_key_pair(seed(panel_seed)?);
                Some(actor_id(&panel.verification_key))
            }
            Operation::Final { original_block: SourceBody::Discover, .. } => None,
            Operation::Award { original_block: SourceBody::Discover, source_block: None, source_authority: authority, .. } => {
                if authority.as_ref().is_some_and(|a| a.max_requests == 0 || a.session_max_requests == Some(0)) { return Err("empty source request allowance".into()); }
                if authority.as_ref().and_then(|a| a.expected_producer_peer.as_ref()).is_some_and(|id| id.trim().is_empty()) {
                    return Err("empty source producer peer".into());
                }
                source_authority = authority.clone();
                None
            }
            _ => return Err("expected replay, Final or award authorization with discovered blocks".into()),
        };
        if !matches!(&request.close_block, SourceBody::Discover) {
            return Err("assignment watcher discovers the certified EXEC close".into());
        }
        Ok(Self { bytes, path: path.to_owned(), slot: request.slot, actor, award, source_authority })
    }

    pub fn job_opening(&self) -> Result<JobOpening, Box<dyn std::error::Error>> {
        serde_json::from_slice::<Request>(&self.bytes)?.job_opening()
    }

    pub fn inspect_funding(&self) -> Result<Vec<TransactionOutpoint>, Box<dyn std::error::Error>> {
        let request: Request = serde_json::from_slice(&self.bytes)?;
        let mut spent = std::collections::HashSet::new();
        match request.operation {
            Operation::Replay { fees, responsibility, .. } => {
                for fee in fees { fee.inspect_payer(&mut spent)?; }
                if let Some(consent) = responsibility {
                    seed(&consent.owner_seed)?;
                    consent.fee.inspect_payer(&mut spent)?;
                    if spent.contains(&consent.bond) { return Err("G14 bond used for carrier fees".into()); }
                }
            }
            Operation::Final { fees, .. } | Operation::Award { fees, .. } => {
                for fee in fees { fee.inspect_payer(&mut spent)?; }
            }
            _ => return Err("unexpected assignment authority".into()),
        }
        let mut points: Vec<_> = spent.into_iter().collect();
        points.sort_by_key(|p| (p.transaction_id, p.index));
        Ok(points)
    }

    /// Reconstruct the same opening used for signing without acquiring a fee
    /// input, opening a signer or reserving a producer request.
    pub fn award_disclosure(&self) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        if !self.award { return Err("expected an award authorization".into()); }
        let (_, ids) = serde_json::from_slice::<Request>(&self.bytes)?.open_tokens()?;
        Ok(ids.into_iter().flat_map(u32::to_le_bytes).collect())
    }

    pub fn retained_court_handoff(&self, claim: Hash64, original: Hash64, duty: &[u8; 64])
        -> Result<Option<CourtHandoff>, Box<dyn std::error::Error>> {
        use std::{io::ErrorKind, os::unix::fs::OpenOptionsExt};
        let request: Request = serde_json::from_slice(&self.bytes)?;
        let Operation::Replay { panel_seed, history_filing_directory: Some(root), .. } = request.operation else { return Ok(None) };
        let key = panel_seed.canonicalize()?;
        let decision = key.parent().ok_or("missing signer directory")?.join(format!("g14-decision-{}", hex(duty)));
        let open = |path| File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path);
        let file = match open(decision) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        if !file.metadata()?.is_file() { return Err("invalid G14 signer decision file".into()); }
        let mut result = Vec::new();
        file.take(9).read_to_end(&mut result)?;
        if result != b"mismatch" { return Ok(None); }
        let directory = root.join(claim.to_string());
        for (terminal_request, name) in [(false, format!("history-{original}.filing")), (true, format!("terminal-{original}.request"))] {
            let path = directory.join(name);
            let file = match open(path.clone()) {
                Ok(file) => file,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            let meta = file.metadata()?;
            if !meta.is_file() || terminal_request != (meta.len() == 0) { return Err("invalid retained G14 Court handoff".into()); }
            return Ok(Some(CourtHandoff { claim, original, terminal_request, path }));
        }
        Ok(None)
    }

    pub async fn prepare(&self, client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params,
        state: &PalwChainStateV2, header: &kaspa_rpc_core::RpcHeader, close: Hash64, original: Hash64,
    ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        self.prepare_timed(client, params, state, header, close, original, None).await
    }

    pub async fn prepare_timed(&self, client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params,
        state: &PalwChainStateV2, header: &kaspa_rpc_core::RpcHeader, close: Hash64, original: Hash64,
        timing: Option<&mut worker_timing::WorkerTiming>,
    ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        let mut request: Request = serde_json::from_slice(&self.bytes)?;
        match &mut request.operation {
            Operation::Replay { original_block, .. } | Operation::Final { original_block, .. } | Operation::Award { original_block, .. } =>
                *original_block = SourceBody::Selected { block_hash: original },
            _ => return Err("unexpected assignment operation".into()),
        }
        request.close_block = SourceBody::Selected { block_hash: close };
        prepare_online_request(client, params, state, &self.path, header, request, timing).await
    }
}

async fn prepare_online_request(
    client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, state: &PalwChainStateV2,
    path: &Path, header: &kaspa_rpc_core::RpcHeader, mut request: Request,
    timing: Option<&mut worker_timing::WorkerTiming>,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    request.online = true;
    if let Operation::MaterialRequest { claim, original_block, .. }
        | Operation::ObserveOriginal { claim, original_block, .. } = &mut request.operation
        && matches!(original_block, SourceBody::Discover)
    {
        let (block_hash, _) = state.qf1_original_receipt(*claim).ok_or("missing selected Original")?;
        *original_block = SourceBody::Selected { block_hash };
    }
    match &mut request.operation {
        Operation::ObserveOriginal { original_block, .. } | Operation::MaterialRequest { original_block, .. } | Operation::Replay { original_block, .. } | Operation::Challenge { original_block, .. }
        | Operation::Final { original_block, .. } => {
            // Both bodies are bound to this selected snapshot. Limit concurrency
            // to these two reads and preserve close-first validation errors.
            let (close, original) = tokio::join!(
                request.close_block.resolve_online(client, state),
                original_block.resolve_online(client, state),
            );
            close?;
            original?;
        }
        _ => request.close_block.resolve_online(client, state).await?,
    }
    if let Operation::Mine { supplier: Some(offer), .. } | Operation::Original { supplier: Some(offer), .. } = &mut request.operation {
        let close = request.close_block.open(state)?;
        let receipt = state.tb1_exec_close_receipt(close.hash()).ok_or("missing selected EXEC close")?;
        let (_, registration, _) = ExecCloseCarrier::read_accepted_registration(&close, &receipt, request.slot)
            .map_err(|_| "invalid certified supplier slot")?;
        if registration.local_evidence_policy.is_some() {
            offer.response_utxos = Some(read_supplier_inputs(client, params, state, PalwBondKeyV2(offer.bond),
                offer.response_inputs, header.hash).await?);
        }
        request.close_block = SourceBody::Loaded(Box::new(close));
    }
    if let Operation::Award { original_block, .. } = &mut request.operation {
        original_block.resolve_online(client, state).await?;
    }
    let tip_body = if matches!(&request.operation, Operation::Mine { .. } | Operation::Original { .. }
        | Operation::Award { source_block: None, .. }) {
        Some(fetch_authenticated_body(client, header.hash).await?)
    } else {
        None
    };
    let template_fee = match &request.operation {
        Operation::Mine { fees, .. } | Operation::Original { fees, .. } | Operation::Final { fees, .. }
        | Operation::Award { fees, .. } => Some(&fees[0]),
        Operation::MaterialRequest { fees, .. } | Operation::Replay { fees, .. }
        | Operation::Challenge { fees, .. } | Operation::MaterialReply { fees, .. } => Some(&fees[0]),
        _ => None,
    };
    let clock = if let Some(fee) = template_fee {
        let claim_group = matches!(&request.operation, Operation::Replay { .. } | Operation::Final { .. } | Operation::Award { .. });
        let (blue, daa) = reviewed_candidate_clock(client, params, header, fee, claim_group).await?;
        InclusionClock { earliest_blue: Some(blue), daa }
    } else {
        InclusionClock::after(header.blue_score, header.daa_score)
    };
    let mut panel_wait = None;
    let gc2_proposal = if matches!(&request.operation, Operation::Mine { .. } | Operation::Original { .. }) {
        let close = request.close_block.clone().open(state)?;
        let receipt = state.tb1_exec_close_receipt(close.hash()).ok_or("missing selected EXEC close")?;
        let (_, registration, _) = ExecCloseCarrier::read_accepted_registration(&close, &receipt, request.slot)
            .map_err(|_| "invalid selected EXEC registration")?;
        let selected = original_window::selected_epoch(state, receipt.preparation)?;
        // No inference, signatures or proposal for a late candidate. The
        // follower rechecks the selected slot and clock without a fresh draw.
        if matches!(&request.operation, Operation::Mine { .. }) && registration.ticket_qualified_panel
            && original_window::FinalClockWait::needed(header.daa_score, clock.daa, registration.post_final.map(|terms| terms.last_final_daa))
        {
            if !selected {
                Qf1OriginalAdmission::check_certified_slot_open(state, close.hash(), request.slot, header.blue_score.saturating_add(1))?;
            } else if state.qf1_original_for_slot(close.hash(), request.slot)?.is_some() {
                return Err("Original slot already consumed".into());
            }
            return Err(original_window::FinalClockWait.into());
        }
        // Check before requesting a GC2 proposal, which may already be
        // unavailable for this template. Never defer a consumed slot.
        if matches!(&request.operation, Operation::Mine { .. }) && registration.ticket_qualified_panel
            && !selected && let Some(blue) = clock.earliest_blue
            && blue > header.blue_score.saturating_add(1)
            && let Some(point) = state.last_point()
            && let Some(pair) = state.tb1_prepared_mining_pair(receipt.preparation, point.block)?
        {
            panel_wait = PanelClockWait::new(header.blue_score, (blue, clock.daa), pair.panel().close_blue_score);
        }
        // A stopped model has no new work to propose. The certified
        // intake below still distinguishes a reversible hold from a refusal.
        if panel_wait.is_none() && registration.gc2_terms.is_some()
            && state.model_mining_authorized_at_cut(registration.class_id, clock.daa, params.palw_current_protocol_cut())
        {
            use kaspa_rpc_core::api::rpc::RpcApi;
            let point = state.last_point().ok_or("missing pinned GC2 state point")?;
            let slot = Moe2ExecSlot { registration: registration.key, slot: request.slot, close: close.hash(),
                close_daa: close.header.daa_score, quote: registration.quote.ok_or("missing GC2 quote")? };
            let key = format!("{}/{}/{}/{}/{}", header.hash, point.block, close.hash(), request.slot, slot.reservation_key());
            let response = read_with_transport_retry(|| client.get_palw_fence_schedule(
                kaspa_rpc_core::GetPalwFenceScheduleRequest { view: "gc2-work-proposal-v1".into(), key: key.clone() },
            )).await?;
            if !response.available || !response.found || response.view_json.len() > 16 * 1024 {
                return Err("bounded GC2 work proposal is unavailable".into());
            }
            let proposal: kaspa_consensus_core::palw_gc2::runtime::WorkProposalV1 = serde_json::from_str(&response.view_json)?;
            proposal.check_selected(params, state, header.hash, &close, &registration, request.slot, slot.reservation_key())
                .map_err(|e| format!("GC2 work proposal differs from pinned request: {e:?}"))?;
            Some(proposal)
        } else { None }
    } else { None };
    Box::pin(prepare_with_tip(params, state, path, request, Some(header.hash), Some(clock), tip_body.as_ref(),
        gc2_proposal.as_ref(), Some((client, header)), panel_wait, timing)).await
}

pub fn gc2_tip_mentions_slot(tip: &kaspa_consensus_core::block::Block, close: Hash64, slot: u64) -> bool {
    Moe2AwardSource::from_transactions(tip.transactions.iter()).is_ok_and(|source|
        source.reference.close == close && source.reference.slot == slot
            && Qf1OriginalCarrier::from_block(tip).is_ok_and(|original| original.gc2.is_some()))
}

struct InclusionClock {
    earliest_blue: Option<u64>,
    daa: u64,
}

impl InclusionClock {
    // Offline callers have only a parent. Blue advances by at least one,
    // while a child may have the same DAA score.
    fn after(parent_blue: u64, parent_daa: u64) -> Self {
        Self { earliest_blue: parent_blue.checked_add(1), daa: parent_daa }
    }

    fn check_inference_clock(&self, reviewed: Result<(u64, u64), Box<dyn std::error::Error>>)
        -> Result<(), Box<dyn std::error::Error>> {
        let (blue, daa) = reviewed?;
        if (Some(blue), daa) != (self.earliest_blue, self.daa) {
            return Err(CandidateTipChanged.into());
        }
        Ok(())
    }
}

async fn prepare_with_tip(
    params: &Params, state: &PalwChainStateV2, path: &Path, request: Request, pinned_block: Option<Hash64>,
    clock: Option<InclusionClock>, tip_body: Option<&kaspa_consensus_core::block::Block>,
    gc2_proposal: Option<&kaspa_consensus_core::palw_gc2::runtime::WorkProposalV1>,
    online: Option<(&kaspa_wrpc_client::KaspaRpcClient, &kaspa_rpc_core::RpcHeader)>,
    panel_wait: Option<PanelClockWait>,
    mut timing: Option<&mut worker_timing::WorkerTiming>,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let point = state.last_point().ok_or("missing selected chain point")?;
    let chain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash)).as_bytes();
    let fees: &[Funding] = match &request.operation {
        Operation::MaterialRequestStatus { .. } | Operation::ObserveOriginal { .. } => &[],
        Operation::MaterialRequest { fees, .. } | Operation::MaterialReply { fees, .. }
        | Operation::Challenge { fees, .. } | Operation::Replay { fees, .. } => fees,
        Operation::Mine { fees, .. } | Operation::Original { fees, .. } | Operation::Final { fees, .. } | Operation::Award { fees, .. } => fees,
    };
    let reply_claim = match &request.operation { Operation::MaterialReply { claim, .. } => Some(*claim), _ => None };
    check_stage_inputs(state, fees, reply_claim)?;
    let close = request.close_block.open(state)?;
    // The selected header commits its parent state. A new Original can only
    // be included after the header itself, even if that parent still had time.
    let clock = clock.unwrap_or_else(|| InclusionClock::after(point.blue_score, point.daa_score));
    let intake_daa = clock.daa;
    let preparing_original = matches!(&request.operation, Operation::Mine { .. } | Operation::Original { .. });
    if preparing_original && panel_wait.is_none() {
        let earliest_blue = clock.earliest_blue.ok_or("no possible child blue score")?;
        let preparation = state.tb1_exec_close_receipt(close.hash()).ok_or("missing Original preparation")?.preparation;
        if original_window::selected_epoch(state, preparation)? {
            let (client, tip) = online.ok_or("selected Original needs the live reservation clock")?;
            let review = original_window::review(client, state, tip, close.hash(), request.slot, Some((earliest_blue, intake_daa))).await?;
            if !review.due { return Err(MiningTemporarilyPaused.into()); }
        } else {
            Qf1OriginalAdmission::check_certified_slot_open(state, close.hash(), request.slot, earliest_blue)?;
        }
    }
    // Public Court operations consume an already authenticated Original.
    // A native close has its own receipt and certificate, never a TB1 seed.
    let court_operation = matches!(&request.operation, Operation::ObserveOriginal { .. } | Operation::MaterialRequest { .. }
        | Operation::MaterialRequestStatus { .. } | Operation::MaterialReply { .. } | Operation::Challenge { .. });
    let (context, registration, cert) = if court_operation && state.fast_exec_close(close.hash())?.is_some() {
        state.fast_exec_certificate(close.hash())?.ok_or("missing native EXEC certificate")?;
        let (context, registration, _) = state.execution_registration(&close, request.slot)?;
        if registration.gc2_terms.is_none() || registration.fast_final.is_none() {
            return Err("native Court source lacks the original signed Fast GC2 terms".into());
        }
        (context, registration, None)
    } else {
        let (receipt, cert) = state.read_certified_exec(point.block, close.hash())?;
        let (context, registration, _) = ExecCloseCarrier::read_accepted_registration(&close, &receipt, request.slot)
            .map_err(|_| "invalid certified EXEC slot")?;
        (context, registration, Some(cert))
    };
    let ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, accepted, source } = registration.profile else {
        return Err("slot has no registered HEX64 job".into());
    };
    if state.tb1_hex64_descriptor(close.hash(), accepted) != Some(descriptor) {
        return Err("registration differs from the certified descriptor".into());
    }
    if preparing_original {
        // Both direct requests and assignment followers pass here. An
        // offline close file cannot attest to the next selected child's fees.
        let (client, tip) = online.ok_or("new paid HEX64 inference requires live selected EXEC payment history")?;
        let payment = exec_payment::observe(client, params, state, &close, tip.hash).await?;
        match payment {
            exec_payment::Payment::Accepted => {}
            exec_payment::Payment::SelectionChanged => return Err(CandidateTipChanged.into()),
            hold => return Err(exec_payment::PaymentHold(hold).into()),
        }
    }
    let slot = Moe2ExecSlot {
        registration: registration.key,
        slot: request.slot,
        close: close.hash(),
        close_daa: close.header.daa_score,
        quote: registration.quote.ok_or("missing paid quote")?,
    };
    let gc2_profile = registration.gc2_terms.map(|terms| {
        let profile = params.isolated_gc2_profile_at(registration.open_daa).ok_or("missing original GC2 profile")?;
        terms.check_profile(profile, &registration).map_err(|_| "signed GC2 profile differs")?;
        Ok::<_, Box<dyn std::error::Error>>(profile)
    }).transpose()?;
    let gc2_selected_original = if gc2_profile.is_some() && !preparing_original {
        Some(match &request.operation {
            Operation::ObserveOriginal { original_block, .. } | Operation::MaterialRequest { original_block, .. } | Operation::Replay { original_block, .. } | Operation::Challenge { original_block, .. }
            | Operation::Final { original_block, .. } | Operation::Award { original_block, .. } => original_block.clone().open(state)?,
            Operation::MaterialRequestStatus { claim, .. } | Operation::MaterialReply { claim, .. } => {
                let (block, _) = state.qf1_original_receipt(*claim).ok_or("missing selected GC2 Original")?;
                SourceBody::Selected { block_hash: block }.open(state)?
            }
            _ => unreachable!("preparing Original was excluded"),
        })
    } else { None };
    let court = if preparing_original {
        if let Some(tip) = tip_body
            && (Qf1OriginalAdmission::tip_carries_slot(&chain, state, &close, request.slot, tip)
                || (gc2_profile.is_some() && gc2_tip_mentions_slot(tip, close.hash(), request.slot)))
        {
            return Err("selected tip already carries an Original for this EXEC slot; recheck its receipt on the next selected block".into());
        }
        if let Some(wait) = panel_wait {
            let Operation::Mine { producer_bond, owner_seed, producer_seed, .. } = &request.operation else {
                return Err("PANEL wait requires a certified mining request".into());
            };
            // Like a paused model, this is a reservation lookup only. No
            // proposed attempt, inference, signature or packet is produced.
            let reserved = Moe2AwardReference::for_slot(Hash64::default(), [0; 32], &slot);
            let key = PalwBondKeyV2(*producer_bond);
            wait.review_winner(params, state, &registration, reserved, close.header.daa_score, || Ok(key))?;
            let owner = ml_dsa_87::generate_key_pair(seed(owner_seed)?);
            let producer = ml_dsa_87::generate_key_pair(seed(producer_seed)?);
            original_signing_bond(state, &registration, key, &owner, &producer)?;
            return Err(wait.into());
        }
        if !(registration.open_daa..registration.deadline_exclusive_daa).contains(&intake_daa)
            || !state.model_mining_authorized_at_cut(registration.class_id, intake_daa, params.palw_current_protocol_cut())
            || if params.isolated_genesis_model(registration.class_id).is_some() {
                state.paid_model_input_at(params, registration.class_id, intake_daa)? != Some((accepted, descriptor))
            } else {
                !state.effective_admission_receipt_at_cut(registration.class_id, intake_daa, params.palw_current_protocol_cut())
                    .is_some_and(|(block, decision)| block == accepted && decision.yes && decision.proposal.descriptor == descriptor)
            }
        {
            if let Operation::Mine { producer_bond, .. } = &request.operation
                && online.is_some()
                && paused_winner(params, state, &registration, close.hash(), intake_daa, || Ok(PalwBondKeyV2(*producer_bond)))?
            {
                // No claim or attempt exists yet. The reservation is bound
                // by the certified slot alone. Never publish this lookup.
                let reserved = Moe2AwardReference::for_slot(Hash64::default(), [0; 32], &slot);
                check_winner_funding(reserved, state, intake_daa, &registration, close.header.daa_score)?;
                return Err(MiningTemporarilyPaused.into());
            }
            return Err("Original intake closed".into());
        }
        registration.court_policy.zip(check_winner_horizons(&registration, intake_daa)?)
    } else { None };
    let attempt = if gc2_profile.is_some() {
        if preparing_original {
            let proposal = gc2_proposal.ok_or("new GC2 work requires an online native proposal pinned to the selected context")?;
            let work = proposal.check_selected(params, state, pinned_block.ok_or("GC2 proposal requires a pinned header")?,
                &close, &registration, request.slot, slot.reservation_key()).map_err(|e| format!("GC2 proposal pins differ: {e:?}"))?;
            kaspa_consensus_core::palw_gc2::container_attempt_label(work.attempt_context_key(proposal.authenticated_exec)
                .map_err(|e| format!("GC2 full-width attempt cannot be derived: {e:?}"))?)
        } else {
            let original = gc2_selected_original.as_ref().ok_or("missing selected GC2 body")?;
            let source = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|_| "missing selected GC2 reference")?;
            let (wire, _, _, _) = authenticate_certified_original(&chain, state, source, &close, original)?;
            kaspa_consensus_core::palw_gc2::container_attempt_label(wire.gc2.ok_or("missing selected GC2 annex")?.binding.attempt)
        }
    } else {
        if gc2_proposal.is_some() { return Err("legacy registration cannot consume a GC2 proposal".into()); }
        attempt(context, &cert.as_ref().ok_or("legacy work requires a TB1 certificate")?.beacon_seed())?
    };
    if preparing_original {
        let funding = Moe2AwardReference::for_slot(Hash64::default(), attempt, &slot);
        if registration.ticket_qualified_panel {
            check_winner_funding(funding, state, intake_daa, &registration, close.header.daa_score)?;
            if gc2_profile.is_none() { winner_material_decoder(&close, descriptor, &registration, state, funding)?; }
        } else {
            funding.check_parent_reservation(state, intake_daa)?;
        }
    }
    let config = Config::new(params.clone());
    if let Operation::MaterialRequest { claim, original_block, openings, direct, public_dispute, fees: [a, b] } = request.operation {
        use kaspa_consensus_core::palw_tb1::panel_material::PublicOpening;
        if online.is_none() { return Err("paid public requests require a live inclusion clock".into()); }
        let original = match gc2_selected_original {
            Some(original) => original,
            None => original_block.open(state)?,
        };
        let source = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|e| e.reason())?;
        source.reference.check_execution_slot(claim, attempt, &slot)?;
        if !registration.ticket_qualified_panel || !state.qf1_panel_intake_slot_matches(close.hash(), request.slot, claim, original.hash()) {
            return Err("request is not bound to the selected winning Original".into());
        }
        if gc2_profile.is_none() { authenticate_certified_original(&chain, state, source, &close, &original)?; }
        let quote = |queries: &[PublicOpening]| misaka_palw_sdk::paid_court::retained_request(params, state, claim, &original, intake_daa, queries);
        let mut public = quote(&openings)?;
        let mut private = None;
        if let Some(options) = direct {
            if public_dispute { return Err("direct acquisition and an existing public dispute are separate operations".into()); }
            let src = court_direct::Source::selected_for_read(params,state,claim,&original,&close,&options)?;
            if let Some([packet,reference])=&public {
                // Deleting a missing coordinate may turn a compact range into
                // an explicit list. Price the longer shape before any I/O.
                let mut full = PublicOpening::encode_batch(claim,&openings).ok_or("invalid Court range")?;
                full[kaspa_consensus_core::palw_tb1::panel_material::PUBLIC_END_REQUEST_TAG.len()+64]=0x82;
                a.prepare_holder_payment(&config,if packet.len()>full.len(){packet.clone()}else{full})?;
                b.prepare_holder_payment(&config,reference.clone())?;
            }
            let isolated = params.net.to_string().starts_with("devnet");
            // Do not sign a fallback here. The native quote can contain only
            // the required parent or a serviceable prefix of a larger range.
            let (missing, local) = tokio::task::spawn_blocking(move || court_direct::fetch(src,options,openings,isolated)).await??;
            let (client,header) = online.ok_or("missing live Court clock")?;
            if missing.is_empty() {
                use kaspa_rpc_core::api::rpc::RpcApi;
                check_candidate_sink(header.hash,read_with_transport_retry(|| client.get_block_dag_info()).await?.sink)?;
                return Ok(serde_json::json!({"point":point.block,"claim":claim,"originalBlock":original.hash(),
                    "outcome":"direct_verified","direct":local,"transactions":[]}));
            }
            if reviewed_candidate_clock(client,params,header,&a,false).await?.1 != intake_daa {
                return Err(CandidateTipChanged.into());
            }
            public = quote(&missing)?;
            private = Some(local);
        } else if !public_dispute && params.palw_tb1_carriage.as_ref().is_some_and(|r|r.reserved_control())
            && state.fast_public_window(claim)?.is_some() {
            return Err("specify direct providers or identify an unresolved public dispute".into());
        }
        let [packet, reference] = public.ok_or("no eligible missing public coordinates at this inclusion clock")?;
        let funded = PublicOpening::read_retained_batch(claim, &packet).ok_or("invalid native public request quote")?;
        let positions: Vec<_> = funded.iter().map(|item| serde_json::json!({
            "tree":item.tree,"index":item.index,"tile":item.tile,"actor":item.key(claim),
        })).collect();
        let txs = [fund(&config, a, packet)?, fund(&config, b, reference)?];
        let mut result=serde_json::json!({"point":point.block,"claim":claim,"originalBlock":original.hash(),"reviewDaa":intake_daa,
            "fastCourtWindow":state.fast_court_window(claim)?,"fundedOpenings":positions,"transactions":txs});
        if let Some(local)=private { result["direct"]=local; }
        return Ok(result);
    }
    if let Operation::MaterialRequestStatus { claim, actor, .. } | Operation::MaterialReply { claim, actor, .. } = &request.operation {
        use kaspa_consensus_core::palw_tb1::panel_material::{MAX_TRACE_PATH_DEPTH, material_reply_marker, material_reply_max_bytes};
        let (claim, actor) = (*claim, *actor);
        let pending = state.qf1_pending_material_case_at(claim, actor, intake_daa)?;
        let (block, original_deadline) = state.qf1_original_receipt(claim).ok_or("missing selected Original")?;
        let reference = Moe2AwardReference::for_slot(claim, attempt, &slot);
        if !registration.ticket_qualified_panel || pending.as_ref().is_some_and(|case| case.attempt() != attempt)
            || !state.qf1_panel_intake_slot_matches(close.hash(), request.slot, claim, block)
        {
            return Err("material request differs from selected winner or EXEC slot".into());
        }
        if let Operation::MaterialRequestStatus { opening: Some(position), .. } = &request.operation {
            if position.wire_index().is_none() || position.key(claim) != actor {
                return Err("material status coordinates differ from request key".into());
            }
            if pending.is_none() {
                let reply = state.qf1_public_opening_reply_block(claim, *position);
                let retained = state.qf1_retained_opening(claim, *position);
                let evidence = if let Some((record, path)) = retained {
                    Some(serde_json::json!({"record":hex(record),"path":hex(path.as_ref())}))
                } else if let (Some(hash), Some((client, _))) = (reply, online) {
                    let body = fetch_authenticated_body(client, hash).await?;
                    let (record, path) = state.qf1_answered_public_opening(claim, &body, *position)
                        .ok_or("selected reply does not open the requested coordinate")?;
                    Some(serde_json::json!({"record":hex(record),"path":hex(path)}))
                } else { None };
                return Ok(serde_json::json!({"point":point.block,"claim":claim,"originalBlock":block,"actor":actor,
                    "reviewDaa":intake_daa,"pending":false,"requestRecorded":state.qf1_material_request_exists(claim,actor),
                    "replyBlock":reply,"opening":evidence,"supplierDefaultDecision":state.qf1_supplier_default_decision(claim,actor),
                    "fastCourtWindow":state.fast_court_window(claim)?}));
            }
        }
        let case = pending.ok_or("no live material request")?;
        let (trace_root, trace_count) = case.trace_commitment();
        let mut output = serde_json::json!({"point":point.block,"claim":claim,"originalBlock":block,"actor":actor,"request":case.request_block(),
            "descriptor":descriptor,"attempt":hex(&attempt),"traceRoot":trace_root,"traceCount":trace_count,
            "pending":true,"fastCourtWindow":state.fast_court_window(claim)?,
            "traceIndex":case.trace_index(),"deadline":original_deadline,"requestDeadline":case.deadline(),"reviewDaa":intake_daa});
        if let Some((first, through)) = state.qf1_material_request_turn(claim, actor) {
            let retry = state.qf1_material_retry_turn(claim, actor);
            let scheduled = retry.unwrap_or(first);
            let booked = state.qf1_reserved_material_turn_at(scheduled) == Some((claim, actor));
            let funded = state.qf1_current_supplier_reply_funding(claim).is_some();
            let status = if !funded {
                "supplier_pair_unavailable"
            } else if !booked || scheduled < intake_daa {
                "no_current_booking"
            } else if scheduled == intake_daa {
                "submit_reserved_reply"
            } else {
                "await_reserved_turn"
            };
            let empty = state.qf1_material_empty_block(claim, actor)
                .map(|(block, daa)| serde_json::json!({"block":block,"daa":daa}));
            output["supplierTurn"] = serde_json::json!({"originalDaa": first, "throughDaa": through,
                "retryDaa": retry, "status": status, "pairAuthorized": funded,
                "remainingFee":state.qf1_supplier_remaining_fee(claim), "observedEmptyTurn":empty});
        }
        if let Some((placements, counts, cycle)) = state.qf1_periodic_court_stages(claim)? {
            let stages = ["acquisition", "filing", "adjudication"].into_iter().zip(placements).zip(counts)
                .map(|((stage, [first, last, deadline]), markers)| serde_json::json!({
                    "stage": stage, "firstPhaseStartDaa": first, "lastOpportunityThroughDaa": last,
                    "deadlineDaa": deadline, "markers": markers,
                })).collect::<Vec<_>>();
            output["latestNoticeReservation"] = serde_json::json!({"cycleDaa": cycle, "stages": stages});
        }
        let Operation::MaterialReply { request_block, payload, fees: [a, b], .. } = request.operation else {
            return Ok(output);
        };
        if request_block != case.request_block() { return Err("selected material request changed".into()); }
        let payload = read(&payload, material_reply_max_bytes(MAX_TRACE_PATH_DEPTH))?;
        case.check_public_reply(claim, actor, Some(descriptor), &payload).ok_or("opening differs from requested position")?;
        let marker = material_reply_marker(claim, request_block, &payload);
        let transactions = if state.qf1_supplier_input_reserved(a.point) || state.qf1_supplier_input_reserved(b.point) {
            let funding = state.qf1_current_supplier_reply_funding(claim)
                .ok_or("supplier response lacks its reserved inputs or remaining signed fees")?;
            let sign = |input: Funding, packet, fee| -> Result<kaspa_rpc_core::RpcTransaction, Box<dyn std::error::Error>> {
                let key = ml_dsa_87::generate_key_pair(seed(&input.payer_seed)?);
                let entry = UtxoEntry::new(input.output.value, input.output.script_public_key, input.accepting_daa, false);
                let tx = kaspa_pq_validator_core::palw_carrier::fund_supplier_response(&config, &key, input.point,
                    &entry, packet, fee, input.fee_cap)?;
                Ok((&tx).into())
            };
            [sign(a, payload, funding.fees[0])?, sign(b, reference.encode().to_vec(), funding.fees[1])?]
        } else {
            [fund(&config, a, payload)?, fund(&config, b, reference.encode().to_vec())?]
        };
        output["marker"] = serde_json::json!(hex(&marker));
        output["transactions"] = serde_json::json!(transactions);
        return Ok(output);
    }
    if let Operation::Challenge { original_block, evidence, notice_panel_seed, fees: [a, b] } = request.operation {
        use kaspa_consensus_core::{
            palw_qf1::{hex64_terminal, hex64_tiles},
            palw_tb1::qf1_terminal_carrier::{Qf1TerminalCarrier, Qf1TerminalRelation},
        };
        let original = match gc2_selected_original {
            Some(original) => original,
            None => original_block.open(state)?,
        };
        let reference =
            Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|_| "missing Original reference")?.reference;
        reference.check_execution_slot(reference.claim, attempt, &slot)?;
        let (block, deadline) = state.qf1_original_receipt(reference.claim).ok_or("missing admitted Original")?;
        let fast = state.fast_court_window(reference.claim)?;
        let split = state.qf1_split_open(reference.claim);
        let filing_end = if fast.is_some() { None } else if split {
            state.qf1_hard_end(reference.claim)
        } else { state.qf1_filing_end(reference.claim) };
        let open = if split { state.qf1_hard_open_at(reference.claim, intake_daa) }
            else { state.qf1_filing_open_at(reference.claim, intake_daa) };
        if block != original.hash() || intake_daa < registration.open_daa || !open
            || state.qf1_court_outcome(reference.claim) == Some(kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::Refuted) {
            return Err("challenge outside admitted Original or window".into());
        }
        let body = Qf1OriginalCarrier::from_block(&original).map_err(|_| "missing Original body")?;
        if signing_id(&chain, &registration.key, request.slot, &attempt, body.body) != reference.claim {
            return Err("Original identity differs from selected receipt".into());
        }
        let ticket = body.body.last_chunk::<32>().ok_or("short Original ticket")?;
        let (relation, disclosure) = evidence.disclosure()?;
        if relation != Qf1TerminalRelation::TirLane && !state.qf1_filing_open_at(reference.claim, intake_daa) {
            return Err("ordinary Court filing window has ended".into());
        }
        if matches!(relation, Qf1TerminalRelation::TirLane | Qf1TerminalRelation::ExecInput) {
            if notice_panel_seed.is_some() || !registration.ticket_qualified_panel {
                return Err("direct decoder evidence requires an admitted winning Original".into());
            }
            let packet = if relation == Qf1TerminalRelation::TirLane {
                // Keep the local witness intact. The Node codec selects either
                // direct filing or the next missing bounded carrier.
                Qf1TerminalCarrier::prepared_history_filing_for(chain, state, reference.claim, &original, &close,
                    &disclosure, params, intake_daa, kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&a.output.script_public_key))?
            } else {
                let payload = Qf1TerminalCarrier { relation, original_block: block, disclosure: &disclosure }
                    .encode().map_err(|_| "invalid EXEC input disclosure")?;
                Qf1TerminalCarrier::checked_history_filing(chain, state, reference.claim, &original, &close, &payload, params, intake_daa)?
            };
            let [payload, reference_payload] = packet.ok_or("no eligible Court filing step for this witness")?;
            if payload.starts_with(kaspa_consensus_core::palw_tb1::split_filing::TAG) && a.output.script_public_key != b.output.script_public_key {
                return Err("split filing and reference require the same authorized payer".into());
            }
            let final_filing = payload.starts_with(kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::TAG);
            let txs = [fund(&config, a, payload)?, fund(&config, b, reference_payload)?];
            return Ok(serde_json::json!({"point":point.block,"originalBlock":block,"claim":reference.claim,
                "deadline":deadline,"filingEndExclusive":filing_end,"fastCourtWindow":fast,"finalFiling":final_filing,"transactions":txs}));
        }
        let payload = Qf1TerminalCarrier { relation, original_block: block, disclosure: &disclosure }
            .encode()
            .map_err(|_| "challenge exceeds Court disclosure bound")?;
        Qf1TerminalCarrier::check_filing_capacity(params, state, reference.claim, disclosure.len())?;
        let refuted = match relation {
            Qf1TerminalRelation::End => matches!(
                hex64_terminal::check_ticket_end(&descriptor.as_bytes(), &attempt, ticket, &disclosure)?,
                hex64_terminal::TerminalOutcome::Mismatch(_)
            ),
            Qf1TerminalRelation::EarlyEos => {
                hex64_terminal::check_ticket_interior_eos(&descriptor.as_bytes(), &attempt, ticket, &disclosure)?
            }
            Qf1TerminalRelation::ReadoutChunk => hex64_tiles::judge_readout(&descriptor.as_bytes(), &attempt, ticket, &disclosure)?,
            Qf1TerminalRelation::TraceGeometry => hex64_tiles::judge_geometry(
                &descriptor.as_bytes(),
                &attempt,
                ticket,
                state.tir_class_v1(&registration.class_id).ok_or("missing registered class")?,
                &disclosure,
            )?,
            Qf1TerminalRelation::DecodeDecision => hex64_tiles::judge_decision(
                &descriptor.as_bytes(),
                &attempt,
                ticket,
                state.tir_class_v1(&registration.class_id).ok_or("missing registered class")?,
                &disclosure,
            )?,
            _ => return Err("unsupported challenge relation".into()),
        };
        if !refuted {
            return Err("opening establishes no computational mismatch".into());
        }
        if let Some(seed_path) = notice_panel_seed {
            use kaspa_consensus_core::palw_tb1::panel_mismatch::{PANEL_MISMATCH_DOMAIN, encode_panel_mismatch, panel_mismatch_message};
            if !relation.allows_mismatch_notice() {
                return Err("this relation requires direct Court disclosure".into());
            }
            let draw = state.qf1_bound_panel_draw(chain, reference.claim, point.block).ok_or("missing selected G14 duty")?;
            let signer = ml_dsa_87::generate_key_pair(seed(&seed_path)?);
            let actor = actor_id(&signer.verification_key);
            if draw.original_block != block
                || draw.deadline != deadline || draw.selected.as_slice() != [actor]
                || state.qf1_panel_approval_block(reference.claim).is_some()
                || state.qf1_court_outcome(reference.claim) != Some(kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::Pending)
                || state.qf1_panel_mismatch_pending(reference.claim, relation) {
                return Err("notice differs from the live G14 duty or is already pending".into());
            }
            let observation = Hash64::from_bytes(*blake2b_simd::blake2b(&payload).as_array());
            let marker = panel_mismatch_message(&draw, actor, relation, observation);
            let _writer = crate::writer::lease(params)?;
            reserve_panel_result(&seed_path, &draw.duty, false)?;
            let sig = ml_dsa_87::sign(&signer.signing_key, &marker, PANEL_MISMATCH_DOMAIN, randomness()?)
                .map_err(|_| "G14 mismatch notice signature")?;
            let notice = encode_panel_mismatch(&signer.verification_key, relation, observation, &sig);
            let txs = [fund(&config, a, notice)?, fund(&config, b, reference.encode().to_vec())?];
            return Ok(serde_json::json!({"point":point.block,"claim":reference.claim,"originalBlock":block,
                "deadline":deadline,"filingEndExclusive":filing_end,"fastCourtWindow":fast,"observation":observation,"noticeMarker":hex(&marker),"transactions":txs}));
        }
        let txs = [fund(&config, a, payload)?, fund(&config, b, reference.encode().to_vec())?];
        return Ok(serde_json::json!({"point":point.block,"originalBlock":block,"claim":reference.claim,"deadline":deadline,"filingEndExclusive":filing_end,"fastCourtWindow":fast,"transactions":txs}));
    }
    let disclosed_ids = match &request.operation {
        Operation::Final { job_token_ids, .. } | Operation::Award { job_token_ids, .. } => job_token_ids.as_deref(),
        _ => None,
    };
    let ids = if let Some(ids) = disclosed_ids {
        if request.job.is_some() || request.tokenizer.is_some() {
            return Err("choose the prior job token opening or the original job and tokenizer".into());
        }
        ids.to_vec()
    } else {
        let job = read(request.job.as_deref().ok_or("missing signed job source")?, 32 << 10)?;
        let tokenizer = read(request.tokenizer.as_deref().ok_or("missing registered tokenizer")?, 32 << 20)?;
        if blake2b_simd::blake2b(&job).as_bytes() != source.as_byte_slice()
            || palw_tokenizer_raw_commitment_v1(&tokenizer) != registration.tokenizer
        {
            return Err("job source or tokenizer differs from the signed slot".into());
        }
        misaka_palw_base0::tokenizer::QwenTokenizer::from_json(&tokenizer)?.encode_without_specials(std::str::from_utf8(&job)?)?
    };
    if ids.len() != registration.job_tokens as usize || prompt_token_ids_root_v1(&ids)? != registration.job {
        return Err("job tokens differ from the signed slot".into());
    }
    if let Operation::Award { original_block, source_block, fees: [a, b, c], source_authority, .. } = request.operation {
        let cert = cert.as_ref().ok_or("award requires a TB1 certificate")?;
        use kaspa_consensus_core::palw_state_v2::moe3_award;
        use kaspa_consensus_core::palw_tb1::qf1_work_carrier::{TAG, resolve_moe3_award_work};
        let original = original_block.open(state)?;
        let file_body = source_block.as_deref().map(|path| accepted_body(path, 64 << 20)).transpose()?;
        let source = file_body.as_ref().or(tip_body).ok_or("offline award preparation requires the source block body")?;
        if pinned_block.is_some_and(|pinned| pinned != source.hash()) {
            return Err("MOE3 subsidy source differs from the pinned selected block".into());
        }
        let job = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|_| "missing Original reference")?;
        job.reference.check_execution_slot(job.reference.claim, attempt, &slot)?;
        if slot.quote.plan != kaspa_consensus_core::palw_model_market_v1::moe2::Moe2WorkerPlan::Moe3Atoms {
            return Err("signed HEX64 slot is not a MOE3 award".into());
        }
        // A saved source can be newer than the offline carriage. Its DAA is
        // the lower bound when no synchronized candidate clock is available.
        let award_daa = intake_daa.max(source.header.daa_score);
        check_moe3_award_window(params, state, source, job.reference, original.hash(), award_daa)?;
        let mut disclosure = TAG.to_vec();
        for token in &ids { disclosure.extend_from_slice(&token.to_le_bytes()); }
        let work = resolve_moe3_award_work(&chain, state, job, &close, &original, &disclosure[TAG.len()..])
            .map_err(|why| format!("invalid HEX64 award: {why:?}"))?;
        if !work.certification_subject().moe3_export_ready(state, params, award_daa)? {
            return Err(AwardExportPending.into());
        }
        let work = work.key();
        let producer_peer = source_authority.as_ref().and_then(|a| a.expected_producer_peer.as_deref());
        if let Some(peer) = producer_peer {
            let (client, _) = online.ok_or("pinned award requires an online producer")?;
            SourceAuthority::verify_producer(client, params, peer, source.hash()).await?;
        }
        // A different eligible subsidy parent may carry exactly the same
        // signed group. Keep the first review for acceptance reconciliation,
        // and recheck the live source/window above on every preparation.
        let directory = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let reference = job.reference.encode_with_registration(context).map_err(|_| "invalid signed registration")?;
        let scope = serde_json::json!({"network":Hash64::from_bytes(chain),"registration":Hash64::from_bytes(registration.key),
            "slot":request.slot,"role":"moe3-award"});
        let authority = serde_json::json!({"params":params.consensus_params_id(),"schedule":params.consensus_schedule_id(),
            "claim":job.reference.claim,"reservation":job.reference.reservation,"work":work,
            "close":close.hash(),"certificate":cert.certificate(),"expectedProducerPeer":producer_peer,
            "reference":Hash64::from_bytes(*blake2b_simd::blake2b(&reference).as_array()),
            "disclosure":Hash64::from_bytes(*blake2b_simd::blake2b(&disclosure).as_array()),
            "fees":[packet_journal::funding_pin(&a)?,packet_journal::funding_pin(&b)?,packet_journal::funding_pin(&c)?]});
        let signed = packet_journal::once_checked(|| crate::writer::lease(params), directory, &scope, &authority, || {
            let txs = [
                fund(&config, a, moe3_award::TAG.to_vec())?,
                fund(&config, b, reference)?,
                fund(&config, c, disclosure)?,
            ];
            let txids = txs.iter().cloned().map(kaspa_consensus_core::tx::Transaction::try_from)
                .collect::<Result<Vec<_>, _>>()?.iter().map(|tx| tx.id()).collect::<Vec<_>>();
            Ok(serde_json::json!({"review":{"source":source.hash(),"parent":point.block},
                "transactionIds":txids,"transactions":txs}))
        })?;
        return Ok(serde_json::json!({"point":point.block,"close":close.hash(),"certificate":cert.certificate(),
            "slot":request.slot,"attempt":hex(&attempt),"descriptor":descriptor,"result":{"source":source.hash(),"expectedProducerPeer":producer_peer,
            "sourceParent":point.block,"reviewDaa":award_daa,"claim":job.reference.claim,"work":work,
            "firstAwardReview":signed["review"],"transactionIds":signed["transactionIds"],"transactions":signed["transactions"]}}));
    }
    if let Operation::Final { original_block, fees: [a, b, c], .. } = request.operation {
        let cert = cert.as_ref().ok_or("Final requires a TB1 certificate")?;
        use kaspa_consensus_core::palw_tb1::qf1_work_carrier::{FINAL_TAG, TAG};
        let original = original_block.open(state)?;
        let source = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|_| "missing Original reference")?;
        source.reference.check_execution_slot(source.reference.claim, attempt, &slot)?;
        let mut disclosure = TAG.to_vec();
        for token in ids {
            disclosure.extend_from_slice(&token.to_le_bytes());
        }
        let marker = review_final(params, state, point.block, intake_daa, source, &close, &original, &disclosure[TAG.len()..])?;
        original_window::require_follow(state, online, source.reference,
            clock.earliest_blue.ok_or("missing Final candidate Blue")?, intake_daa, true).await?;
        let terms = kaspa_consensus_core::palw_tb1::qf1_work_carrier::FinalPacketTerms::from_review(state, source.reference, intake_daa, marker)?;
        // The outbox can be lost after the last randomized fee signature.
        // Record the same registration role before signing, independently of
        // the output filename. Every recovery still runs the live review above.
        let directory = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let scope = serde_json::json!({"network":Hash64::from_bytes(chain),"registration":Hash64::from_bytes(registration.key),
            "slot":request.slot,"role":"public-final"});
        let authority = serde_json::json!({"claim":source.reference.claim,"terms":terms,"original":original.hash(),
            "params":params.consensus_params_id(),"schedule":params.consensus_schedule_id(),"certificate":cert.certificate(),
            "approval":state.qf1_panel_approval_block(source.reference.claim),
            "reference":Hash64::from_bytes(*blake2b_simd::blake2b(&source.reference.encode()).as_array()),
            "disclosure":Hash64::from_bytes(*blake2b_simd::blake2b(&disclosure).as_array()),
            "fees":[packet_journal::funding_pin(&a)?,packet_journal::funding_pin(&b)?,packet_journal::funding_pin(&c)?]});
        let signed = packet_journal::once_checked(|| crate::writer::lease(params), directory, &scope, &authority, || {
            let txs = [
                fund(&config, a, FINAL_TAG.to_vec())?,
                fund(&config, b, source.reference.encode().to_vec())?,
                fund(&config, c, disclosure)?,
            ];
            Ok(serde_json::json!({"parent":point.block,"transactions":txs}))
        })?;
        return Ok(serde_json::json!({"point":signed["parent"],"close":close.hash(),"certificate":cert.certificate(),"slot":request.slot,
            "attempt":hex(&attempt),"descriptor":descriptor,"reviewDaa":intake_daa,"result":{"claim":source.reference.claim,
            "marker":hex(&marker),"publicFinal":terms,"transactions":signed["transactions"]}}));
    }
    let open_execution = || -> Result<_, Box<dyn std::error::Error>> {
        let (layout, base, frame) = kaspa_consensus_core::palw_qf1::certified_hex64_program(&close, descriptor)?;
        for (path, expected) in [(request.base.as_deref(), base), (request.frame.as_deref(), frame)] {
            if let Some(path) = path {
                if read(path, expected.len())?.as_slice() != expected {
                    return Err("local HEX64 preimage differs from the certified EXEC disclosure".into());
                }
            }
        }
        let (artifact, acquired) = registered_artifact::open(request.artifact.as_deref(), Hash64::from_bytes(chain), registration.class_id, registration.model_root)?;
        if acquired && request.online { return Err(ModelFetchPending::refresh().into()); }
        if artifact.header().layout.as_slice() != layout {
            return Err("local artifact layout differs from the certified EXEC disclosure".into());
        }
        let class = artifact.class()?;
        let mut decoder = DecoderSpec::open_registered(
            &descriptor.as_bytes(), base, frame,
            registration.class_id,
            registration.model_root,
            &class,
        )?;
        if gc2_profile.is_some() { decoder.frame_tokens = kaspa_consensus_core::palw_gc2::runtime::SEED_TOKENS; }
        if decoder.spec.tokenizer_id != registration.tokenizer.as_bytes()
            || !decoder.accepts_exec(registration.vocab, registration.max_positions, registration.job_tokens, registration.decode_tokens)
        {
            return Err("local decoder differs from the certified EXEC terms".into());
        }
        let input = if let Some(profile) = gc2_profile {
            let runtime = kaspa_consensus_core::palw_gc2::runtime::Runtime::open(profile, context, &class, base, frame)
                .map_err(|e| format!("registered GC2 numerical runtime differs: {e:?}"))?;
            drop(class);
            if registration.ticket_qualified_panel && state.winner_work_material_bytes(slot.reservation_key())
                != Some(runtime.winner_reserved_bytes().map_err(|e| format!("GC2 material geometry: {e:?}"))?) {
                return Err("GC2 work material reservation differs from actual runtime".into());
            }
            if preparing_original {
                let input = runtime.propose_input(gc2_proposal.ok_or("missing pinned GC2 proposal")?, state, &ids)
                    .map_err(|e| format!("GC2 proposed input differs: {e:?}"))?;
                if input.container_label() != attempt { return Err("GC2 label differs from full-width proposed attempt".into()); }
                WorkerInput::Proposed { runtime, input }
            } else {
                let original = gc2_selected_original.as_ref().ok_or("missing selected GC2 Original")?;
                let source = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|_| "missing selected GC2 reference")?;
                let wire = Qf1OriginalCarrier::from_block(original).map_err(|_| "invalid selected GC2 body")?;
                let input = runtime.derive_selected_input(state, source.reference, original.hash(), &wire, &ids)
                    .map_err(|e| format!("selected GC2 full-width input differs: {e:?}"))?;
                if input.container_label() != attempt { return Err("GC2 selected label differs from canonical attempt".into()); }
                WorkerInput::Selected { _runtime: runtime, input }
            }
        } else {
            drop(class);
            WorkerInput::Legacy(decoder.input_tokens(frame, &attempt, &ids)?)
        };
        // Scan tensor bytes only after the class, disclosure and input terms agree.
        let (inventory, leaves) = artifact.inventory_root()?;
        if inventory != registration.model_root || leaves != decoder.spec.inventory_leaves {
            return Err("local weight inventory differs from the certified EXEC terms".into());
        }
        Ok((artifact, decoder, input))
    };
    if let Operation::ObserveOriginal { claim, observation_id, original_block } = request.operation {
        if observation_id == Hash64::default() { return Err("missing observation label".into()); }
        let (client, header) = online.ok_or("an observation requires a live selected publication")?;
        let session = client.read_session();
        let pin = watch::observe(client, params, header, point.block).await?;
        let original = original_block.open(state)?;
        let source = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|_| "missing watch reference")?;
        let reference = source.reference;
        if reference.claim != claim || state.qf1_original_receipt(claim).map(|v| v.0) != Some(original.hash()) {
            return Err("observer source is not the selected Original".into());
        }
        reference.check_execution_slot(claim, attempt, &slot)?;
        let (wire, _, _, _) = authenticate_certified_original(&chain, state, source, &close, &original)?;
        let submitted: LocalOriginalBody = borsh::from_slice(wire.body)?;
        let (artifact, decoder, input) = open_execution()?;
        let (body, _) = infer(&artifact, descriptor, attempt, input.tokens(), registration.decode_tokens, decoder.spec.eos,
            None, None, None)?;
        let valid_counts = decoder.check_work_counts(registration.job_tokens, registration.max_leaves, body.counts).is_ok();
        let seat = kaspa_consensus_core::palw_user_status_v1::palw_selected_review_unit_v1(state, claim, point.block)?;
        if watch::observe(client, params, header, point.block).await? != pin || !client.same_read_session(&session) {
            return Err("observer peer or import generation changed during replay".into());
        }
        return Ok(serde_json::json!({"kind":"paid-original-observation-v1","observationId":observation_id,"readOnly":true,"approval":false,
            "genesis":params.genesis.hash,"params":params.consensus_params_id(),"peer":pin.0,"importEpoch":pin.1.map(|v|v.to_string()),
            "pinnedBlock":header.hash,"stateParent":point.block,"root":header.palw_state_root,"daa":header.daa_score.to_string(),
            "claim":claim,"original":original.hash(),"close":close.hash(),"slot":request.slot.to_string(),
            "attempt":hex(&attempt),"model":registration.class_id,"descriptor":descriptor,"artifact":registration.model_root,
            "reviewSeat":seat,"comparison":watch::comparison(&submitted,&body,valid_counts)}));
    }
    let cert = cert.ok_or("non-Court operation requires a TB1 certificate")?;
    let mine = matches!(&request.operation, Operation::Mine { .. });
    let packet = match request.operation {
        Operation::ObserveOriginal { .. } => unreachable!("observation returned without a carrier"),
        Operation::MaterialRequest { .. } | Operation::MaterialRequestStatus { .. } | Operation::MaterialReply { .. }
        | Operation::Challenge { .. } | Operation::Final { .. } | Operation::Award { .. } => unreachable!("Final returned before inference"),
        Operation::Mine { owner_seed, producer_seed, producer_bond, supplier, fees: [a, b, c] }
        | Operation::Original { owner_seed, producer_seed, producer_bond, supplier, fees: [a, b, c] } => 'candidate: {
            let owner = ml_dsa_87::generate_key_pair(seed(&owner_seed)?);
            let producer = ml_dsa_87::generate_key_pair(seed(&producer_seed)?);
            let key = PalwBondKeyV2(producer_bond);
            if registration.ticket_qualified_panel {
                let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
                    return Err("winner mining requires native state rules".into());
                };
                check_winner_intake_authority(state, &bundle.state, params.palw_current_protocol_cut(), intake_daa,
                    (registration.class_id, accepted, descriptor), key)?;
            }
            let bond = original_signing_bond(state, &registration, key, &owner, &producer)?;
            let attribution = params.palw_qf1_supplier_attribution.filter(|p| close.header.daa_score >= p.from_daa && registration.court_policy.is_some());
            if supplier.is_some() != attribution.is_some() || (registration.local_evidence_policy.is_some() && supplier.is_none()) {
                return Err("funded supplier offer differs from the registered Court policy".into());
            }
            let supplier = if let (Some(offer), Some(attribution), Some((policy, clocks))) = (supplier, attribution, court) {
                use kaspa_consensus_core::palw_tb1::material_supplier::{SupplierFunding, SupplierTerms};
                check_fee_inputs(state, std::slice::from_ref(&offer.publication_fee))?;
                let spent = [a.point, b.point, c.point, offer.publication_fee.point];
                if spent[..3].contains(&offer.publication_fee.point) || offer.response_inputs.iter().any(|input|
                    spent.contains(input) || state.bond(&PalwBondKeyV2(*input)).is_some() || state.qf1_supplier_input_reserved(*input)) {
                    return Err("supplier response inputs overlap an Original fee, bond or existing supplier reservation".into());
                }
                if !state.minimal_supplier_pair_free(params, offer.response_inputs)? {
                    return Err("cannot sign a new supplier reservation over an outstanding obligation".into());
                }
                let lot = if params.palw_bmr1_policy.is_some_and(|p| close.header.daa_score >= p.from_daa) {
                    offer.reviewed_lot(state, key)?
                } else if let SupplierLot::Fixed(lot) = offer.lot {
                    lot
                } else {
                    return Err("automatic supplier lot requires active BMR1".into());
                };
                let terms = SupplierTerms { bond: PalwBondKeyV2(offer.bond), lot, principal: offer.principal,
                    maximum_total_fee: offer.maximum_total_fee, max_until_exclusive: offer.max_until_exclusive };
                let funding = SupplierFunding { attribution, inputs: offer.response_inputs, fees: offer.response_fees,
                    reuse_response_change: offer.reuse_response_change };
                if let Some(local) = registration.local_evidence_policy {
                    let entries = offer.response_utxos.as_ref().ok_or("provide both response_utxos for offline local Court preparation")?;
                    if !funding.covers_registration(params, state, terms, local,
                        |input| funding.inputs.iter().position(|outpoint| outpoint == input).map(|i| entries[i].clone())) {
                        return Err("supplier change or fees cannot cover the signed opening quota".into());
                    }
                }
                let signer = ml_dsa_87::generate_key_pair(seed(&offer.signer_seed)?);
                if !state.bond(&terms.bond).is_some_and(|b| b.pubkey.as_slice() == signer.verification_key.as_slice())
                    || !terms.covers_liability(clocks.liability_until)
                    || funding.total_fee().is_none_or(|fee| fee > terms.maximum_total_fee) {
                    return Err("invalid supplier signer, lot or authorized fees".into());
                }
                Some((offer.publication_fee, terms, funding, policy, signer))
            } else {
                None
            };
            let (artifact, decoder, input) = open_execution()?;
            let directory = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            let mut tiles = registration.local_evidence_policy.map(|_| tempfile::NamedTempFile::new_in(directory)).transpose()?;
            let mut pending = registration.ticket_qualified_panel.then(|| tempfile::NamedTempFile::new_in(directory)).transpose()?;
            let mut journal = pending.as_mut().map(|file| BufWriter::new(file.as_file_mut()));
            if let Some(out) = journal.as_mut() {
                write_replay_row(out, &serde_json::json!({"version":1,"chain":Hash64::from_bytes(chain),
                    "close":close.hash(),"slot":request.slot,"descriptor":descriptor,"attempt":hex(&attempt),
                    "inventory":registration.model_root,"inputTokens":input.tokens(),"decodeLimit":registration.decode_tokens,"eos":decoder.spec.eos,"gc2":input.gc2_journal()}))?;
            }
            // GC2 lookup and inventory scanning may outlive the candidate. The
            // same sink can also gain merge parents and change either clock.
            if let Some((client, header)) = online {
                clock.check_inference_clock(reviewed_candidate_clock(client, params, header, &a, false).await)?;
            }
            let observation = (mine && tip_body.is_some()).then(|| {
                let work = match &input {
                    WorkerInput::Proposed { input, .. } => Some((input.canonical_attempt(), input.work_key())),
                    _ => None,
                };
                use misaka_palw_remote::tb1_exposure::runtime_events::{PaidMinerIdentity, paid_miner};
                let identity = PaidMinerIdentity {
                    model: registration.class_id,
                    inventory: registration.model_root,
                    owner: actor_id(&owner.verification_key),
                    producer: actor_id(&producer.verification_key),
                };
                paid_miner(identity,
                    params.genesis.hash, Hash64::from_bytes(chain), Hash64::from_bytes(registration.key), slot.reservation_key(),
                    close.hash(), request.slot, descriptor, attempt, work)
            });
            let (body, answer) = infer(&artifact, descriptor, attempt, input.tokens(), registration.decode_tokens, decoder.spec.eos,
                journal.as_mut().map(|out| out as &mut dyn Write),
                tiles.as_mut().zip(registration.court_policy).map(|(file, policy)| (file.as_file_mut(), policy.max_position_tiles)), observation.as_ref())?;
            if let Some(clock) = timing.as_deref_mut() { clock.execution_finished(); }
            decoder.check_work_counts(registration.job_tokens, registration.max_leaves, body.counts)?;
            if (mine || registration.ticket_qualified_panel) && !registration.ticket_qualifies(&body.ticket)? {
                if let Some(o) = &observation { o.paid_ticket(None); }
                break 'candidate serde_json::json!({"outcome":"ticket_misses_target","ticket":hex(&body.ticket),
                    "target":hex(&registration.target),"transactions":[]});
            }
            let encoded = borsh::to_vec(&body)?;
            let claim = signing_id(&chain, &registration.key, request.slot, &attempt, encoded.as_slice().try_into()?);
            if let Some(o) = &observation { o.paid_ticket(Some(claim)); }
            misaka_palw_remote::tb1_exposure::exec_input::opening_journal::payload_retirement::require_available(directory,claim)?;
            if let Some(out) = journal.as_mut() {
                write_replay_row(out, &serde_json::json!({"claim":claim,"body":body,"answer":answer}))?;
                out.flush()?;
            }
            drop(journal);
            if let Some(file) = tiles { retain_record(file, directory, &format!("original-{claim}.tiles"))?; }
            let retained = pending.map(|file| -> std::io::Result<_> {
                let journal_bytes = file.as_file().metadata()?.len();
                let path = retain_record(file, directory, &format!("original-{}.jsonl", hex(claim.as_byte_slice())))?;
                Ok((path, journal_bytes))
            }).transpose()?;
            let award = Moe2AwardReference::for_slot(claim, attempt, &slot);
            // A certified attempt pins the draw. Persist the randomized
            // Original signatures before returning to the original.json
            // writer, including on the ordinary G14 path.
            let original_journal = if registration.fast_final.is_some() || registration.ticket_qualified_panel {
                let supplier_pin = supplier.as_ref().map(|(fee, terms, funding, policy, signer)|
                    -> Result<serde_json::Value, Box<dyn std::error::Error>> {
                    let message = funding.message(*terms,&chain,&award,&registration.key,encoded.as_slice().try_into()?,*policy);
                    Ok(serde_json::json!({"fee":packet_journal::funding_pin(fee)?,"contract":hex(&message),
                        "owner":kaspa_hashes::blake2b_512_address_payload(signer.verification_key.as_slice())}))
                }).transpose()?;
                let scope=serde_json::json!({"network":Hash64::from_bytes(chain),"registration":Hash64::from_bytes(registration.key),
                    "slot":request.slot,"role":"original"});
                let authority=serde_json::json!({"params":params.consensus_params_id(),"schedule":params.consensus_schedule_id(),
                    "cycle":registration.fast_final,"claim":claim,"body":hex(&encoded),"close":close.hash(),"certificate":cert.certificate(),
                    "owner":kaspa_hashes::blake2b_512_address_payload(owner.verification_key.as_slice()),
                    "producer":kaspa_hashes::blake2b_512_address_payload(producer.verification_key.as_slice()),
                    "producerBond":key,"producerSequence":registration.fast_final.and_then(|_|state.bmr1_source(key).map(|s|s.sequence)),
                    "producerLiability":state.bond_budget().and_then(|b|b.claim_row(&slot.reservation_key())).map(|r|r.liability_sompi.to_string()),
                    "fees":[packet_journal::funding_pin(&a)?,packet_journal::funding_pin(&b)?,packet_journal::funding_pin(&c)?],
                    "supplier":supplier_pin,"input":input.gc2_journal()});
                Some((scope,authority))
            } else { None };
            let create_packet = || -> Result<serde_json::Value, Box<dyn std::error::Error>> {
            let sig = ml_dsa_87::sign(&owner.signing_key, claim.as_byte_slice(), LOCAL_ORIGINAL_DOMAIN, randomness()?)
                .map_err(|_| "owner signature")?;
            let consent = ml_dsa_87::sign(
                &producer.signing_key,
                &producer_consent_message(&chain, &registration.key, request.slot),
                PRODUCER_CONSENT_DOMAIN,
                randomness()?,
            )
            .map_err(|_| "producer signature")?;
            let reference = award.encode_with_registration(context).map_err(|_| "invalid Original reference")?;
            let mut original_payload = body.publication_payload(&sig);
            if let Some(binding) = input.proposed_binding(claim, &body)? {
                use kaspa_consensus_core::palw_gc2::{original::{OriginalAnnex, JobTokenOpening}, runtime::ORIGINAL_BINDING_DOMAIN};
                let message = binding.message().map_err(|e| format!("GC2 owner message: {e:?}"))?;
                let signature = ml_dsa_87::sign(&owner.signing_key, message.as_byte_slice(), ORIGINAL_BINDING_DOMAIN, randomness()?)
                    .map_err(|_| "GC2 full-width owner signature")?;
                OriginalAnnex { binding, signature: signature.as_slice().try_into()?, job_tokens: Some(JobTokenOpening::from_tokens(&ids)?) }
                    .append_to(&mut original_payload);
            }
            let mut producer_payload=producer_consent_payload(&key,&consent);
            if let Some(cycle)=registration.fast_final {
                use kaspa_consensus_core::palw_tb1::fast_court_consent::{DutyTermsV1,DutyRoleV1,DOMAIN};
                let policy=params.palw_bmr1_policy.ok_or("FastCourt miner has no native BMR1 policy")?;
                let funding=state.bond_budget().and_then(|book|book.claim_row(&slot.reservation_key()))
                    .ok_or("FastCourt miner has no actual funded reservation")?;
                let principal=u64::try_from(funding.liability_sompi.min(u128::from(policy.miner_cap)))?;
                let lot=state.bmr1_source(key).map_or(0,|source|source.sequence).checked_add(1).ok_or("FastCourt miner lot overflow")?;
                let duty=DutyTermsV1::new(cycle,Hash64::from_bytes(registration.key),claim,DutyRoleV1::Miner,bond.operator_id,
                    key,lot,principal,&producer_payload)?;
                let sig=ml_dsa_87::sign(&producer.signing_key,&duty.message(),DOMAIN,randomness()?).map_err(|_|"FastCourt miner ms consent")?;
                producer_payload=duty.wrap(&producer_payload,&[&sig])?;
            }
            let mut transactions = vec![fund(&config,a,original_payload)?,
                fund(&config,b,reference)?,fund(&config,c,producer_payload)?];
            if let Some((publication_fee, terms, funding, policy, signer)) = supplier {
                use kaspa_consensus_core::palw_tb1::material_supplier::FUNDED_DOMAIN;
                let msg = funding.message(terms, &chain, &award, &registration.key, encoded.as_slice().try_into()?, policy);
                let signature = ml_dsa_87::sign(&signer.signing_key, &msg, FUNDED_DOMAIN, randomness()?)
                    .map_err(|_| "supplier signature")?;
                let mut payload=funding.payload(terms,&signature);
                if let Some(cycle)=registration.fast_final {
                    use kaspa_consensus_core::palw_tb1::fast_court_consent::{DutyTermsV1,DutyRoleV1,DOMAIN};
                    let actor=state.bond(&terms.bond).ok_or("missing FastCourt supplier owner")?.operator_id;
                    let duty=DutyTermsV1::new(cycle,Hash64::from_bytes(registration.key),claim,DutyRoleV1::Supplier,actor,
                        terms.bond,terms.lot,terms.principal,&payload)?;
                    let sig=ml_dsa_87::sign(&signer.signing_key,&duty.message(),DOMAIN,randomness()?).map_err(|_|"FastCourt supplier ms consent")?;
                    payload=duty.wrap(&payload,&[&sig])?;
                }
                transactions.push(fund(&config, publication_fee, payload)?);
            }
            let mut packet = serde_json::json!({"claim":claim,"marker":claim,"body":body,"answer":answer,"gc2":input.gc2_journal(),"transactions":transactions});
            if let Some((path, bytes)) = retained {
                packet["retainedOriginal"] = serde_json::json!(path);
                packet["retainedOriginalJournalBytes"] = serde_json::json!(bytes);
            }
            Ok(packet)
            };
            if let Some((scope,authority))=original_journal { packet_journal::once_checked(|| crate::writer::lease(params), directory,&scope,&authority,create_packet)? }
            else { let _writer = crate::writer::lease(params)?; create_packet()? }
        }
        Operation::Replay { original_block, panel_seed, replay_directory, history_filing_directory, responsibility, fees: [reply_fee, reference_fee] } => {
            let original = original_block.open(state)?;
            let source = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|_| "missing Original reference")?;
            let reference = source.reference;
            reference.check_execution_slot(reference.claim, attempt, &slot)?;
            if let Some(approval) = state.qf1_panel_approval_block(reference.claim) {
                return Err(format!("G14 approval already recorded in {approval}").into());
            }
            if state.qf1_court_outcome(reference.claim) != Some(kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::Pending) {
                return Err("G14 approval requires a pending Original in its Court window".into());
            }
            let draw = state.qf1_bound_panel_draw(chain, reference.claim, point.block).ok_or("missing G14 duty")?;
            let approval_end = check_approval_clock(
                online.map(|(_, header)| header.daa_score), intake_daa,
                state.qf1_hard_end(reference.claim).ok_or("missing G14 approval horizon")?, draw.deadline,
            )?;
            let panel = ml_dsa_87::generate_key_pair(seed(&panel_seed)?);
            let actor = actor_id(&panel.verification_key);
            let producer_key = state.qf1_original_producer(reference.claim, original.hash()).ok_or("missing Original producer")?;
            let producer = state.bond(&producer_key).ok_or("missing Original producer bond")?;
            if panel.verification_key.as_slice() == producer.pubkey.as_slice()
                || state.qf1_original_receipt(reference.claim) != Some((original.hash(), draw.deadline))
                || draw.original_block != original.hash()
                || draw.selected.as_slice() != [actor]
                || panel.verification_key.as_slice() == registration.owner
            {
                return Err("G14 assignment, actor or window differs".into());
            }
            let required = state.qf1_bmr1_requires_consent(reference.claim);
            if required != responsibility.is_some() {
                return Err("G14 responsibility funding differs from the authenticated profile".into());
            }
            let responsibility = responsibility.map(|funding| -> Result<_, Box<dyn std::error::Error>> {
                check_fee_inputs(state, std::slice::from_ref(&funding.fee))?;
                if [reply_fee.point, reference_fee.point].contains(&funding.fee.point) {
                    return Err("G14 responsibility fee must use a distinct input".into());
                }
                let policy = params.palw_bmr1_policy.ok_or("missing G14 Bond policy")?;
                let key = PalwBondKeyV2(funding.bond);
                let bond = state.bond(&key).ok_or("missing G14 responsibility Bond")?;
                let owner = ml_dsa_87::generate_key_pair(seed(&funding.owner_seed)?);
                if bond.pubkey.as_slice() != owner.verification_key.as_slice()
                    || bond.operator_id == producer.operator_id {
                    return Err("G14 responsibility requires the independent Bond owner".into());
                }
                let terms = state.qf1_bmr1_panel_terms(reference.claim, key, policy)
                    .ok_or("missing G14 responsibility terms")?;
                Ok((terms, owner, funding.fee))
            }).transpose()?;
            // Use the same owner signature, Original marker, four-root Ticket and frozen
            // target checks as admission before opening the model for full replay.
            let (wire, _, _, _) = authenticate_certified_original(&chain, state, source, &close, &original)?;
            let submitted: LocalOriginalBody = borsh::from_slice(wire.body)?;
            let (artifact, decoder, input) = open_execution()?;
            let directory = replay_directory.as_deref().unwrap_or_else(|| path.parent()
                .filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")));
            let mut tiles = registration.local_evidence_policy.map(|_| tempfile::NamedTempFile::new_in(directory)).transpose()?;
            let mut pending = tempfile::NamedTempFile::new_in(directory)?;
            let mut journal = BufWriter::new(pending.as_file_mut());
            write_replay_row(&mut journal, &serde_json::json!({"version":1,"chain":Hash64::from_bytes(chain),
                "claim":reference.claim,"original":original.hash(),"close":close.hash(),"duty":hex(&draw.duty),
                "actor":actor,"deadline":draw.deadline,"descriptor":descriptor,"attempt":hex(&attempt),
                "inventory":registration.model_root,"inputTokens":input.tokens(),"decodeLimit":registration.decode_tokens,"eos":decoder.spec.eos,"gc2":input.gc2_journal()}))?;
            let (body, answer) = infer(
                &artifact, descriptor, attempt, input.tokens(), registration.decode_tokens, decoder.spec.eos, Some(&mut journal),
                tiles.as_mut().zip(registration.court_policy).map(|(file, policy)| (file.as_file_mut(), policy.max_position_tiles)), None,
            )?;
            let counts = decoder.check_work_counts(registration.job_tokens, registration.max_leaves, body.counts);
            let outcome = if body != submitted || counts.is_err() {
                let changed: Vec<_> = ["input", "answer", "readout", "trace"].into_iter().enumerate()
                    .filter_map(|(i, name)| (body.counts[i] != submitted.counts[i] || body.roots[i] != submitted.roots[i]).then_some(name))
                    .collect();
                serde_json::json!({"body":body,"answer":answer,"submittedBody":submitted,"differingTrees":changed,
                    "ticketDiffers":body.ticket != submitted.ticket,"workCountError":counts.as_ref().err()})
            } else {
                serde_json::json!({"body":body,"answer":answer})
            };
            let mut outcome = outcome;
            if tiles.is_some() { outcome["claim"] = serde_json::json!(reference.claim); }
            write_replay_row(&mut journal, &outcome)?;
            journal.flush()?;
            drop(journal);
            let approves = counts.is_ok() && body == submitted;
            if !approves {
                let reservation = reserve_panel_result(&panel_seed, &draw.duty, false);
                let mut digest = blake2b_simd::State::new();
                digest.update(&draw.duty);
                digest.update(&borsh::to_vec(&body)?);
                let name = format!("g14-mismatch-{}.jsonl", hex(digest.finalize().as_bytes()));
                let retained = retain_record(pending, directory, &name)?;
                reservation.map_err(|e| format!("G14 signing decision conflict or storage error: {e}; comparison at {}", retained.display()))?;
                if let Some(root) = &history_filing_directory
                    && (body.roots[0], body.counts[0]) != (submitted.roots[0], submitted.counts[0])
                {
                    use kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::{Qf1TerminalCarrier, Qf1TerminalRelation};
                    let disclosure: Vec<u8> = ids.iter().flat_map(|id| id.to_le_bytes()).collect();
                    let evidence = Qf1TerminalCarrier { original_block: original.hash(), relation: Qf1TerminalRelation::ExecInput,
                        disclosure: &disclosure }.encode().map_err(|_| "oversized EXEC input disclosure")?;
                    if let Some([filing, _]) = Qf1TerminalCarrier::checked_history_filing(
                        chain, state, reference.claim, &original, &close, &evidence, params, intake_daa,
                    )? {
                        let path = retain_court_handoff(root, reference.claim, original.hash(), Some(&filing))?;
                        return Err(CourtHandoff { terminal_request: false, claim: reference.claim, original: original.hash(), path }.into());
                    }
                }
                if let Some(root) = &history_filing_directory
                    && (body.roots[1..] != submitted.roots[1..] || body.counts[1..] != submitted.counts[1..])
                {
                    let path = retain_court_handoff(root, reference.claim, original.hash(), None)?;
                    return Err(CourtHandoff { terminal_request: true, claim: reference.claim, original: original.hash(), path }.into());
                }
                return Err(format!("G14 replay cannot approve this Original; comparison retained at {}", retained.display()).into());
            }
            misaka_palw_remote::tb1_exposure::exec_input::opening_journal::payload_retirement::require_available(directory,reference.claim)?;
            let retained = retain_record(pending, directory, &format!("g14-{}.jsonl", hex(&draw.duty)))?;
            if let Some(file) = tiles {
                retain_record(file, directory, &format!("original-{}.tiles", reference.claim))?;
                let alias = directory.join(format!("panel-{}.jsonl", reference.claim));
                match std::fs::hard_link(&retained, &alias) {
                    Ok(()) => File::open(directory)?.sync_all()?,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        use std::os::unix::fs::MetadataExt;
                        let a = retained.metadata()?;
                        let b = alias.symlink_metadata()?;
                        if (a.dev(), a.ino()) != (b.dev(), b.ino()) { return Err("conflicting Panel custody journal".into()); }
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            if let Some(clock) = timing.as_deref_mut() { clock.execution_finished(); }
            // A mismatch must be actionable even before the approval slot.
            // Retain the matching replay before rechecking the signing clock.
            original_window::require_follow(state, online, reference,
                clock.earliest_blue.ok_or("missing G14 candidate Blue")?, intake_daa, false).await?;
            let fast_journal = if registration.fast_final.is_some() {
                let responsibility_pin=responsibility.as_ref().map(|(liability,owner,fee)|
                    -> Result<serde_json::Value,Box<dyn std::error::Error>> {
                    Ok(serde_json::json!({"contract":hex(&liability.message(&panel.verification_key,&owner.verification_key)),
                        "fee":packet_journal::funding_pin(fee)?,"owner":kaspa_hashes::blake2b_512_address_payload(owner.verification_key.as_slice())}))
                }).transpose()?;
                let scope=serde_json::json!({"network":Hash64::from_bytes(chain),"registration":Hash64::from_bytes(registration.key),
                    "slot":request.slot,"role":"panel","worker":kaspa_hashes::blake2b_512_address_payload(panel.verification_key.as_slice())});
                let authority=serde_json::json!({"params":params.consensus_params_id(),"schedule":params.consensus_schedule_id(),
                    "cycle":registration.fast_final,"claim":reference.claim,"original":original.hash(),"duty":hex(&draw.duty),
                    "body":hex(&borsh::to_vec(&body)?),"close":close.hash(),"certificate":cert.certificate(),
                    "deadline":approval_end,"responsibility":responsibility_pin,
                    "fees":[packet_journal::funding_pin(&reply_fee)?,packet_journal::funding_pin(&reference_fee)?]});
                Some((scope,authority))
            } else { None };
            let create_packet = || -> Result<serde_json::Value,Box<dyn std::error::Error>> {
            let _writer = crate::writer::lease(params)?;
            let sig = retained_panel_approval(&panel_seed, &draw.duty, &panel)?;
            let replies = [(&panel.verification_key, &sig)];
            let marker = Hash64::from_bytes(panel_reply_commitment(&draw.duty, &draw.selected, &replies)?);
            let terms = G14PacketTerms { claim: reference.claim, marker, deadline_exclusive: approval_end };
            let mut transactions = vec![fund(&config, reply_fee, encode_panel_replies(&replies))?,
                fund(&config, reference_fee, reference.encode().to_vec())?];
            if let Some((liability, owner, fee)) = responsibility {
                use kaspa_consensus_core::palw_bmr1_consent::DOMAIN;
                let message = liability.message(&panel.verification_key, &owner.verification_key);
                let panel_signature = ml_dsa_87::sign(&panel.signing_key, &message, DOMAIN, randomness()?)
                    .map_err(|_| "G14 liability signature")?;
                let owner_signature = ml_dsa_87::sign(&owner.signing_key, &message, DOMAIN, randomness()?)
                    .map_err(|_| "G14 Bond owner consent")?;
                let mut payload=liability.payload(&panel.verification_key,&panel_signature,&owner_signature);
                if let Some(cycle)=registration.fast_final {
                    use kaspa_consensus_core::palw_tb1::fast_court_consent::{DutyTermsV1,DutyRoleV1,DOMAIN};
                    let duty=DutyTermsV1::new(cycle,Hash64::from_bytes(registration.key),reference.claim,DutyRoleV1::Panel,liability.actor,
                        liability.bond,liability.lot,liability.cap,&payload)?;
                    let approval=ml_dsa_87::sign(&panel.signing_key,&duty.message(),DOMAIN,randomness()?).map_err(|_|"FastCourt PANEL ms approval")?;
                    let consent=ml_dsa_87::sign(&owner.signing_key,&duty.message(),DOMAIN,randomness()?).map_err(|_|"FastCourt PANEL owner ms consent")?;
                    payload=duty.wrap(&payload,&[&approval,&consent])?;
                }
                transactions.push(fund(&config,fee,payload)?);
            }
            Ok(serde_json::json!({"claim":reference.claim,"body":body,"answer":answer,"retainedReplay":retained,"jobTokenIds":ids,
                "marker":marker,"g14Approval":terms,"transactions":transactions}))
            };
            if let Some((scope,authority))=fast_journal { packet_journal::once_checked(|| crate::writer::lease(params), directory,&scope,&authority,create_packet)? }
            else { let _writer = crate::writer::lease(params)?; create_packet()? }
        }
    };
    Ok(serde_json::json!({"point":point.block,"close":close.hash(),"certificate":cert.certificate(),"slot":request.slot,
        "attempt":hex(&attempt),"descriptor":descriptor,"registrationKey":Hash64::from_bytes(registration.key),
        "difficultySnapshot":registration.difficulty,"targetHex":hex(&registration.target),
        "ticketQualifiedPanel":registration.ticket_qualified_panel,"result":packet}))
}

/// Prepare both carriers for inclusion together under the enrolled public committee.
pub fn propose(
    params: &Params,
    state: &PalwChainStateV2,
    candidate_path: &Path,
    request_path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("{}", prepare_proposal(params, state, candidate_path, request_path)?);
    Ok(())
}

pub fn prepare_proposal(
    params: &Params, state: &PalwChainStateV2, candidate_path: &Path, request_path: &Path,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let daa = state.last_point().ok_or("missing selected parent")?.daa_score;
    prepare_proposal_at(params, state, daa, candidate_path, request_path)
}

/// Validate the supplied definition against the selected registration before signing any carrier or vote.
pub(crate) fn check_candidate_disclosure(
    proposal: &kaspa_consensus_core::palw_tb1::mad2_admission::AdmissionProposal,
    state: &PalwChainStateV2, wire: &[u8], params: &Params, daa: u64, tokenizer: Option<Hash64>,
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(expected) = tokenizer
        && state.tir_class_v1(&proposal.model).is_none_or(|row| row.tokenizer_id != expected)
    {
        return Err("candidate tokenizer differs from the selected TIR registration".into());
    }
    kaspa_consensus_core::palw_tb1::mad2_admission::registration::open_registered_hex64(proposal, state, wire, params, daa)
        .ok_or("selected proposal does not bind the supplied HEX64 definition")?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProposalCandidate {
    network: String,
    class_id: Hash64,
    inventory_root: Hash64,
    tokenizer_id: Option<Hash64>,
    descriptor: Hash64,
    program_disclosure_hex: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProposalRequest {
    proposal_id: Hash64,
    deadline_exclusive: u64,
    measurement_ref: Option<Hash64>,
    fees: [Funding; 2],
    #[serde(default)]
    canonical_work: Option<canonical_work::Request>,
}


pub fn inspect_proposal_candidate(bytes: &[u8], network: &str) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(candidate) = parse_fresh_candidate(bytes)? {
        if candidate.network != network { return Err("model candidate network differs from input plan".into()); }
        return Ok(());
    }
    let candidate: ProposalCandidate = serde_json::from_slice(bytes)?;
    if candidate.network != network { return Err("model candidate network differs from input plan".into()); }
    Ok(())
}

pub fn inspect_proposal_request(bytes: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let request: ProposalRequest = serde_json::from_slice(bytes)?;
    let mut inputs = std::collections::HashSet::new();
    for fee in request.fees.iter().chain(request.canonical_work.as_ref().map(|work| &work.disclosure_fee)) {
        fee.inspect_payer(&mut inputs)?;
    }
    Ok(())
}

pub fn prepare_proposal_at(
    params: &Params, state: &PalwChainStateV2, intake_daa: u64, candidate_path: &Path, request_path: &Path,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{
        palw_canonical_ccu_v1::admission::ModelAdmissionPacketTermsV1,
        palw_qf1::ReadoutMetadata,
        palw_state_v2::Qf1TerminalUpdate,
        palw_tb1::mad2_admission::{AdmissionProposal, registration},
        palw_tir_container_v1::palw_tir_bound_container_v1,
        tx::Transaction,
    };

    let point = state.last_point().ok_or("missing selected parent")?;
    let bytes = read(candidate_path, 1 << 20)?;
    let request: ProposalRequest = serde_json::from_slice(&read(request_path, 64 << 10)?)?;
    if let Some(candidate) = parse_fresh_candidate(&bytes)? {
        return fresh::prepare(params, state, intake_daa, candidate, request);
    }
    let candidate: ProposalCandidate = serde_json::from_slice(&bytes)?;
    let mut fees = Vec::from(request.fees);
    if let Some(work) = &request.canonical_work { fees.push(work.disclosure_fee.clone()); }
    check_fee_inputs(state, &fees)?;
    if candidate.network != params.net.to_string() || request.deadline_exclusive <= intake_daa {
        return Err("expected a candidate for the selected network and a future deadline".into());
    }
    if !registration::registered_hex64_active(params, intake_daa) {
        return Err("registered HEX64 admission is inactive on the selected network".into());
    }
    state.preflight_model_addition(params, candidate.class_id, intake_daa)?;
    let authority = state.mad2_admission_authority().ok_or("MAD2 authority is not enrolled")?;
    let bound = palw_tir_bound_container_v1(state, candidate.class_id).ok_or("class has no bound container")?;
    let mut wire = vec![0; candidate.program_disclosure_hex.len() / 2];
    if !candidate.program_disclosure_hex.len().is_multiple_of(2) { return Err("odd HEX64 disclosure length".into()); }
    faster_hex::hex_decode(candidate.program_disclosure_hex.as_bytes(), &mut wire)?;
    let mut proposal = AdmissionProposal {
        proposal_id: request.proposal_id,
        model: candidate.class_id,
        artifact_root: candidate.inventory_root,
        registration_ref: registration::hex64_registration_ref(candidate.class_id, candidate.inventory_root, bound.container_root, &wire),
        readout: ReadoutMetadata { manifest: bound.container_root, final_norm: u16::MAX, scales: [Hash64::default(); kaspa_consensus_core::palw_qf1::ROLES] },
        descriptor: candidate.descriptor,
        kernel_contract: registration::active_kernel(params, intake_daa).ok_or("inactive TIR kernel")?,
        measurement_ref: request.measurement_ref,
        policy: authority.policy,
        policy_version: authority.version,
        generation: state.next_admission_generation(candidate.class_id, intake_daa).ok_or("model cannot open a new generation")?,
        deadline_exclusive: request.deadline_exclusive,
    };
    // Authenticate the original descriptor before replacing its registration hash
    // with the exact canonical-work wrapper in this new BFT generation.
    check_candidate_disclosure(&proposal, state, &wire, params, intake_daa, candidate.tokenizer_id)?;
    let canonical = request.canonical_work.as_ref().map(|work|
        canonical_work::derive(params, state, intake_daa, &proposal, &wire, work)).transpose()?;
    if let Some(work) = &canonical { proposal.registration_ref = work.body.registration_ref(); }
    if state.effective_admission_at_cut(proposal.model, intake_daa, params.palw_current_protocol_cut()).is_some_and(|decision| {
        decision.yes && decision.proposal.descriptor == proposal.descriptor
            && decision.proposal.registration_ref == proposal.registration_ref && decision.proposal.kernel_contract == proposal.kernel_contract
    }) {
        return Err("selected state already has an effective YES for this exact model definition".into());
    }
    let config = Config::new(params.clone());
    let mut disclosure = registration::HEX64_TAG.to_vec();
    disclosure.extend_from_slice(&wire);
    let mut payloads = vec![proposal.evidence_payload()?, disclosure];
    if let Some(work) = &canonical { payloads.push(work.body.payload()?); }
    let fee_quote = if canonical.is_some() { Some(canonical_work::quote_group(&config, &fees, &payloads)?) } else { None };
    let transactions = fees.into_iter().zip(payloads).map(|(fee, payload)| fund(&config, fee, payload)).collect::<Result<Vec<_>, _>>()?;
    let native = transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>()?;
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    // The registered class and the complete optional CCU disclosure are checked
    // by the same native opening issuer used during ordinary block acceptance.
    let (marker, update) = state.common_admission_update(&native, network.as_bytes(), intake_daa, params, |_, _| false)
        .ok_or("proposal or disclosure rejected at the selected parent")?;
    if marker != proposal.commitment(authority) { return Err("unexpected proposal commitment".into()); }
    if canonical.is_some() && !matches!(update, Qf1TerminalUpdate::CommonOpening(_, registration::RegistrationOpening::CanonicalWork(_))) {
        return Err("canonical disclosure did not produce the native model-work opening".into());
    }
    let mut report = serde_json::json!({"point":point.block,"selectedParent":point.block,"reviewDaa":intake_daa,"proposalId":proposal.proposal_id,"descriptor":proposal.descriptor,
        "transactionIds":native.iter().map(Transaction::id).collect::<Vec<_>>(),"generation":proposal.generation,"deadlineExclusive":proposal.deadline_exclusive,"commitment":Hash64::from_bytes(marker),
        "transactions":transactions});
    if let Some(work) = canonical {
        let terms = ModelAdmissionPacketTermsV1 { version: 1, profile: work.body.network_profile, commitment: Hash64::from_bytes(marker) };
        terms.check_group(params, &native, intake_daa)?;
        report["modelAdmission"] = serde_json::to_value(terms)?;
        report["canonicalWork"] = work.report;
        report["feeQuote"] = fee_quote.ok_or("missing canonical model fee preflight")?;
    }
    Ok(report)
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Funding {
    pub point: TransactionOutpoint,
    pub output: kaspa_rpc_core::RpcTransactionOutput,
    pub accepting_daa: u64,
    payer_seed: PathBuf,
    fee_cap: u64,
}

impl Funding {
    pub fn approved_fee_cap(&self)->u64 {self.fee_cap}
    /// Check the local fee authority without signing or consulting a selected ledger.
    pub fn inspect_payer(&self, spent: &mut std::collections::HashSet<TransactionOutpoint>) -> Result<(), Box<dyn std::error::Error>> {
        let key = ml_dsa_87::generate_key_pair(seed(&self.payer_seed)?);
        let payload = kaspa_hashes::blake2b_512_address_payload(key.verification_key.as_ref());
        if self.output.script_public_key != kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&payload.as_bytes()) {
            return Err("authorized fee output differs from payer key".into());
        }
        if !spent.insert(self.point) { return Err("initial authorizations reuse one fee input".into()); }
        Ok(())
    }

    /// Reconstruct the exact fee envelope without signing. The caller verifies
    /// both the initial result and a retained result against this preparation.
    pub fn prepare_holder_payment(&self, config: &Config, payload: Vec<u8>)
        -> Result<kaspa_pq_validator_core::palw_carrier::PreparedFeeCarrier, Box<dyn std::error::Error>>
    {
        self.prepare_holder_payment_with_quote(config, payload).map(|(prepared, _)| prepared)
    }

    pub fn prepare_holder_payment_with_quote(&self, config: &Config, payload: Vec<u8>)
        -> Result<(kaspa_pq_validator_core::palw_carrier::PreparedFeeCarrier, kaspa_pq_validator_core::palw_carrier::CarrierFeeQuote),
            Box<dyn std::error::Error>>
    {
        let key = ml_dsa_87::generate_key_pair(seed(&self.payer_seed)?);
        let entry = UtxoEntry::new(self.output.value, self.output.script_public_key.clone(), self.accepting_daa, false);
        Ok(kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier_with_quote(
            config, &key.verification_key, self.point, &entry, payload, self.fee_cap,
        )?)
    }

    /// Apply the separately approved operation ceiling as well as the payer's limit.
    pub fn with_fee_ceiling(mut self, ceiling: u64) -> Self {
        self.fee_cap = self.fee_cap.min(ceiling);
        self
    }
}

pub fn read(path: &std::path::Path, cap: usize) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(cap as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > cap {
        return Err("paid input exceeds byte limit".into());
    }
    Ok(bytes)
}

pub fn seed(path: &std::path::Path) -> Result<[u8; 32], Box<dyn std::error::Error>> {
    // Existing paid fixtures supply raw seeds. Operator key files use the CLI's hex format.
    if std::fs::metadata(path)?.len() == 32 {
        return read(path, 32)?.try_into().map_err(|_| "expected a 32-byte signing seed".into());
    }
    Ok(misaka_palw_remote::tb1_exposure::common_keys::read_operator_seed(path)?)
}

pub fn randomness() -> std::io::Result<[u8; 32]> {
    let mut bytes = [0; 32];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub fn fund(config: &Config, funding: Funding, bytes: Vec<u8>) -> Result<kaspa_rpc_core::RpcTransaction, Box<dyn std::error::Error>> {
    fund_with_minimum(config,funding,bytes,0)
}

pub fn fund_with_minimum(config:&Config,funding:Funding,bytes:Vec<u8>,minimum:u64)->Result<kaspa_rpc_core::RpcTransaction,Box<dyn std::error::Error>> {
    let _writer = crate::writer::lease(config)?;
    let payer=ml_dsa_87::generate_key_pair(seed(&funding.payer_seed)?);
    let entry=UtxoEntry::new(funding.output.value,funding.output.script_public_key,funding.accepting_daa,false);
    let mut tx=kaspa_pq_validator_core::palw_carrier::fund_holder_carrier_at_least(config,&payer,funding.point,&entry,bytes,funding.fee_cap,minimum)?;
    tx.finalize();
    Ok(kaspa_rpc_core::RpcTransaction::from(&tx))
}

/// Validate the selected cohort's signed Ready for the prospective carrier window.
pub fn prepare_tb1_ready(
    params: &Params, state: &PalwChainStateV2, parent_blue: u64, purpose: &str, signed_ready: &std::path::Path, input: Funding,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let blue = parent_blue.checked_add(1).ok_or("no blue score after selected parent")?;
    let daa = state.last_point().ok_or("missing selected point")?.daa_score;
    prepare_tb1_ready_at(params, state, blue, daa, purpose, signed_ready, input)
}

pub fn prepare_tb1_ready_at(
    params: &Params, state: &PalwChainStateV2, blue: u64, daa: u64, purpose: &str, signed_ready: &std::path::Path, input: Funding,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    use kaspa_consensus_core::palw_tb1::{
        ready_carrier::{COMMON_READY_PACKET_BYTES, check_common_ready_packet_at},
        rebootstrap::RecoveryPurpose, vss_public::successor_ready::CommonVssEpoch,
    };
    let point = state.last_point().ok_or("missing selected point")?;
    if !params.palw_tb1_common_roles_active_at(daa) || state.bond(&PalwBondKeyV2(input.point)).is_some() {
        return Err("Ready funding requires active common duties and a separate fee UTXO".into());
    }
    let epoch = CommonVssEpoch::from_state(state)?.ok_or("missing common operational keys")?;
    let purpose = RecoveryPurpose::ORDERED.into_iter().find(|p| p.name() == purpose).ok_or("invalid TB1 purpose")?;
    if !kaspa_consensus_core::palw_tb1::vss_public::funding::can_fund_public_phase(&epoch.plan, purpose, 3, (blue, daa)) {
        return Err("Ready candidate exceeds the common preparation window".into());
    }
    let payload = read(signed_ready, COMMON_READY_PACKET_BYTES)?;
    let (dealer, holder) = check_common_ready_packet_at(&payload, &epoch, purpose, blue)
        .ok_or("invalid common Ready packet, signer or inclusion window")?;
    let amount = input.output.value;
    let tx = fund(&Config::new(params.clone()), input, payload)?;
    let native = kaspa_consensus_core::tx::Transaction::try_from(tx.clone())?;
    let change = native.outputs.first().ok_or("missing Ready change")?.value;
    let fee = amount.checked_sub(change).ok_or("invalid Ready change")?;
    Ok(serde_json::json!({"point":point.block,"assignment":epoch.assignment,"round":epoch.round_ref(purpose),
        "purpose":purpose.name(),"dealer":dealer,"holder":holder,"transactionId":native.id(),"feeSompi":fee,"transactions":[tx]}))
}

/// Sign the selected TB1 seat's key binding and fund it with a separate fee output.
pub fn prepare_tb1_key_binding(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8,
    owner: &std::path::Path, custody: &std::path::Path, funding: Funding,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    prepare_tb1_key_binding_for(params, state, assignment, seat, owner, custody, funding, None)
}

pub fn prepare_tb1_key_binding_for(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8,
    owner: &std::path::Path, custody: &std::path::Path, funding: Funding, terms: Option<Hash64>,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    prepare_tb1_key_binding_with_proposal(params, state, assignment, seat, owner, custody, funding, terms, None, None)
}

pub fn prepare_tb1_key_binding_with_proposal(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8,
    owner: &std::path::Path, custody: &std::path::Path, funding: Funding, terms: Option<Hash64>,
    proposal: Option<&kaspa_consensus_core::palw_tb1::split_contract::default_schedule::DefaultScheduleProposal>,
    source: Option<&PalwChainStateV2>,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    fund_tb1_binding(params, state, assignment, seat, funding, proposal.is_some(), || {
        misaka_palw_remote::tb1_exposure::common_keys::sign_common_role_keys_with_proposal(
            params, state, assignment, seat, owner, custody, terms, proposal, source,
        )
    })
}

pub fn prepare_tb1_key_binding_from_proofs(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8,
    owner: &std::path::Path, owner_journal: &std::path::Path, proofs: &[u8], funding: Funding,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    prepare_tb1_key_binding_from_proofs_for(params, state, assignment, seat, owner, owner_journal, proofs, funding, None)
}

pub fn prepare_tb1_key_binding_from_proofs_for(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8,
    owner: &std::path::Path, owner_journal: &std::path::Path, proofs: &[u8], funding: Funding, terms: Option<Hash64>,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    prepare_tb1_key_binding_from_proofs_with_proposal(
        params, state, assignment, seat, owner, owner_journal, proofs, funding, terms, None, None,
    )
}

pub fn prepare_tb1_key_binding_from_proofs_with_proposal(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8,
    owner: &std::path::Path, owner_journal: &std::path::Path, proofs: &[u8], funding: Funding, terms: Option<Hash64>,
    proposal: Option<&kaspa_consensus_core::palw_tb1::split_contract::default_schedule::DefaultScheduleProposal>,
    source: Option<&PalwChainStateV2>,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    fund_tb1_binding(params, state, assignment, seat, funding, proposal.is_some(), || {
        misaka_palw_remote::tb1_exposure::common_keys::authorize_common_role_key_proofs_with_proposal(
            params, state, assignment, seat, owner, owner_journal, proofs, terms, proposal, source,
        )
    })
}

pub fn prepare_carried_tb1_key_binding(
    params: &Params, view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    child: &kaspa_consensus_core::header::Header, assignment: Hash64, seat: u8,
    owner: &std::path::Path, directory: &std::path::Path, proofs: Option<&[u8]>, funding: Funding, terms: Option<Hash64>,
    proposal: Option<&kaspa_consensus_core::palw_tb1::split_contract::default_schedule::DefaultScheduleProposal>,
    source: Option<&PalwChainStateV2>,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    fund_tb1_binding(params, &view.state, assignment, seat, funding, proposal.is_some(), || {
        misaka_palw_remote::tb1_exposure::common_keys::sign_carried_role_keys(
            params, view, child, assignment, seat, owner, directory, proofs, terms, proposal, source,
        )
    })
}

/// Price the actual fixed-size binding envelope and named input without reading a key or making a signature.
pub fn quote_tb1_key_binding(
    params: &Params, state: &PalwChainStateV2, funding: &Funding, has_proposal: bool,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    quote_binding(params, state, None, funding, has_proposal)
}

/// Selected duty review, including the funded control contract before opening any signing journal.
pub fn quote_selected_tb1_key_binding(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, funding: &Funding, has_proposal: bool,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    quote_binding(params, state, Some(assignment), funding, has_proposal)
}

fn quote_binding(
    params: &Params, state: &PalwChainStateV2, assignment: Option<Hash64>, funding: &Funding, has_proposal: bool,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    use kaspa_consensus_core::palw_tb1::{common_keys::{PAYLOAD_LEN, SCHEDULE_PAYLOAD_LEN, TAG, SCHEDULE_TAG}, common_role::funded};
    if state.bond(&PalwBondKeyV2(funding.point)).is_some() { return Err("use a separate fee UTXO outside registered bonds".into()); }
    let mut packet = vec![0; if has_proposal { SCHEDULE_PAYLOAD_LEN } else { PAYLOAD_LEN }];
    packet[..8].copy_from_slice(if has_proposal { SCHEDULE_TAG } else { TAG });
    let entry = UtxoEntry::new(funding.output.value, funding.output.script_public_key.clone(), funding.accepting_daa, false);
    let quote = kaspa_pq_validator_core::palw_carrier::quote_holder_carrier(
        &Config::new(params.clone()), funding.point, &entry, &packet, funding.fee_cap, 0,
    )?;
    if let Some(id) = assignment
        && funded::active(params, state.last_point().ok_or("missing selected ROLE state")?.daa_score)
        && state.tb1_role_key_lock(id)?.is_some()
        && !funded::quote_fits(params, &packet, quote.compute_mass, quote.transient_mass, quote.storage_mass) {
        return Err("elected ROLE key does not fit the approved carrier limits".into());
    }
    Ok(serde_json::json!({"fundingOutpoint":funding.point,"payloadBytes":packet.len(),"feeSompi":quote.fee_sompi,
        "feeCapSompi":funding.fee_cap,"changeSompi":quote.change_sompi,"computeMass":quote.compute_mass,
        "transientMass":quote.transient_mass,"storageMass":quote.storage_mass,"signatures":0,"fundsCommitted":false}))
}

fn fund_tb1_binding(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8, funding: Funding, has_proposal: bool,
    authorize: impl FnOnce() -> Result<Vec<u8>, Box<dyn std::error::Error>>,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    if state.bond(&kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(funding.point)).is_some() {
        return Err("use a separate fee UTXO outside registered bonds".into());
    }
    let quote = quote_selected_tb1_key_binding(params, state, assignment, &funding, has_proposal)?;
    let entry = UtxoEntry::new(funding.output.value, funding.output.script_public_key.clone(), funding.accepting_daa, false);
    let point = state.last_point().ok_or("missing selected TB1 state")?;
    let input = funding.point;
    let amount = funding.output.value;
    let wire = { let _writer = crate::writer::lease(params)?; authorize()? };
    if wire.len() != quote["payloadBytes"].as_u64().ok_or("missing binding quote extent")? as usize {
        return Err("authorized TB1 binding differs from its unsigned fee quote".into());
    }
    let transaction = fund(&Config::new(params.clone()), funding, wire)?;
    let tx = kaspa_consensus_core::tx::Transaction::try_from(transaction.clone())?;
    if !kaspa_consensus_core::palw_tb1::common_role::funded::permits(params, state, point.daa_score, &tx,
        |p| (*p == input).then_some(entry))? {
        return Err("funded ROLE key differs from the selected carrier limits".into());
    }
    let change = tx.outputs.first().ok_or("missing TB1 binding change")?.value;
    let fee = amount.checked_sub(change).ok_or("invalid TB1 binding change")?;
    if Some(fee) != quote["feeSompi"].as_u64() { return Err("signed TB1 binding differs from its unsigned fee quote".into()); }
    Ok(serde_json::json!({"point":point.block, "assignment":assignment, "seat":seat, "fundingOutpoint":input,
                          "feeSompi":fee, "transactionId":tx.id(), "transactions":[transaction]}))
}

pub fn check_moe3_funding_source(
    params: &kaspa_consensus_core::config::params::Params, state: &PalwChainStateV2, source: &kaspa_consensus_core::block::Block,
    reference: kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference, accepted: Hash64,
) -> Result<(), Box<dyn std::error::Error>> {
    let point = state.last_point().ok_or("missing selected point for MOE3 source")?;
    // Rule E's selected source header commits the preceding state. The caller
    // pins that carriage before staging; the node rechecks at the child DAA.
    let committed = kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2::of(state, params)
        .ok_or("missing source state opening")?.committed_root();
    if committed != source.header.palw_state_root || !source.header.direct_parents().contains(&point.block)
        || state.moe3_template_original(reference, source.header.daa_score, params.palw_current_protocol_cut())? != accepted
    {
        return Err("MOE3 source, selected Original, signed plan or fee inputs differ".into());
    }
    check_source_subsidy(params, state, source, reference)
}

/// Re-evaluate the source reservation and Court decision at the proposed
/// settlement DAA. The dedicated subsidy script is priced at its own block.
pub fn check_moe3_award_window(
    params: &Params, state: &PalwChainStateV2, source: &kaspa_consensus_core::block::Block,
    job: Moe2AwardReference, original: Hash64, award_daa: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    check_moe3_funding_source(params, state, source, job, original)?;
    if award_daa < source.header.daa_score
        || (award_daa != source.header.daa_score
            && state.moe3_template_original(job, award_daa, params.palw_current_protocol_cut())? != original) {
        return Err("MOE3 settlement candidate differs from the funded Original or source clock".into());
    }
    Ok(())
}

pub fn check_source_subsidy(
    params: &Params, state: &PalwChainStateV2, source: &kaspa_consensus_core::block::Block, reference: Moe2AwardReference,
) -> Result<(), Box<dyn std::error::Error>> {
    if !has_source_subsidy(params, state, source, reference)? {
        return Err("source coinbase lacks a subsidy dedicated to this job".into());
    }
    Ok(())
}

pub fn has_source_subsidy(
    params: &Params, state: &PalwChainStateV2, source: &kaspa_consensus_core::block::Block, reference: Moe2AwardReference,
) -> Result<bool, Box<dyn std::error::Error>> {
    use kaspa_consensus::processes::coinbase::CoinbaseManager;
    let coinbase = source.transactions.first().filter(|tx| tx.is_coinbase()).ok_or("missing source coinbase")?;
    let data = CoinbaseManager::new(params.coinbase_payload_script_public_key_max_len, params.max_coinbase_payload_len,
        params.deflationary_phase_daa_score, params.pre_deflationary_phase_base_subsidy, params.target_time_per_block_history())
        .deserialize_coinbase_payload(&coinbase.payload)?;
    Ok(data.subsidy > 0 && data.miner_data.script_public_key == state.moe3_source_script(
        params.genesis.hash, reference, params.moe3_market_burn_active(source.header.daa_score)))

}

pub fn accepted_body(file: &std::path::Path, cap: usize) -> Result<kaspa_consensus_core::block::Block, Box<dyn std::error::Error>> {
    let rpc: kaspa_rpc_core::RpcBlock = serde_json::from_slice(&read(file, cap)?)?;
    let block: kaspa_consensus_core::block::Block = rpc.try_into()?;
    kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, block.hash())
        .map_err(|error| format!("paid trial cannot authenticate the retained header and body: {error:?}"))?;
    Ok(block)
}

pub fn hex(bytes: &[u8]) -> String {
    faster_hex::hex_string(bytes)
}

#[cfg(test)]
mod miner_funding_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn award_clock_uses_the_original_opening_before_any_signing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("award.json");
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&[1; 64]);
        let fee = |i| json!({"point":TransactionOutpoint::new(Hash64::from_u64_word(i), 0),
            "output":{"value":100, "scriptPublicKey":script}, "accepting_daa":1,
            "payer_seed":dir.path().join("absent"), "fee_cap":3});
        let mut request = json!({"slot":0, "operation":{"stage":"award", "job_token_ids":[1, 513],
            "fees":[fee(1), fee(2), fee(3)]}});
        std::fs::write(&file, request.to_string()).unwrap();
        let authorization = AssignmentClaimAuthorization::load(&file).unwrap();
        assert_eq!(authorization.award_disclosure().unwrap(), [1, 0, 0, 0, 1, 2, 0, 0]);
        request["job"] = json!("conflicting-job");
        std::fs::write(&file, request.to_string()).unwrap();
        assert!(AssignmentClaimAuthorization::load(&file).unwrap().award_disclosure().is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(SourceAuthority::temporarily_unavailable(&AwardExportPending));
    }

    #[test]
    fn public_request_uses_distinct_fee_inputs_and_native_opening_coordinates() {
        let claim = Hash64::from_u64_word(3);
        let point = |i| TransactionOutpoint::new(Hash64::from_u64_word(i), 0);
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&[1; 64]);
        let funding = |i| json!({"point":point(i),"output":{"value":5_000_000_000u64,"scriptPublicKey":script},
            "accepting_daa":1,"payer_seed":"unused","fee_cap":100_000_000});
        let request: Request = serde_json::from_value(json!({"slot":0,"operation":{"stage":"material_request",
            "claim":claim,"openings":[{"tree":"trace","index":3,"tile":4}],"fees":[funding(1),funding(1)]}})).unwrap();
        let Operation::MaterialRequest { original_block: SourceBody::Discover, openings, fees, .. } = request.operation else { panic!() };
        assert_eq!(openings[0].wire_index(), Some((3u64 << 32) | 4));
        assert!(check_stage_inputs(&PalwChainStateV2::genesis(), &fees, None).is_err());
    }

    #[test]
    fn merge_candidate_alone_cannot_expire_a_paid_original() {
        assert!(PanelClockWait::new(98, (99, 30), 100).is_none());
        let wait = PanelClockWait::new(98, (100, 30), 100).unwrap();
        assert!(PanelClockWait::new(98, (104, 30), 100).is_some());
        assert!(PanelClockWait::new(99, (100, 30), 100).is_none());
        assert!(PanelClockWait::new(u64::MAX, (u64::MAX, 30), u64::MAX).is_none());
        let reason: Box<dyn std::error::Error> = wait.into();
        assert!(reason.is::<PanelClockWait>());
        assert!(!reason.is::<MiningTemporarilyPaused>());
    }

    #[test]
    fn panel_clock_wait_preserves_used_slot_expiry_and_funding_errors() {
        let wait = PanelClockWait::new(98, (100, 30), 100).unwrap();
        assert_eq!(wait.check(29..31, |blue| {
            assert_eq!(blue, 99);
            Err("QF1 PANEL slot already has an Original")
        }, |_| panic!("used slot")), Err("QF1 PANEL slot already has an Original"));
        assert_eq!(wait.check(29..30, |_| Ok(()), |_| panic!("expired DAA")), Err("Original intake closed"));
        assert_eq!(wait.check(31..32, |_| Ok(()), |_| panic!("before DAA opening")), Err("Original intake closed"));
        for error in ["missing producer consent", "wrong winner funding", "inactive model"] {
            assert_eq!(wait.check(29..31, |_| Ok(()), |daa| {
                assert_eq!(daa, 30);
                Err(error)
            }), Err(error));
        }
        assert_eq!(wait.check(29..31, |_| Ok(()), |_| Ok(())), Ok(()));
    }

    #[test]
    fn mining_pause_is_rechecked_only_inside_the_original_winner_window() {
        for (winner, daa) in [(false, 30), (true, 29), (true, 32), (true, 33)] {
            assert!(!paused_window(winner, 30..32, daa, || panic!("ineligible registration")));
        }
        assert!(paused_window(true, 30..32, 30, || true));
        assert!(paused_window(true, 30..32, 31, || true));
        // A release or a different decision must fall through to ordinary checks.
        assert!(!paused_window(true, 30..32, 31, || false));
        let pause: Box<dyn std::error::Error> = MiningTemporarilyPaused.into();
        assert!(pause.is::<MiningTemporarilyPaused>());
        assert!(!pause.is::<CandidateTipChanged>());
        let closed: Box<dyn std::error::Error> = "Original intake closed".into();
        assert!(!closed.is::<MiningTemporarilyPaused>());
    }

    #[test]
    fn paid_inference_requires_the_reviewed_sink_blue_and_daa() {
        let clock = InclusionClock { earliest_blue: Some(44), daa: 30 };
        let sink = Hash64::from_u64_word(1);
        let review_at = |observed| check_candidate_sink(sink, observed).map(|()| (44, 30));
        clock.check_inference_clock(review_at(sink)).unwrap();
        for review in [Ok((45, 30)), Ok((44, 31)), Ok((43, 29)), review_at(Hash64::from_u64_word(2))] {
            assert!(clock.check_inference_clock(review).unwrap_err().is::<CandidateTipChanged>());
        }
        let unavailable = clock.check_inference_clock(Err("template unavailable".into())).unwrap_err();
        assert!(!unavailable.is::<CandidateTipChanged>());
        assert_eq!(unavailable.to_string(), "template unavailable");
    }

    #[test]
    fn supplier_lot_keeps_fixed_authority_and_resolves_only_explicit_unsigned_requests() {
        let next: SupplierLot = serde_json::from_value(json!("next_selected")).unwrap();
        let fixed: SupplierLot = serde_json::from_value(json!(2)).unwrap();
        assert_eq!(next.resolve(1, false), Ok(2));
        assert_eq!(fixed.resolve(1, false), Ok(2));
        assert_eq!(next.resolve(2, false), Ok(3));
        assert_eq!(next.resolve(7, false), Ok(8));
        assert!(fixed.resolve(2, false).is_err());
        assert!(next.resolve(u64::MAX, false).is_err());
        assert!(next.resolve(1, true).is_err());
        assert!(serde_json::from_value::<SupplierLot>(json!("next")).is_err());
        assert!(serde_json::from_value::<SupplierLot>(json!(null)).is_err());
    }

    #[test]
    fn key06_insufficient_fee_cap_does_not_enter_authorization_or_touch_journal() {
        let params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        let state = PalwChainStateV2::genesis();
        let directory = tempfile::tempdir().unwrap();
        let journal = directory.path().join("owner-authorization");
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&[1; 64]);
        let funding: Funding = serde_json::from_value(json!({
            "point":TransactionOutpoint::new(Hash64::from_u64_word(12),1),
            "output":{"value":10_000_000,"scriptPublicKey":script},"accepting_daa":1,
            "payer_seed":directory.path().join("absent-payer-key"),"fee_cap":652_062
        })).unwrap();
        let called = std::cell::Cell::new(false);
        let result = fund_tb1_binding(&params, &state, Hash64::from_u64_word(99), 0, funding, true, || {
            called.set(true);
            std::fs::write(&journal, b"a signature would lock this proposal")?;
            Ok(Vec::new())
        });
        let error = result.unwrap_err().to_string();
        assert!(error.contains("657962") && error.contains("652062"), "{error}");
        assert!(!called.get());
        assert!(!journal.exists());
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[test]
    fn initial_funding_requires_matching_payer_and_single_use() {
        let directory = tempfile::tempdir().unwrap();
        let key_path = directory.path().join("payer");
        std::fs::write(&key_path, [1u8; 32]).unwrap();
        let key = ml_dsa_87::generate_key_pair([1u8; 32]);
        let payload = kaspa_hashes::blake2b_512_address_payload(key.verification_key.as_ref());
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&payload.as_bytes());
        let fee: Funding = serde_json::from_value(json!({"point":TransactionOutpoint::new(Hash64::from_u64_word(1),0),
            "output":{"value":100,"scriptPublicKey":script},"accepting_daa":1,"payer_seed":key_path,"fee_cap":3})).unwrap();
        let mut spent = std::collections::HashSet::new();
        fee.inspect_payer(&mut spent).unwrap();
        assert!(fee.inspect_payer(&mut spent).is_err());
        std::fs::write(&key_path, [2u8; 32]).unwrap();
        spent.clear();
        assert!(fee.inspect_payer(&mut spent).is_err());
        assert!(spent.is_empty());
    }

    #[test]
    fn paid_registration_preserves_original_and_supplier_inputs_and_prices_change() {
        let params = &kaspa_consensus_core::config::params::TESTNET_PARAMS;
        let point = |i| TransactionOutpoint::new(Hash64::from_u64_word(i), 0);
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&[1; 64]);
        let funding = |i| json!({"point":point(i), "output":{"value":5_000_000_000u64,"scriptPublicKey":script},
            "accepting_daa":1,"payer_seed":"payer","fee_cap":100_000_000});
        let mut request = json!({"slot":1, "operation":{"stage":"mine","owner_seed":"owner","producer_seed":"producer",
            "producer_bond":point(9), "fees":[funding(1),funding(2),funding(3)], "supplier":{
                "signer_seed":"supplier","bond":point(10),"lot":1,"principal":1,"maximum_total_fee":100,
                "max_until_exclusive":100,"response_inputs":[point(5),point(6)],"response_fees":[1,1],
                "reuse_response_change":true,"publication_fee":funding(4)}}});
        let parse = |value: &serde_json::Value| MinerAuthorization::from_bytes(Path::new("mine.json"), &serde_json::to_vec(value).unwrap()).unwrap();
        let miner = parse(&request);
        let public = miner.public_funding().unwrap();
        assert_eq!(public.carriers.each_ref().map(|f|f.point), [point(1),point(2),point(3)]);
        assert_eq!(public.publication.unwrap().point, point(4));
        assert_eq!(public.replies, Some([point(5),point(6)]));
        assert_eq!(public.reply_ceiling, 100);
        let state = PalwChainStateV2::genesis();
        assert!(miner.check_registration_funding(&state, [point(11), point(12)]).is_ok());
        for i in [1, 2, 3, 4, 5, 6, 9, 10] {
            assert!(miner.check_registration_funding(&state, [point(i)]).is_err());
        }
        assert!(miner.check_original_mass(params, 300, None).is_ok());
        let masses = kaspa_consensus_core::palw_tb1::winner_capacity::miner_original_carrier_masses(params, 300, true).unwrap();
        // The new annex must fit the original fee authorization itself.
        let mut original_cap = request.clone();
        original_cap["operation"]["fees"][0]["fee_cap"] = json!(kaspa_pq_validator_core::relay_fee_for_compute_mass(masses[0].compute_mass));
        assert!(parse(&original_cap).check_original_mass(params, 300, None).is_ok());
        assert!(parse(&original_cap).check_original_mass(params, 300, Some(1)).is_err());
        let fee = kaspa_pq_validator_core::relay_fee_for_compute_mass(masses[3].compute_mass);
        request["operation"]["supplier"]["publication_fee"]["fee_cap"] = json!(fee - 1);
        assert!(parse(&request).check_original_mass(params, 300, None).is_err());
        request["operation"]["supplier"]["publication_fee"]["fee_cap"] = json!(fee);
        request["operation"]["supplier"]["publication_fee"]["output"]["value"] = json!(fee + 1);
        assert!(parse(&request).check_original_mass(params, 300, None).is_err());
    }
}

#[cfg(test)]
mod approval_retry_tests {
    use super::*;

    #[test]
    fn final_waits_only_for_a_candidate_expiry_with_the_original_reservation_still_open() {
        for (exec, award) in [(20, 24), (24, 20), (20, 20)] {
            let check = |daa| {
                if daa >= award { return Err("award expired"); }
                if daa >= exec { return Err("EXEC expired"); }
                Ok(())
            };
            for candidate in [20, 25] {
                assert_eq!(final_reservation_ready(19, candidate, check), Ok(false));
            }
            // A later template may still use the last eligible DAA.
            assert_eq!(final_reservation_ready(19, 19, check), Ok(true));
            assert_eq!(final_reservation_ready(20, 20, check), Err(check(20).unwrap_err()));
            assert!(final_reservation_ready(20, 25, check).is_err());
            assert!(final_reservation_ready(20, 19, check).is_err());
        }
        for reason in ["missing reservation", "wrong slot", "consumed"] {
            assert_eq!(final_reservation_ready(19, 20, |_| Err(reason)), Err(reason));
        }
    }

    #[test]
    fn pending_court_cannot_extend_the_inclusive_final_deadline() {
        for parent in [19, 20] {
            assert!(pending_final_error(parent, 20).is::<FinalNotReady>());
        }
        assert!(!pending_final_error(21, 20).is::<FinalNotReady>());
    }

    #[test]
    fn court_handoff_is_bound_to_the_accepted_original_block() {
        let dir = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word;
        let path = retain_court_handoff(dir.path(), id(1), id(2), Some(b"first")).unwrap();
        assert_eq!(retain_court_handoff(dir.path(), id(1), id(2), Some(b"first")).unwrap(), path);
        assert!(retain_court_handoff(dir.path(), id(1), id(2), Some(b"different")).is_err());
        let other = retain_court_handoff(dir.path(), id(1), id(3), Some(b"replacement")).unwrap();
        assert_ne!(path, other);
        let request = retain_court_handoff(dir.path(), id(1), id(2), None).unwrap();
        assert_eq!(retain_court_handoff(dir.path(), id(1), id(2), None).unwrap(), request);
        assert_ne!(path, request);
        assert_eq!(std::fs::metadata(request).unwrap().len(), 0);
        assert_eq!(std::fs::read(path).unwrap(), b"first");
    }

    #[test]
    fn tir_challenge_requires_a_local_witness_and_preserves_large_input_for_split_filing() {
        use kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("witness");
        let request = || serde_json::from_value::<Challenge>(serde_json::json!({"relation":"tir_lane","witness":&path})).unwrap();
        std::fs::write(&path, b"PALWHCR2").unwrap();
        assert!(request().disclosure().is_err());
        let mut local = vec![0; 256 * 1024 + 1];
        local[..8].copy_from_slice(b"PALWHCW1");
        std::fs::write(&path, &local).unwrap();
        assert_eq!(request().disclosure().unwrap(), (Qf1TerminalRelation::TirLane, local));
    }

    #[test]
    fn source_body_accepts_existing_paths_and_explicit_block_hashes() {
        let hash = Hash64::from_u64_word(19);
        let parse = serde_json::from_value::<SourceBody>;
        assert!(matches!(parse(serde_json::json!("close.json")), Ok(SourceBody::File(path)) if path == Path::new("close.json")));
        assert!(matches!(parse(serde_json::json!({"block_hash":hash})), Ok(SourceBody::Selected { block_hash }) if block_hash == hash));
        assert!(parse(serde_json::json!({"block_hash":"invalid"})).is_err());
        assert!(parse(serde_json::json!({"block_hash":hash,"path":"other.json"})).is_err());
    }

    #[test]
    fn retry_returns_the_same_signed_reply_and_rejects_another_duty() {
        let directory = tempfile::tempdir().unwrap();
        let seed_path = directory.path().join("panel.seed");
        std::fs::write(&seed_path, [7; 32]).unwrap();
        let panel = ml_dsa_87::generate_key_pair([7; 32]);
        let duty = [9; 64];
        let first = retained_panel_approval(&seed_path, &duty, &panel).unwrap();
        let retry = retained_panel_approval(&seed_path, &duty, &panel).unwrap();
        assert_eq!(first.as_slice(), retry.as_slice());
        let other = [10; 64];
        let wrong_path = directory.path().join(format!("g14-approval-{}", hex(&other)));
        std::fs::write(wrong_path, first.as_slice()).unwrap();
        assert!(retained_panel_approval(&seed_path, &other, &panel).is_err());
        assert!(reserve_panel_result(&seed_path, &duty, false).is_err());
    }
}

#[cfg(test)]
mod retained_replay_test;
