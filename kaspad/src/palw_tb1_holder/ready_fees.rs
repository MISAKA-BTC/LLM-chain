//! An operator may dedicate one existing fee input to each Ready row. This
//! bounds each row to one spend on the selected chain, including after restart.
use super::*;
use super::operation::selected_coin;
#[path = "public_scan.rs"]
mod public_scan;
mod evaluation;
mod approval;
use kaspa_consensus_core::{
    Hash64,
    config::Config,
    palw_carriage::PALW_CARRIAGE_MAX_OPENINGS_PER_CALL,
    palw_state_v2::PalwBondKeyV2,
    palw_tb1::panel_material::PublicOpening,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::tb1_exposure::exec_input::opening_journal;
use misaka_palw_remote::tb1_exposure::exec_input::registered_audit;
use std::collections::HashSet;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Funding {
    material_only_genesis: Option<kaspa_consensus_core::Hash64>,
    maximum_fee_sompi: u64,
    outpoints: [[Option<String>; 4]; 2],
    preparation: Option<PreparationFunding>,
    publication: Option<BatchFunding>,
    panel_close: Option<PanelCloseFunding>,
    panel_material: Option<PanelMaterialFunding>,
    #[serde(default)]
    panel_answers: Vec<PanelAnswerFunding>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PanelMaterialFunding {
    #[serde(default)]
    next_fee_pairs: Vec<[String; 2]>,
    fee_pair_file: Option<FeePairFile>,
    #[serde(default)]
    public_openings: Vec<PublicOpening>,
    history_model: Option<std::path::PathBuf>,
    history_filing_directory: Option<std::path::PathBuf>,
    /// Only an explicitly funded, named local evaluation. No public discovery.
    evaluation_filing_directory: Option<std::path::PathBuf>,
    /// Optional dedicated inputs for two ordered public disclosures, never a filing fallback.
    evaluation_opening_fees: Option<evaluation::openings::Fees>,
    /// Dedicated reply and Original-reference inputs for the assigned seat.
    evaluation_approval_fees: Option<[String; 2]>,
    #[serde(default)]
    public_request: bool,
    #[serde(default)]
    after_public_last_chunk: bool,
    original: Option<kaspa_consensus_core::Hash64>,
    outpoints: [String; 2],
    #[serde(default)]
    end_record: bool,
    #[serde(default)]
    retry_from_change: bool,
}
// The manifest has a separate 4 KiB bound. Each request still uses the
// consensus batch limit and the selected branch's ordinary admission quote.
fn valid_opening_sequence(openings: &[PublicOpening]) -> bool {
    let claim = kaspa_consensus_core::Hash64::default();
    match openings {
        [] => false,
        [_] => PublicOpening::encode_batch(claim, openings).is_some(),
        _ => openings.windows(2).all(|pair| PublicOpening::encode_batch(claim, pair).is_some()),
    }
}

fn opening_source_unavailable(error: &io::Error) -> bool {
    use kaspa_database::prelude::StoreError;
    matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::NotFound)
        || matches!(
            error.get_ref().and_then(|cause| cause.downcast_ref::<StoreError>()),
            Some(StoreError::KeyNotFound(_) | StoreError::LocalResourceUnavailable(_))
        )
}

fn next_opening_batch<T>(
    openings: &[PublicOpening],
    mut quote: impl FnMut(&[PublicOpening]) -> io::Result<Option<T>>,
) -> io::Result<Option<T>> {
    for batch in openings.chunks(PALW_CARRIAGE_MAX_OPENINGS_PER_CALL) {
        if let Some(packet) = quote(batch)? {
            return Ok(Some(packet));
        }
    }
    Ok(None)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PanelAnswerFunding {
    #[serde(default)]
    supplier_contract: bool,
    journal_directory: Option<std::path::PathBuf>,
    journal_model: Option<std::path::PathBuf>,
    retained_generation: Option<std::path::PathBuf>,
    #[serde(default)]
    retry_from_change: bool,
    #[serde(default)]
    discover_original: bool,
    original: Option<kaspa_consensus_core::Hash64>,
    #[serde(default)]
    discover_openings: bool,
    actor: Option<AnswerActor>,
    #[serde(default)]
    next_fee_pairs: Vec<[String; 2]>,
    fee_pair_file: Option<FeePairFile>,
    outpoints: [String; 2],
}

/// One JSON pair per line. The operator authorizes the exact number of
/// pairs and the existing per-transaction cap applies to every listed input.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FeePairFile {
    path: std::path::PathBuf,
    count: u32,
}

fn load_fee_pairs(
    root: &Path,
    inline: &[[String; 2]],
    external: Option<&FeePairFile>,
    parse: &mut impl FnMut(&str) -> io::Result<TransactionOutpoint>,
) -> io::Result<Vec<[TransactionOutpoint; 2]>> {
    use std::io::{BufRead, BufReader};
    let Some(spec) = external else {
        return inline.iter().map(|pair| Ok([parse(&pair[0])?, parse(&pair[1])?])).collect();
    };
    if !inline.is_empty() || spec.count == 0 || spec.path.as_os_str().is_empty() {
        return Err(invalid("expected one nonempty Court fee pair list"));
    }
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(root.join(&spec.path))?;
    // 128 hex characters, a colon and at most ten decimal index digits per outpoint.
    const MAX_LINE: u64 = 2 * (128 + 1 + 10) + 16;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_LINE * u64::from(spec.count) {
        return Err(invalid("incorrect Court funding file extent"));
    }
    let mut reader = BufReader::new(file);
    let mut pairs = Vec::new();
    let mut line = Vec::new();
    for _ in 0..spec.count {
        line.clear();
        (&mut reader).take(MAX_LINE + 1).read_until(b'\n', &mut line)?;
        if line.len() as u64 > MAX_LINE {
            return Err(invalid("oversized fee pair"));
        }
        let pair: [String; 2] = serde_json::from_slice(&line)?;
        pairs.push([parse(&pair[0])?, parse(&pair[1])?]);
    }
    if !reader.fill_buf()?.is_empty() {
        return Err(invalid("unexpected extra fee pairs"));
    }
    Ok(pairs)
}

#[derive(Clone, Copy, Eq, PartialEq, Hash, serde::Deserialize)]
#[serde(untagged)]
enum AnswerActor {
    Fixed(kaspa_consensus_core::Hash64),
    Public(SharedPosition),
    Opening(kaspa_consensus_core::palw_tb1::panel_material::PublicOpening),
}

#[derive(Clone, Copy, Eq, PartialEq, Hash, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum SharedPosition {
    PublicEnd,
    PublicLastChunk,
}

impl AnswerActor {
    fn key(self, original: kaspa_consensus_core::Hash64) -> kaspa_consensus_core::Hash64 {
        use kaspa_consensus_core::palw_tb1::panel_material::PublicEndRecord;
        match self {
            Self::Fixed(actor) => actor,
            Self::Opening(opening) => opening.key(original),
            Self::Public(SharedPosition::PublicEnd) => PublicEndRecord::End.request_key(original),
            Self::Public(SharedPosition::PublicLastChunk) => PublicEndRecord::LastChunk.request_key(original),
        }
    }
}
struct PanelAnswer {
    opening_scan: Option<(kaspa_consensus_core::Hash64, u64, Option<Vec<u8>>)>,
    next_fee_pairs: Vec<[TransactionOutpoint; 2]>,
    retry_inputs: Option<(kaspa_consensus_core::Hash64, [TransactionOutpoint; 2])>,
    spec: PanelAnswerFunding,
    points: [TransactionOutpoint; 2],
    directory: std::path::PathBuf,
    scan: Option<(kaspa_consensus_core::Hash64, Option<kaspa_consensus_core::Hash64>)>,
    deferred: bool,
}
type MaterialReply = (Vec<u8>, kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference);

fn opening_file_reply(
    native: &dyn ConsensusApi,
    tip: kaspa_consensus_core::Hash64,
    original: kaspa_consensus_core::Hash64,
    opening: kaspa_consensus_core::palw_tb1::panel_material::PublicOpening,
    answer: &PanelAnswer,
) -> io::Result<Option<MaterialReply>> {
    use kaspa_consensus_core::palw_tb1::panel_material::{MAX_TRACE_PATH_DEPTH, REPLY_TAG, material_reply_max_bytes};
    let name = match opening.tile {
        Some(tile) => format!("trace-{}-{tile}.opening", opening.index),
        None => format!("{}-{}.opening", opening.tree as u8, opening.index),
    };
    misaka_palw_remote::tb1_exposure::exec_input::material_request::public_opening_reply(native, tip, original, opening, || {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(answer.directory.join(original.to_string()).join(name))
        {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound && answer.spec.journal_directory.is_some() => {
                let journal = answer.spec.journal_directory.as_deref().expect("configured journal");
                let work = native.palw_qf1_history_work(tip, original)?.ok_or(io::ErrorKind::WouldBlock)?;
                return opening_journal::opening(journal, original, &work, opening, answer.spec.journal_model.as_deref());
            }
            Err(e) => return Err(e),
        };
        if !file.metadata()?.is_file() {
            return Err(invalid("expected regular opening file"));
        }
        let cap = material_reply_max_bytes(MAX_TRACE_PATH_DEPTH) - REPLY_TAG.len() - 64;
        let mut bytes = Vec::new();
        file.take(cap as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > cap {
            return Err(invalid("opening exceeds reply capacity"));
        }
        Ok(bytes)
    })
}

fn prepared_history_filing(
    native: &dyn ConsensusApi,
    tip: kaspa_consensus_core::Hash64,
    claim: kaspa_consensus_core::Hash64,
    original: kaspa_consensus_core::Hash64,
    directory: &Path,
    payer: kaspa_consensus_core::Hash64,
) -> io::Result<Option<[Vec<u8>; 2]>> {
    use kaspa_consensus_core::{
        palw_qf1::hex64_history::{MAX_FILING_BYTES, MAX_LOCAL_FILING_BYTES},
        palw_tb1::qf1_terminal_carrier::{Qf1TerminalRelation, TAG},
    };
    let root = directory;
    let directory = root.join(claim.to_string());
    let open = |path| OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path);
    let optional = |path| match open(path) {
        Ok(file) => Ok(Some(file)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    };
    let mut file = if let Some(file) = optional(directory.join(format!("history-{original}.filing")))? {
        file
    } else if let Some(request) = optional(directory.join(format!("terminal-{original}.request")))? {
        let metadata = request.metadata()?;
        if !metadata.is_file() || metadata.len() != 0 {
            return Err(invalid("invalid G14 terminal handoff"));
        }
        if let Some(group) = registered_audit::audit_terminal_handoff(native, tip, claim, original, root, payer)? {
            return Ok(Some(group));
        }
        let Some(file) = optional(directory.join("history.filing"))? else { return Ok(None) };
        file
    } else {
        let Some(file) = optional(directory.join("history.filing"))? else { return Ok(None) };
        file
    };
    if !file.metadata()?.is_file() {
        return Err(invalid("expected regular history disclosure"));
    }
    let mut prefix = [0; 9];
    file.read_exact(&mut prefix)?;
    let cap = if prefix.starts_with(TAG) {
        let relation = Qf1TerminalRelation::from_code(prefix[8]).ok_or_else(|| invalid("unknown Court relation"))?;
        TAG.len()
            + 1
            + 64
            + if relation == Qf1TerminalRelation::TirLane { MAX_LOCAL_FILING_BYTES } else { relation.max_disclosure_bytes() }
    } else if prefix.starts_with(b"PALWHCW1") {
        MAX_LOCAL_FILING_BYTES
    } else {
        MAX_FILING_BYTES
    };
    let mut evidence = prefix.to_vec();
    file.take((cap - prefix.len() + 1) as u64).read_to_end(&mut evidence)?;
    if evidence.len() > cap {
        return Err(invalid("oversized public history disclosure"));
    }
    native.palw_qf1_history_filing_for(tip, claim, &evidence, Some(payer))
}

// Change is bound to the exact pair of packets. A mismatch for one case
// cannot rule out a later duty using these points after a restart.
fn defer_pair_retry<V>(scan: &mut Option<(V, Option<Hash64>)>, deferred: &mut bool, view: V, original: Hash64) {
    *scan = Some((view, Some(original)));
    *deferred = true;
}

impl PanelAnswer {
    fn discovered_reply(&mut self, native: &dyn ConsensusApi, tip: kaspa_consensus_core::Hash64) -> io::Result<Option<MaterialReply>> {
        let daa = native.get_virtual_daa_score();
        let after = match &self.opening_scan {
            Some((head, scanned_daa, None)) if *head == tip && *scanned_daa == daa => return Ok(None),
            Some((head, scanned_daa, Some(cursor))) if *head == tip || same_material_branch(native, *head, tip)? => {
                // A new claim or booking can sort before the cursor on a forward-moving branch.
                self.deferred |= *head != tip || *scanned_daa != daa;
                Some(cursor.as_slice())
            }
            _ => {
                self.deferred = false;
                None
            }
        };
        let page = native.palw_qf1_pending_opening_page(tip, self.spec.original, after)?;
        let scheduled = page.scheduled;
        let positions = scheduled.into_iter().chain(page.positions.into_iter().filter(|item| Some(*item) != scheduled));
        for (claim, opening) in positions {
            if self.spec.supplier_contract && native.palw_qf1_supplier_reply_funding(tip, claim, self.points)?.is_none() {
                continue;
            }
            match opening_file_reply(native, tip, claim, opening, self) {
                Ok(Some(pair)) => return Ok(Some(pair)),
                Ok(None) => (),
                Err(e) if native.get_sink() != tip => return Err(e),
                Err(e) if opening_source_unavailable(&e) => self.deferred = true,
                Err(e) => kaspa_core::warn!("[palw-tb1-holder] unusable opening for {claim} at {opening:?}: {e}"),
            }
        }
        if page.next.is_none() && self.deferred {
            self.opening_scan = None;
            self.deferred = false;
        } else {
            self.opening_scan = Some((tip, daa, page.next));
        }
        Ok(None)
    }
}
#[derive(Clone, Copy)]
pub(super) enum MaterialTask {
    Request,
    EvaluationApproval,
    Answer(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct MaterialScanView {
    tip: kaspa_consensus_core::Hash64,
    public_daa: Option<u64>,
}

/// The public reader receives just its scan state, not the payer or
/// spending journal. A public request never has a seat signing key.
pub(super) struct PublicRead {
    plan: PanelMaterial,
    payer: Hash64,
}

pub(super) struct SelectedPair {
    funding: [(TransactionOutpoint, UtxoEntry); 2],
    packets: [Vec<u8>; 2],
}

struct PanelMaterial {
    matched: std::collections::VecDeque<(kaspa_consensus_core::Hash64, kaspa_consensus_core::Hash64)>,
    replay: Option<registered_audit::Replay>,
    // Replaying another live Claim must not evict a localized descent.
    // The signed retention horizon and the funded set bound this cache.
    local_replays: std::collections::HashMap<(kaspa_consensus_core::Hash64, kaspa_consensus_core::Hash64), registered_audit::Replay>,
    replay_tip: Option<kaspa_consensus_core::Hash64>,
    public_scan: Option<public_scan::PublicScan>,
    spec: PanelMaterialFunding,
    evaluation_openings: Option<evaluation::openings::Points>,
    evaluation_approval: Option<[TransactionOutpoint; 2]>,
    next_fee_pairs: Vec<[TransactionOutpoint; 2]>,
    points: [TransactionOutpoint; 2],
    seat: Option<MLDSA87KeyPair>,
    retry_inputs: Option<(kaspa_consensus_core::Hash64, [TransactionOutpoint; 2])>,
    deferred_draw: bool,
    scan: Option<(MaterialScanView, Option<kaspa_consensus_core::Hash64>)>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PanelCloseFunding {
    outpoint: String,
    assignments: std::path::PathBuf,
}
pub(super) struct PanelClose {
    pub(super) point: TransactionOutpoint,
    pub(super) policy: kaspa_consensus_core::palw_tb1::panel_policy::Tb1PanelPolicy,
    assignments: std::path::PathBuf,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchFunding {
    outboxes: [std::path::PathBuf; 4],
    batch_outpoints: [Option<String>; 2],
    #[serde(default)]
    certificate_outpoints: [Option<String>; 2],
}
struct Publication {
    dirs: [std::path::PathBuf; 4],
    batch: [Option<TransactionOutpoint>; 2],
    certificate: [Option<TransactionOutpoint>; 2],
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PreparationFunding {
    outpoint: String,
    dealer_masks: [u8; 2],
}
pub(super) struct ReadyFees<Payer = ml_dsa_87::MLDSA87KeyPair> {
    operation: super::operation::FundingJournal,
    pub(super) material_only_genesis: Option<kaspa_consensus_core::Hash64>,
    material_view: Option<(std::sync::Weak<dyn ConsensusApi>, u64)>,
    pub(super) preparation: Option<(TransactionOutpoint, [u8; 2])>,
    publication: Option<Publication>,
    pub(super) panel_close: Option<PanelClose>,
    panel_material: Option<PanelMaterial>,
    answers: Vec<PanelAnswer>,
    cap: u64,
    points: [[Option<TransactionOutpoint>; 4]; 2],
    payer: Payer,
}
fn invalid(reason: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.to_string())
}

fn same_material_branch(
    native: &dyn ConsensusApi,
    prior: kaspa_consensus_core::Hash64,
    current: kaspa_consensus_core::Hash64,
) -> io::Result<bool> {
    use kaspa_consensus_core::errors::consensus::ConsensusError;
    match native.is_chain_ancestor_of(prior, current) {
        Ok(on_branch) => Ok(on_branch),
        Err(ConsensusError::BlockNotFound(_) | ConsensusError::MissingData(_)) => Ok(false),
        Err(error) => Err(io::Error::other(error)),
    }
}

// The first missing pair may yield to the next approved pair. Failed
// reads are not evidence that either original input is unavailable.
fn first_funded_pair(
    native: &dyn ConsensusApi,
    original: [TransactionOutpoint; 2],
    next: &[[TransactionOutpoint; 2]],
) -> io::Result<Option<[TransactionOutpoint; 2]>> {
    for [a, b] in std::iter::once(original).chain(next.iter().copied()) {
        if selected_coin(native, a)?.is_some() && selected_coin(native, b)?.is_some() {
            return Ok(Some([a, b]));
        }
    }
    Ok(None)
}

impl PanelMaterial {
    fn drop_cached_selection(&mut self) {
        self.matched.clear();
        self.replay = None;
        self.local_replays.clear();
        self.replay_tip = None;
        self.scan = None;
        self.deferred_draw = false;
        self.retry_inputs = None;
    }
}

impl SelectedPair {
    pub(super) fn still_funded(&self, native: &dyn ConsensusApi) -> io::Result<bool> {
        for (point, entry) in &self.funding {
            if selected_coin(native, *point)?.as_ref() != Some(entry) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

impl PublicRead {
    pub(super) fn select(
        &mut self, native: &dyn ConsensusApi, config: &Config, tip: Hash64, current: impl Fn() -> bool,
    ) -> io::Result<Option<SelectedPair>> {
        ReadyFees::select_material(&mut self.plan, native, config, tip, None, self.payer, current)
    }
}

impl<Payer> ReadyFees<Payer> {
    pub(super) fn public_court_tasks_only(&self) -> bool {
        !self.requires_exchange()
            && (self.panel_material.is_some() || !self.answers.is_empty())
            && self.panel_material.as_ref().is_none_or(|request| {
                let spec = &request.spec;
                spec.public_request
                    && (spec.history_model.is_some() || spec.history_filing_directory.is_some()
                        || spec.evaluation_filing_directory.is_some() || !spec.public_openings.is_empty())
            })
            && self.answers.iter().all(|answer| !matches!(answer.spec.actor, Some(AnswerActor::Fixed(_))))
    }

    pub(super) fn requires_exchange(&self) -> bool {
        self.points.iter().flatten().any(Option::is_some)
            || self.preparation.is_some()
            || self.publication.is_some()
            || self.panel_close.is_some()
    }
}

// Parse the exact input set and resource limits before opening any signing key.
// Only the default (key-bearing) specialization can fund or publish.
impl ReadyFees<()> {
    pub(super) fn read_plan(root: &Path) -> io::Result<Option<Self>> {
        let file =
            match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(root.join("ready-fees.json")) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e),
            };
        if !file.metadata()?.is_file() {
            return Err(invalid("expected regular Ready fee specification"));
        }
        let mut bytes = Vec::new();
        file.take(4097).read_to_end(&mut bytes)?;
        if bytes.len() > 4096 {
            return Err(invalid("oversized Ready fee specification"));
        }
        let spec: Funding = serde_json::from_slice(&bytes)?;
        if spec.panel_material.as_ref().is_some_and(|row| row.evaluation_approval_fees.is_some())
            && spec.material_only_genesis.is_none_or(|genesis| genesis == Hash64::default())
        {
            return Err(invalid("evaluation approval requires a dedicated holder bound to a genesis"));
        }
        let mut seen = HashSet::new();
        let mut points = [[None; 4]; 2];
        let mut parse = |text: &str| {
            let p = crate::palw_producer::parse_outpoint(text).map_err(invalid)?;
            if !seen.insert(p) || kaspa_consensus_core::config::drill::palw_t12_public_genesis_txid_v1(&p.transaction_id) {
                return Err(invalid("duplicate or public genesis TB1 funding"));
            }
            Ok(p)
        };
        for (row, inputs) in points.iter_mut().zip(spec.outpoints) {
            for (point, text) in row.iter_mut().zip(inputs) {
                *point = text.as_deref().map(&mut parse).transpose()?;
            }
        }
        let preparation = spec
            .preparation
            .map(|p| {
                if p.dealer_masks.iter().any(|mask| mask & !15 != 0 || mask.count_ones() < 3) {
                    return Err(invalid("invalid TB1 preparation dealer masks"));
                }
                Ok((parse(&p.outpoint)?, p.dealer_masks))
            })
            .transpose()?;
        let publication = spec
            .publication
            .map(|p| {
                let [exec, panel] = p.batch_outpoints;
                let points = [exec.as_deref().map(&mut parse).transpose()?, panel.as_deref().map(&mut parse).transpose()?];
                if points == [None, None] || p.outboxes.iter().any(|dir| dir.as_os_str().is_empty()) {
                    return Err(invalid("missing TB1 batch funding or outbox directory"));
                }
                let [exec, panel] = p.certificate_outpoints;
                let certificate = [exec.as_deref().map(&mut parse).transpose()?, panel.as_deref().map(&mut parse).transpose()?];
                if (0..2).any(|i| certificate[i].is_some() && points[i].is_none()) {
                    return Err(invalid("TB1 certificate requires its round's batch funding"));
                }
                Ok(Publication { dirs: p.outboxes.map(|dir| root.join(dir)), batch: points, certificate })
            })
            .transpose()?;
        let panel_close = spec
            .panel_close
            .map(|p| {
                if p.assignments.as_os_str().is_empty() {
                    return Err(invalid("missing PANEL provider directory"));
                }
                Ok(PanelClose {
                    point: parse(&p.outpoint)?,
                    policy: read_configuration(&root.join("panel.borsh"))?,
                    assignments: root.join(p.assignments),
                })
            })
            .transpose()?;
        let panel_material = spec
            .panel_material
            .map(|mut spec| -> io::Result<_> {
                evaluation::bind(root, &mut spec)?;
                let evaluation_approval = spec.evaluation_approval_fees.as_ref()
                    .map(|[a, b]| -> io::Result<_> { Ok([parse(a)?, parse(b)?]) }).transpose()?;
                let evaluation_openings = spec.evaluation_opening_fees.as_ref().map(|fees| fees.parse(&mut parse)).transpose()?;
                if !spec.public_openings.is_empty()
                    && (!spec.public_request
                        || spec.after_public_last_chunk
                        || spec.history_filing_directory.is_some()
                        || spec.history_model.is_some()
                        || !valid_opening_sequence(&spec.public_openings))
                {
                    return Err(invalid("invalid ordered public opening request"));
                }
                if let Some(model) = &mut spec.history_model {
                    if !spec.public_request || spec.after_public_last_chunk || model.as_os_str().is_empty() {
                        return Err(invalid("independent replay requires a model and public request funding"));
                    }
                    *model = root.join(&*model);
                }
                if let Some(dir) = &mut spec.history_filing_directory {
                    if !spec.public_request || spec.after_public_last_chunk || dir.as_os_str().is_empty() {
                        return Err(invalid("public history filing requires its evidence directory and independent funding"));
                    }
                    *dir = root.join(&*dir);
                }
                if spec.after_public_last_chunk && !(spec.public_request && spec.end_record) {
                    return Err(invalid("ordered End requires a public End request"));
                }
                if spec.retry_from_change && spec.original.is_none() {
                    return Err(invalid("PANEL retry funding requires a named Original"));
                }
                if (!spec.next_fee_pairs.is_empty() || spec.fee_pair_file.is_some())
                    && (!spec.public_request || spec.retry_from_change)
                {
                    return Err(invalid("public opening sequences require dedicated fee pairs"));
                }
                let next_fee_pairs = load_fee_pairs(root, &spec.next_fee_pairs, spec.fee_pair_file.as_ref(), &mut parse)?;
                let points = [parse(&spec.outpoints[0])?, parse(&spec.outpoints[1])?];
                let public_scan = spec.public_request.then(|| public_scan::PublicScan::new(root));
                Ok(PanelMaterial {
                    evaluation_openings,
                    evaluation_approval,
                    matched: Default::default(),
                    replay: None,
                    local_replays: Default::default(),
                    replay_tip: None,
                    public_scan,
                    spec,
                    points,
                    next_fee_pairs,
                    seat: None,
                    retry_inputs: None,
                    scan: None,
                    deferred_draw: false,
                })
            })
            .transpose()?;
        let mut answers = Vec::new();
        let mut subjects: HashSet<(Option<kaspa_consensus_core::Hash64>, Option<AnswerActor>)> = HashSet::new();
        for mut spec in spec.panel_answers {
            if spec.supplier_contract
                && (!spec.discover_openings
                    || spec.retry_from_change
                    || !spec.next_fee_pairs.is_empty()
                    || spec.fee_pair_file.is_some())
            {
                return Err(invalid("supplier-contract responder uses the signed pair and indexed opening discovery"));
            }
            if spec.journal_model.is_some() && spec.journal_directory.is_none()
                || spec.journal_directory.is_some()
                    && (spec.retained_generation.is_some()
                        || spec.actor.is_some_and(|actor| !matches!(actor, AnswerActor::Opening(_))))
            {
                return Err(invalid("Original journals require an indexed opening responder"));
            }
            for path in [&mut spec.journal_directory, &mut spec.journal_model].into_iter().flatten() {
                if path.as_os_str().is_empty() {
                    return Err(invalid("empty journal source path"));
                }
                *path = root.join(&*path);
            }
            if spec.discover_original == spec.original.is_some() || (spec.discover_original && spec.retry_from_change) {
                return Err(invalid("select one named Original or explicit discovery using the initial fee inputs"));
            }
            if spec.discover_openings != spec.actor.is_none() {
                return Err(invalid("select a fixed answer subject or enable opening discovery"));
            }
            if spec.actor.is_none() && (spec.retry_from_change || spec.retained_generation.is_some()) {
                return Err(invalid("indexed discovery reads public opening files and uses dedicated fee pairs"));
            }
            if spec.retry_from_change && (!spec.next_fee_pairs.is_empty() || spec.fee_pair_file.is_some()) {
                return Err(invalid("select dedicated reply inputs or retry from change"));
            }
            for &(other_id, other_actor) in &subjects {
                let overlaps = match (spec.original, other_id) {
                    (Some(id), Some(other)) if id != other => false,
                    _ if spec.actor.is_none() || other_actor.is_none() => true,
                    (Some(id), _) | (_, Some(id)) => spec.actor.map(|s| s.key(id)) == other_actor.map(|s| s.key(id)),
                    (None, None) => match (spec.actor.unwrap(), other_actor.unwrap()) {
                        (AnswerActor::Fixed(_), AnswerActor::Public(_) | AnswerActor::Opening(_))
                        | (AnswerActor::Public(_) | AnswerActor::Opening(_), AnswerActor::Fixed(_)) => true,
                        (left, right) => left == right,
                    },
                };
                if overlaps {
                    return Err(invalid("overlapping QF1 material answer assignments"));
                }
            }
            subjects.insert((spec.original, spec.actor));
            let points = [parse(&spec.outpoints[0])?, parse(&spec.outpoints[1])?];
            let next_fee_pairs = load_fee_pairs(root, &spec.next_fee_pairs, spec.fee_pair_file.as_ref(), &mut parse)?;
            answers.push(PanelAnswer {
                opening_scan: None,
                next_fee_pairs,
                spec,
                points,
                directory: root.to_owned(),
                scan: None,
                deferred: false,
                retry_inputs: None,
            });
        }
        if seen.is_empty() || spec.maximum_fee_sompi == 0 {
            return Err(invalid("missing Ready fee input or cap"));
        }
        let operation = super::operation::FundingJournal::new(root, &bytes, seen)?;
        Ok(Some(Self {
            operation,
            material_only_genesis: spec.material_only_genesis,
            material_view: None,
            cap: spec.maximum_fee_sompi,
            preparation,
            panel_close,
            panel_material,
            answers,
            publication,
            points,
            payer: (),
        }))
    }

    pub(super) fn preflight(&self, params: &Params, court: bool) -> io::Result<()> {
        if court && (!self.public_court_tasks_only() || self.material_only_genesis.is_none()) {
            return Err(invalid("expected dedicated public Court funding"));
        }
        if let Some(genesis) = self.material_only_genesis {
            if genesis != params.genesis.hash
                || super::holder_panel_policy_at(params, u64::MAX).is_none()
                || self.requires_exchange()
                || (self.panel_material.is_none() && self.answers.is_empty())
            {
                return Err(invalid("expected material funding for the selected PANEL genesis"));
            }
        }
        self.operation.preflight(params)
    }
}

impl ReadyFees {
    pub(super) fn open(root: &Path) -> io::Result<Option<Self>> {
        let Some(plan) = ReadyFees::<()>::read_plan(root)? else { return Ok(None) };
        let mut panel_material = plan.panel_material;
        if let Some(material) = &mut panel_material && !material.spec.public_request {
            material.seat = Some(ml_dsa_87::generate_key_pair(read_key(&root.join("panel-material.seed"))?));
        }
        Ok(Some(Self {
            operation: plan.operation,
            material_only_genesis: plan.material_only_genesis,
            material_view: None,
            cap: plan.cap,
            preparation: plan.preparation,
            panel_close: plan.panel_close,
            panel_material,
            answers: plan.answers,
            publication: plan.publication,
            points: plan.points,
            payer: ml_dsa_87::generate_key_pair(read_key(&root.join("ready-fee.seed"))?),
        }))
    }

    /// A resident verifier can only supply the one disclosure directory and
    /// Claim explicitly configured by this independent fee payer.
    pub(super) fn check_evaluation_target(&self, original: Hash64, dir: &Path) -> io::Result<()> {
        if self.panel_material.as_ref().is_some_and(|plan| {
            plan.spec.original == Some(original) && plan.spec.evaluation_filing_directory.as_deref() == Some(dir)
        }) {
            return Ok(());
        }
        Err(invalid("resident QF1 evaluation differs from the dedicated fee plan"))
    }

    pub(super) fn bind_operation_policy(&mut self, params: &Params) -> io::Result<()> {
        self.operation.bind(params, &self.payer.verification_key)
    }

    pub(super) fn reserve_funded_send(&self, txs: &[&Transaction], now_ms: u64, tip: Hash64) -> io::Result<super::successor_exchange::SendPermit> {
        self.operation.reserve_send(txs, now_ms, tip)
    }

    pub(super) fn bind_material_view(&mut self, instance: std::sync::Weak<dyn ConsensusApi>, epoch: u64) {
        if self.material_view.as_ref().is_some_and(|(prior, e)| prior.ptr_eq(&instance) && *e == epoch) {
            return;
        }
        if let Some(plan) = &mut self.panel_material {
            if self.material_view.is_some()
                && let Some(scan) = &mut plan.public_scan
            {
                scan.invalidate();
            }
            plan.drop_cached_selection();
        }
        for answer in &mut self.answers {
            answer.retry_inputs = None;
            answer.opening_scan = None;
            answer.scan = None;
            answer.deferred = false;
        }
        self.material_view = Some((instance, epoch));
    }

    pub(super) fn material_tasks(&self) -> Vec<MaterialTask> {
        self.panel_material.iter().map(|_| MaterialTask::Request)
            .chain(self.approval_points().map(|_| MaterialTask::EvaluationApproval))
            .chain((0..self.answers.len()).map(MaterialTask::Answer)).collect()
    }

    pub(super) fn task_points(&self, tip: kaspa_consensus_core::Hash64, task: MaterialTask) -> Option<[TransactionOutpoint; 2]> {
        match task {
            MaterialTask::Request => self.pending_material_points(tip),
            MaterialTask::EvaluationApproval => self.approval_points(),
            MaterialTask::Answer(i) => {
                let answer = self.answers.get(i)?;
                Some(answer.retry_inputs.filter(|(parent, _)| *parent == tip).map_or(answer.points, |(_, points)| points))
            }
        }
    }

    pub(super) fn answer_pair(
        &mut self,
        i: usize,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: kaspa_consensus_core::Hash64,
    ) -> io::Result<Option<[Transaction; 2]>> {
        use kaspa_consensus_core::palw_qf1::terminal::{END_BYTES, LAST_CHUNK_BYTES};
        use misaka_palw_remote::tb1_exposure::exec_input::material_request::end_material_reply;
        let answer = &mut self.answers[i];
        if answer.spec.supplier_contract {
            let Some((reply, reference)) = answer.discovered_reply(native, tip)? else { return Ok(None) };
            let Some(contract) = native.palw_qf1_supplier_reply_funding(tip, reference.claim, answer.points)? else { return Ok(None) };
            let [a, b] = contract.inputs;
            let (Some(first), Some(second)) = (selected_coin(native, a)?, selected_coin(native, b)?) else {
                return Ok(None);
            };
            if contract.inputs.iter().any(|point| native.palw_bond_payout_payload_v2(PalwBondKeyV2(*point)).is_some()) {
                return Ok(None);
            }
            self.operation.include_pair(config.params.genesis.hash, contract.inputs)?;
            answer.retry_inputs = Some((tip, contract.inputs));
            return Ok(Some([
                self.operation.fund(native, config, tip, &self.payer, a, &first, reply, self.cap, Some(contract.fees[0]))?,
                self.operation.fund(
                    native,
                    config,
                    tip,
                    &self.payer,
                    b,
                    &second,
                    reference.encode().to_vec(),
                    self.cap,
                    Some(contract.fees[1]),
                )?,
            ]));
        }
        let points = if answer.next_fee_pairs.is_empty() {
            answer.points
        } else {
            let Some(points) = first_funded_pair(native, answer.points, &answer.next_fee_pairs)? else { return Ok(None) };
            answer.retry_inputs = Some((tip, points));
            points
        };
        let [a, b] = points;
        let funding = match (selected_coin(native, a)?, selected_coin(native, b)?) {
            (Some(first), Some(second)) => Some([(a, first), (b, second)]),
            _ if answer.spec.retry_from_change => None,
            _ => return Ok(None),
        };
        let Some(subject) = answer.spec.actor else {
            let Some([(a, first), (b, second)]) = funding else { return Ok(None) };
            let Some((reply, reference)) = answer.discovered_reply(native, tip)? else { return Ok(None) };
            return Ok(Some([
                self.fund_unbonded(native, config, tip, a, &first, reply)?,
                self.fund_unbonded(native, config, tip, b, &second, reference.encode().to_vec())?,
            ]));
        };
        if matches!(subject, AnswerActor::Public(_))
            && !kaspa_consensus_core::palw_tb1::bootstrap::holder_public_material_at(
                &config.params,
                native.get_header(tip).map_err(io::Error::other)?.daa_score,
            )
        {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let original = if let Some(original) = answer.spec.original {
            original
        } else {
            let after = match answer.scan {
                Some((head, None)) if head == tip => return Ok(None),
                Some((head, after)) if head == tip => after,
                Some((previous, Some(cursor))) if same_material_branch(native, previous, tip)? => {
                    // Finish the pass, then rescan for claims inserted before the cursor.
                    answer.deferred = true;
                    Some(cursor)
                }
                _ => {
                    answer.deferred = false;
                    None
                }
            };
            let (pending, next) = match subject {
                AnswerActor::Fixed(actor) => {
                    let (pending, next) = native.palw_qf1_pending_material_page(tip, actor, after)?;
                    (pending.first().copied(), next)
                }
                subject @ (AnswerActor::Public(_) | AnswerActor::Opening(_)) => {
                    let (live, next) = native.palw_qf1_live_original_page(tip, after)?;
                    let mut pending = None;
                    for (original, _) in live {
                        if native.palw_qf1_pending_material_case(tip, original, subject.key(original))?.is_some() {
                            pending = Some(original);
                            break;
                        }
                    }
                    (pending, next)
                }
            };
            let Some(original) = pending else {
                answer.scan = if next.is_none() && answer.deferred { None } else { Some((tip, next)) };
                return Ok(None);
            };
            original
        };
        let mut not_held = false;
        let actor = subject.key(original);
        let prepared = if let AnswerActor::Opening(opening) = subject {
            opening_file_reply(native, tip, original, opening, answer).inspect_err(|e| not_held = e.kind() == io::ErrorKind::NotFound)
        } else if let Some(path) = &answer.spec.retained_generation {
            misaka_palw_remote::tb1_exposure::exec_input::material_request::archive_material_reply(native, tip, original, actor, path)
        } else {
            end_material_reply(native, tip, original, actor, || {
                let path = answer.directory.join(format!("{original}.end"));
                let file = OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(path)
                    .inspect_err(|error| not_held = error.kind() == io::ErrorKind::NotFound)?;
                if !file.metadata()?.is_file() {
                    return Err(invalid("expected regular QF1 End disclosure"));
                }
                let max = LAST_CHUNK_BYTES + END_BYTES + 2 * 63 * 64;
                let mut bytes = Vec::new();
                file.take(max as u64 + 1).read_to_end(&mut bytes)?;
                if bytes.len() > max {
                    return Err(invalid("oversized QF1 End disclosure"));
                }
                Ok(bytes)
            })
        };
        let (reply, reference) = match prepared {
            Ok(Some(pair)) => pair,
            other => {
                if answer.spec.discover_original {
                    // Move past a missing or damaged local file so another case can be answered.
                    // Revisit deferred cases after completing the page walk, even at the same tip.
                    answer.scan = Some((tip, Some(original)));
                    answer.deferred |= other.is_err();
                    if not_held {
                        return Ok(None);
                    }
                }
                return other.map(|_| None);
            }
        };
        let reference = reference.encode();
        let [(a, first), (b, second)] = if let Some(funding) = funding {
            funding
        } else {
            use misaka_palw_remote::tb1_exposure::exec_input::material_request::material_pair_retry_inputs;
            let Some(case) = native.palw_qf1_pending_material_case(tip, original, actor)? else {
                return Ok(None);
            };
            let Some(change) = material_pair_retry_inputs(native, tip, case.request_block(), answer.points, [&reply, &reference])?
            else {
                if answer.spec.discover_original {
                    defer_pair_retry(&mut answer.scan, &mut answer.deferred, tip, original);
                }
                return Ok(None);
            };
            answer.retry_inputs = Some((tip, [change[0].0, change[1].0]));
            change
        };
        self.operation.include_pair(config.params.genesis.hash, [a, b])?;
        Ok(Some([
            self.fund_unbonded(native, config, tip, a, &first, reply)?,
            self.fund_unbonded(native, config, tip, b, &second, reference.to_vec())?,
        ]))
    }

    pub(super) fn observe_verdicts(&mut self, native: &dyn ConsensusApi, tip: kaspa_consensus_core::Hash64) -> io::Result<()> {
        if let Some(scan) = self.panel_material.as_mut().and_then(|plan| plan.public_scan.as_mut()) {
            scan.observe(native, tip)?;
        }
        Ok(())
    }

    pub(super) fn pending_material_points(&self, tip: kaspa_consensus_core::Hash64) -> Option<[TransactionOutpoint; 2]> {
        let plan = self.panel_material.as_ref()?;
        Some(match plan.retry_inputs {
            Some((parent, points)) if parent == tip => points,
            _ => plan.points,
        })
    }

    pub(super) fn take_public_read(&mut self) -> Option<PublicRead> {
        let plan = self.panel_material.as_ref()?;
        if !plan.spec.public_request || plan.seat.is_some() || plan.evaluation_openings.is_some()
            || plan.spec.evaluation_filing_directory.is_some() || plan.evaluation_approval.is_some()
        {
            return None;
        }
        Some(PublicRead {
            payer: kaspa_hashes::blake2b_512_address_payload(self.payer.verification_key.as_ref()),
            plan: self.panel_material.take()?,
        })
    }

    /// Reattach even on read errors. A changed publication invalidates
    /// partial replays and completed matches, never the funding plan.
    pub(super) fn restore_public_read(&mut self, mut read: PublicRead, current: bool) -> io::Result<()> {
        if self.panel_material.is_some() {
            return Err(invalid("public reader no longer owns the material slot"));
        }
        if !current {
            read.plan.drop_cached_selection();
            if let Some(scan) = &mut read.plan.public_scan {
                scan.invalidate();
            }
        }
        self.panel_material = Some(read.plan);
        Ok(())
    }

    pub(super) fn material_pair(
        &mut self,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: kaspa_consensus_core::Hash64,
    ) -> io::Result<Option<[Transaction; 2]>> {
        use kaspa_consensus_core::palw_tb1::panel_reply_carrier::actor_id;
        use misaka_palw_remote::tb1_exposure::exec_input::material_request::{EndOpening, end_material_request_for_draw};
        let Some(plan) = &mut self.panel_material else { return Ok(None) };
        // Inspect the selected duty before choosing any payment source. An
        // unfunded disclosure never consumes the two independent filing inputs.
        if plan.spec.evaluation_filing_directory.is_some()
            && !config.params.palw_qf1_evaluation_transport_at(native.get_virtual_daa_score())
        {
            return Ok(None);
        }
        if let Some(fees) = plan.evaluation_openings {
            let epoch = self.material_view.as_ref().ok_or(io::ErrorKind::WouldBlock)?.1;
            if let Some(request) = evaluation::openings::prepare(native, config, tip, epoch, &plan.spec, fees)? {
                let [a, b] = request.points;
                plan.retry_inputs = Some((tip, request.points));
                let (Some(input), Some(reference_input)) = (selected_coin(native, a)?, selected_coin(native, b)?) else {
                    return Ok(None);
                };
                request.view.check(native)?;
                self.operation.include_pair(config.params.genesis.hash, [a, b])?;
                let [packet, reference] = request.packets;
                let first = self.fund_unbonded(native, config, tip, a, &input, packet)?;
                request.view.check(native)?;
                let second = self.fund_unbonded(native, config, tip, b, &reference_input, reference)?;
                request.view.check(native)?;
                return Ok(Some([first, second]));
            }
            plan.retry_inputs = None;
        }
        let payer = kaspa_hashes::blake2b_512_address_payload(self.payer.verification_key.as_ref());
        let epoch = self.material_view.as_ref().map(|(_, epoch)| *epoch);
        let Some(selected) = Self::select_material(plan, native, config, tip, epoch, payer, || true)? else {
            return Ok(None);
        };
        self.fund_material(native, config, tip, selected, || true)
    }

    fn select_material(
        plan: &mut PanelMaterial,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        epoch: Option<u64>,
        payer: Hash64,
        current: impl Fn() -> bool,
    ) -> io::Result<Option<SelectedPair>> {
        let mut points = plan.points;
        if !plan.next_fee_pairs.is_empty() {
            let Some(next) = first_funded_pair(native, plan.points, &plan.next_fee_pairs)? else { return Ok(None) };
            points = next;
            plan.retry_inputs = Some((tip, points));
        }
        let [a, b] = points;
        let funding = match (selected_coin(native, a)?, selected_coin(native, b)?) {
            (Some(x), Some(y)) => Some([(a, x), (b, y)]),
            _ if plan.spec.retry_from_change => None,
            _ => return Ok(None),
        };
        // Public requests can acquire a new service opportunity at the same selected tip.
        let view = MaterialScanView { tip, public_daa: plan.spec.public_request.then(|| native.get_virtual_daa_score()) };
        let after = match plan.scan {
            Some((scanned, None)) if scanned == view && plan.spec.evaluation_filing_directory.is_none() => return Ok(None),
            Some((scanned, after)) if scanned == view => after,
            Some((scanned, Some(cursor))) if plan.seat.is_some() && same_material_branch(native, scanned.tip, tip)? => {
                plan.deferred_draw = true;
                Some(cursor)
            }
            _ => {
                plan.deferred_draw = false;
                None
            }
        };
        let mut retry_draw = None;
        let (original_block, [packet, reference]) = if let Some(dir) = &plan.spec.evaluation_filing_directory {
            // No history, opening or other-Claim fallback. The evaluator may
            // install its evidence after the first poll of this very tip.
            let claim = plan.spec.original.ok_or_else(|| invalid("unnamed QF1 evaluation"))?;
            let epoch = epoch.ok_or(io::ErrorKind::WouldBlock)?;
            let Some(pair) = evaluation::prepare(native, tip, epoch, claim, dir)? else { return Ok(None) };
            pair
        } else if let Some(seat) = &plan.seat {
            let actor = actor_id(&seat.verification_key);
            let page = native.palw_qf1_material_duties(tip, actor, after, 64)?;
            let Some(draw) = page.draws.iter().find(|draw| plan.spec.original.is_none_or(|id| id == draw.original)) else {
                // A peer may resupply a missing body without advancing the sink.
                // Finish this pass before revisiting skipped draws on the next tick.
                plan.scan = if plan.deferred_draw && page.next_after.is_none() { None } else { Some((view, page.next_after)) };
                return Ok(None);
            };
            let opening = if plan.spec.end_record { EndOpening::End } else { EndOpening::LastReadoutChunk };
            // Deterministic ML-DSA signing lets a restarted seat recognize the
            // same pending transaction while its paired input is still available.
            let (packet, reference) = match end_material_request_for_draw(native, tip, draw, opening, seat, [0; 32]) {
                Ok(pair) => pair,
                Err(e) if opening_source_unavailable(&e) && plan.spec.original.is_none() && native.get_sink() == tip => {
                    // Re-fetch missing local history after visiting other seats.
                    defer_pair_retry(&mut plan.scan, &mut plan.deferred_draw, view, draw.original);
                    return Ok(None);
                }
                Err(e) => return Err(e),
            };
            if plan.spec.original.is_none() {
                retry_draw = Some(draw.original);
            }
            (draw.original_block, [packet, reference.encode().to_vec()])
        } else {
            use kaspa_consensus_core::palw_tb1::panel_material::PublicEndRecord;
            use misaka_palw_remote::tb1_exposure::exec_input::material_request::public_end_material_request;
            let record = if plan.spec.end_record { PublicEndRecord::End } else { PublicEndRecord::LastChunk };
            let scan = plan.public_scan.as_mut().expect("public request has a page cursor");
            let scope = public_scan::Scope {
                genesis: config.params.genesis.hash,
                points: plan.points,
                original: plan.spec.original,
                end_record: plan.spec.end_record,
            };
            let daa = view.public_daa.expect("public request records virtual DAA");
            let (start, after, revisit) =
                scan.resume(scope, tip, daa, |prior, current| same_material_branch(native, prior, current))?;
            if plan.replay_tip != Some(tip) {
                if let Some(prev) = plan.replay_tip
                    && !same_material_branch(native, prev, tip)?
                {
                    // A cached successful comparison suppresses the audit
                    // entirely. It has the same branch scope as a partial replay.
                    plan.matched.clear();
                    plan.replay = None;
                    plan.local_replays.clear();
                }
                plan.replay_tip = Some(tip);
            }
            plan.local_replays.retain(|_, r| r.local_cache_until.is_some_and(|end| daa < end));
            let (claims, next) = native.palw_qf1_live_original_page(tip, after)?;
            let mut request = None;
            for (claim, block) in claims {
                if !current() { return Err(io::ErrorKind::WouldBlock.into()); }
                if plan.spec.original.is_some_and(|id| id != claim) {
                    continue;
                }
                if !plan.spec.public_openings.is_empty() {
                    match next_opening_batch(&plan.spec.public_openings, |batch| {
                        native.palw_qf1_public_opening_request(tip, claim, batch)
                    }) {
                        Ok(Some(pair)) => {
                            request = Some((block, pair));
                            break;
                        }
                        Ok(None) => (),
                        Err(e) if plan.spec.original.is_none() && native.get_sink() == tip && opening_source_unavailable(&e) => {
                            // An unavailable Original can be restored locally without advancing the chain.
                            // Visit the other claims first, then retry the deferred page walk.
                            plan.deferred_draw = true;
                        }
                        Err(e) => return Err(e),
                    }
                    continue;
                }
                if let Some(dir) = &plan.spec.history_filing_directory {
                    match prepared_history_filing(native, tip, claim, block, dir, payer) {
                        Ok(Some(pair)) => {
                            request = Some((block, pair));
                            break;
                        }
                        Ok(None) => (),
                        Err(e) if native.get_sink() != tip => return Err(e),
                        Err(e) => kaspa_core::warn!("[palw-tb1-holder] unusable prepared filing for {claim}: {e}"),
                    }
                }
                if let Some(model) = &plan.spec.history_model {
                    if plan.matched.contains(&(claim, block)) {
                        continue;
                    }
                    let mut replay = plan.local_replays.remove(&(claim, block)).or_else(|| plan.replay.take());
                    let result = registered_audit::audit_live_original_for(
                        native,
                        tip,
                        claim,
                        model,
                        plan.spec.history_filing_directory.as_deref(),
                        &mut replay,
                        Some(payer),
                    );
                    let matches = replay.as_ref().is_some_and(|r| r.matches_original(claim, block));
                    if let Some(r) = replay {
                        if r.local_cache_until.is_some_and(|end| daa < end) {
                            plan.local_replays.insert((claim, block), r);
                        } else if !matches && r.local_cache_until.is_none() {
                            plan.replay = Some(r);
                        }
                    }
                    match result {
                        Ok(Some(pair)) => {
                            request = Some((block, pair));
                            break;
                        }
                        Ok(None) if matches => {
                            // Only retain identities after all four roots, counts and the ticket match.
                            // Eviction costs another local replay and has no effect on consensus.
                            if plan.matched.len() == 1024 {
                                plan.matched.pop_front();
                            }
                            plan.matched.push_back((claim, block));
                            continue;
                        }
                        Ok(None) => (),
                        Err(e) if plan.spec.original.is_some() || native.get_sink() != tip => return Err(e),
                        Err(e) => kaspa_core::warn!("[palw-tb1-holder] deferred public replay for {claim}: {e}"),
                    }
                    plan.deferred_draw = true;
                    continue;
                }
                if plan.spec.history_filing_directory.is_some() {
                    plan.deferred_draw = true;
                    continue;
                }
                match public_end_material_request(native, tip, claim, record) {
                    Ok(Some(pair)) => {
                        // This claim's End is eligible at this tip. Its LastChunk
                        // has the same protocol deadline; finish that request
                        // before allowing a second transition into the mempool.
                        if plan.spec.after_public_last_chunk {
                            let last = PublicEndRecord::LastChunk;
                            if native.palw_qf1_public_end_original(tip, claim, last)?.is_some()
                                || native.palw_qf1_pending_material_case(tip, claim, last.request_key(claim))?.is_some()
                            {
                                continue;
                            }
                        }
                        request = Some((block, pair));
                        break;
                    }
                    Ok(None) => {}
                    Err(error) if opening_source_unavailable(&error) && plan.spec.original.is_none() && native.get_sink() == tip => {
                        plan.deferred_draw = true
                    }
                    Err(error) => return Err(error),
                }
            }
            if !current() { return Err(io::ErrorKind::WouldBlock.into()); }
            let Some(request) = request else {
                let revisit = revisit || plan.deferred_draw || start != tip;
                scan.advance(scope, start, tip, daa, next, revisit)?;
                plan.scan = if revisit && next.is_none() { None } else { Some((view, next)) };
                return Ok(None);
            };
            request
        };
        if plan.spec.history_model.is_some()
            || plan.spec.history_filing_directory.is_some()
            || packet.starts_with(kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::TAG)
        {
            let filed = kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference::decode(&reference)
                .map_err(|e| invalid(e.reason()))?;
            if let Some(scan) = &plan.public_scan {
                scan.track(filed.claim)?;
            }
        }
        let [(a, input), (b, reference_input)] = if let Some(funding) = funding {
            funding
        } else {
            use misaka_palw_remote::tb1_exposure::exec_input::material_request::material_pair_retry_inputs;
            let Some(change) = material_pair_retry_inputs(native, tip, original_block, plan.points, [&packet, &reference])? else {
                if let Some(original) = retry_draw {
                    defer_pair_retry(&mut plan.scan, &mut plan.deferred_draw, view, original);
                } else {
                    plan.scan = Some((view, None));
                }
                return Ok(None);
            };
            plan.retry_inputs = Some((tip, [change[0].0, change[1].0]));
            change
        };
        Ok(Some(SelectedPair { funding: [(a, input), (b, reference_input)], packets: [packet, reference] }))
    }

    pub(super) fn fund_material(
        &mut self, native: &dyn ConsensusApi, config: &Config, tip: Hash64, selected: SelectedPair,
        current: impl Fn() -> bool,
    ) -> io::Result<Option<[Transaction; 2]>> {
        let SelectedPair { funding: [(a, input), (b, reference_input)], packets: [packet, reference] } = selected;
        if !current() { return Ok(None); }
        self.operation.include_pair(config.params.genesis.hash, [a, b])?;
        if !current() { return Ok(None); }
        let first = self.fund_unbonded(native, config, tip, a, &input, packet)?;
        if !current() { return Ok(None); }
        let second = self.fund_unbonded(native, config, tip, b, &reference_input, reference)?;
        Ok(Some([first, second]))
    }

    pub(super) fn point(&self, round: usize, dealer: usize) -> Option<TransactionOutpoint> {
        self.points[round][dealer]
    }

    pub(super) fn transaction(
        &self,
        native: &dyn ConsensusApi,
        config: &Config,
        plan: &Tb1BootstrapPlan,
        round: usize,
        dealer: usize,
        duty: &mut BootstrapReleaseDuty,
        storage: &[u8; 32],
        outbox: &ReleaseOutbox,
    ) -> io::Result<Option<Transaction>> {
        let tip = native.get_sink();
        let Some(point) = self.points[round][dealer] else { return Ok(None) };
        let Some(entry) = selected_coin(native, point)? else { return Ok(None) };
        let Some(packet) = duty.current_ready(native, plan, dealer as u32, storage, outbox)? else { return Ok(None) };
        self.fund_unbonded(native, config, tip, point, &entry, packet).map(Some)
    }

    pub(super) fn batch_point(&self, round: usize) -> Option<TransactionOutpoint> {
        self.publication.as_ref()?.batch[round]
    }

    pub(super) fn batch_transaction(
        &self,
        native: &dyn ConsensusApi,
        config: &Config,
        round: usize,
        duty: &mut BootstrapReleaseDuty,
    ) -> io::Result<Option<Transaction>> {
        let tip = native.get_sink();
        let Some(publication) = &self.publication else { return Ok(None) };
        let Some(point) = publication.batch[round] else { return Ok(None) };
        let Some(entry) = selected_coin(native, point)? else { return Ok(None) };
        let Some(batch) = duty.publication_batch(native, &publication.dirs)? else { return Ok(None) };
        self.fund_unbonded(native, config, tip, point, &entry, batch.payload).map(Some)
    }

    pub(super) fn certificate_point(&self, round: usize) -> Option<TransactionOutpoint> {
        self.publication.as_ref()?.certificate[round]
    }

    pub(super) fn certificate_transaction(
        &self,
        native: &dyn ConsensusApi,
        config: &Config,
        round: usize,
        tip: kaspa_consensus_core::Hash64,
        duty: &mut BootstrapReleaseDuty,
    ) -> io::Result<Option<Transaction>> {
        let (Some(batch), Some(point)) = (self.batch_point(round), self.certificate_point(round)) else { return Ok(None) };
        if native.get_checked_virtual_utxo_entry_v1(batch)?.is_some() || native.get_checked_selected_utxo_entry_v1(batch)?.is_some() {
            return Ok(None);
        }
        let Some(entry) = selected_coin(native, point)? else { return Ok(None) };
        let Some(reference) = duty.certificate_reference(native, batch)? else { return Ok(None) };
        let tx = self.fund_unbonded(native, config, tip, point, &entry, reference)?;
        Ok(misaka_palw_remote::tb1_exposure::worker::certificate::certificate_ready(native, tip, &tx)?.then_some(tx))
    }

    pub(super) fn panel_close_transaction(
        &self,
        native: &dyn ConsensusApi,
        config: &Config,
        plan: &Tb1BootstrapPlan,
        tip: kaspa_consensus_core::Hash64,
        exec: &mut BootstrapReleaseDuty,
    ) -> io::Result<Option<Transaction>> {
        let Some(panel) = &self.panel_close else { return Ok(None) };
        let head = native.get_header(tip).map_err(io::Error::other)?;
        if !panel_close_due(native, plan, head.blue_score) {
            return Ok(None);
        }
        let Some(entry) = selected_coin(native, panel.point)? else { return Ok(None) };
        let assignments = ReleaseOutbox::open(&panel.assignments)?;
        let Some(payload) = exec.panel_close_payload(native, plan, &panel.policy, &assignments)? else { return Ok(None) };
        let tx = self.fund_unbonded(native, config, tip, panel.point, &entry, payload)?;
        Ok(misaka_palw_remote::tb1_exposure::worker::certificate::panel_close_ready(native, tip, &tx)?.then_some(tx))
    }

    pub(super) fn preparation_transaction(
        &self,
        native: &dyn ConsensusApi,
        config: &Config,
        plan: &Tb1BootstrapPlan,
        tip: kaspa_consensus_core::Hash64,
    ) -> io::Result<Option<(Transaction, kaspa_consensus_core::Hash64)>> {
        let Some((point, masks)) = self.preparation else { return Ok(None) };
        let Some(entry) = selected_coin(native, point)? else { return Ok(None) };
        let head = native.get_header(tip).map_err(io::Error::other)?;
        let daa = native.get_virtual_daa_score();
        if head.blue_score != plan.ready_blue
            || daa >= plan.rounds[0][1]
            || config
                .params
                .private_moe2_registration_from()
                .map_or_else(|| holder_plan_at(&config.params, daa).is_none(), |from| daa < from)
        {
            return Ok(None);
        }
        let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            config.params.net.to_string().as_bytes(),
            Some(config.params.genesis.hash),
        );
        let marker =
            kaspa_consensus_core::palw_tb1::bootstrap::qualified_preparation_marker(native, plan, chain.as_bytes(), tip, masks)?;
        let tx = self.fund_unbonded(native, config, tip, point, &entry, plan.carrier(masks))?;
        Ok(Some((tx, kaspa_consensus_core::Hash64::from_bytes(marker))))
    }

    fn fund_unbonded(
        &self,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        point: TransactionOutpoint,
        entry: &UtxoEntry,
        packet: Vec<u8>,
    ) -> io::Result<Transaction> {
        if native.palw_bond_payout_payload_v2(PalwBondKeyV2(point)).is_some()
            || (entry.is_coinbase
                && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                    entry.block_daa_score,
                    native.get_virtual_daa_score(),
                    config.params.coinbase_spend_maturity(),
                    None,
                ))
        {
            return Err(invalid("TB1 Ready funding is bonded or immature"));
        }
        self.operation.fund(native, config, tip, &self.payer, point, entry, packet, self.cap, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        Hash64,
        network::{NetworkId, NetworkType},
    };
    use std::{fs, os::unix::fs::PermissionsExt};
    #[test]
    fn panel_material_resumes_empty_pages_and_restarts_at_new_tip() {
        use kaspa_consensus_core::palw_tb1::panel_reply_carrier::PanelMaterialDuties;
        struct Reader {
            scans: Mutex<Vec<(Hash64, Option<Hash64>)>>,
            cursor: Hash64,
        }
        impl ConsensusApi for Reader {
            fn get_virtual_daa_score(&self) -> u64 {
                100
            }
            fn get_virtual_utxo_entry(&self, _: TransactionOutpoint) -> Option<UtxoEntry> {
                Some(UtxoEntry::new(5_000_000, Default::default(), 0, false))
            }
            fn get_checked_virtual_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
                Ok(self.get_virtual_utxo_entry(point))
            }
            fn get_checked_selected_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
                Ok(self.get_virtual_utxo_entry(point))
            }
            fn is_chain_ancestor_of(
                &self,
                low: Hash64,
                high: Hash64,
            ) -> kaspa_consensus_core::errors::consensus::ConsensusResult<bool> {
                Ok(low == Hash64::from_u64_word(8) && high == Hash64::from_u64_word(9))
            }
            fn palw_qf1_live_original_page(
                &self,
                tip: Hash64,
                after: Option<Hash64>,
            ) -> io::Result<(Vec<(Hash64, Hash64)>, Option<Hash64>)> {
                self.scans.lock().unwrap().push((tip, after));
                Ok((vec![], after.is_none().then_some(self.cursor)))
            }
            fn palw_qf1_material_duties(
                &self,
                tip: Hash64,
                _: Hash64,
                after: Option<Hash64>,
                limit: usize,
            ) -> io::Result<PanelMaterialDuties> {
                assert_eq!(limit, 64);
                self.scans.lock().unwrap().push((tip, after));
                Ok(PanelMaterialDuties { draws: vec![], next_after: after.is_none().then_some(self.cursor) })
            }
        }
        let d = tempfile::tempdir().unwrap();
        let a = Hash64::from_u64_word(8);
        let b = Hash64::from_u64_word(9);
        let cursor = Hash64::from_u64_word(10);
        for name in ["panel-material.seed", "ready-fee.seed"] {
            let path = d.path().join(name);
            fs::write(&path, [8; 32]).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let spec = serde_json::json!({"maximum_fee_sompi":1_000_000,"outpoints":[[null,null,null,null],[null,null,null,null]],
            "panel_material":{"outpoints":[format!("{a}:0"),format!("{b}:0")],"end_record":false}});
        fs::write(d.path().join("ready-fees.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
        let mut fees = ReadyFees::open(d.path()).unwrap().unwrap();
        let reader = Arc::new(Reader { scans: Default::default(), cursor });
        let instance: Arc<dyn ConsensusApi> = reader.clone();
        fees.bind_material_view(Arc::downgrade(&instance), 1);
        let config = Config::new(Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12)));
        for tip in [a, a, a, b, a] {
            assert!(fees.material_pair(reader.as_ref(), &config, tip).unwrap().is_none());
        }
        assert_eq!(*reader.scans.lock().unwrap(), [(a, None), (a, Some(cursor)), (b, None), (a, None)]);
        // An equal tip can survive both a pruning import and adoption of a new DB.
        fees.bind_material_view(Arc::downgrade(&instance), 1);
        fees.material_pair(reader.as_ref(), &config, a).unwrap();
        fees.bind_material_view(Arc::downgrade(&instance), 2);
        fees.material_pair(reader.as_ref(), &config, a).unwrap();
        assert_eq!(&reader.scans.lock().unwrap()[4..], &[(a, Some(cursor)), (a, None)]);
        let replaced = Arc::new(Reader { scans: Default::default(), cursor });
        let replacement: Arc<dyn ConsensusApi> = replaced.clone();
        fees.bind_material_view(Arc::downgrade(&replacement), 2);
        fees.material_pair(replaced.as_ref(), &config, a).unwrap();
        assert_eq!(*replaced.scans.lock().unwrap(), [(a, None)]);

        // Continue into later draw pages on extension, then revisit the prefix at that same tip.
        for tip in [b, b] {
            assert!(fees.material_pair(replaced.as_ref(), &config, tip).unwrap().is_none());
        }
        assert_eq!(*replaced.scans.lock().unwrap(), [(a, None), (b, Some(cursor)), (b, None)]);

        let mut spec = spec;
        spec["panel_material"]["public_request"] = true.into();
        fs::write(d.path().join("ready-fees.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
        reader.scans.lock().unwrap().clear();
        let mut public = ReadyFees::open(d.path()).unwrap().unwrap();
        public.material_pair(reader.as_ref(), &config, a).unwrap();
        drop(public);
        let mut resumed = ReadyFees::open(d.path()).unwrap().unwrap();
        resumed.bind_material_view(Arc::downgrade(&instance), 1);
        for tip in [b, b, a] {
            assert!(resumed.material_pair(reader.as_ref(), &config, tip).unwrap().is_none());
        }
        assert_eq!(*reader.scans.lock().unwrap(), [(a, None), (b, Some(cursor)), (b, None), (a, None)]);

        // The private seat cannot leave its owner. A public cursor can,
        // but may never advance past an interrupted or replaced view.
        assert!(fees.take_public_read().is_none());
        let owner = Mutex::new(resumed);
        let mut read = owner.lock().unwrap().take_public_read().unwrap();
        assert!(owner.try_lock().unwrap().take_public_read().is_none());
        let stale = read.select(reader.as_ref(), &config, a, || {
            assert!(owner.try_lock().is_ok());
            false
        });
        assert_eq!(stale.err().unwrap().kind(), io::ErrorKind::WouldBlock);
        owner.lock().unwrap().restore_public_read(read, false).unwrap();
        let mut fresh = owner.lock().unwrap().take_public_read().unwrap();
        assert!(fresh.select(reader.as_ref(), &config, a, || true).unwrap().is_none());
        owner.lock().unwrap().restore_public_read(fresh, true).unwrap();
        assert_eq!(&reader.scans.lock().unwrap()[4..], &[(a, Some(cursor)), (a, None)]);

        let points = owner.lock().unwrap().task_points(a, MaterialTask::Request).unwrap();
        let mut pair = SelectedPair {
            funding: points.map(|point| (point, selected_coin(reader.as_ref(), point).unwrap().unwrap())),
            packets: [vec![], vec![]],
        };
        assert!(pair.still_funded(reader.as_ref()).unwrap());
        pair.funding[1].1.amount -= 1;
        assert!(!pair.still_funded(reader.as_ref()).unwrap());
    }

    #[test]
    fn deferred_material_retries_only_unavailable_history() {
        use kaspa_database::prelude::StoreError;
        assert!(opening_source_unavailable(&io::ErrorKind::NotFound.into()));
        assert!(opening_source_unavailable(&io::ErrorKind::WouldBlock.into()));
        assert!(opening_source_unavailable(&io::Error::other(StoreError::LocalResourceUnavailable("restoring".into()))));
        assert!(!opening_source_unavailable(&invalid("opening commitment differs")));
        assert!(!opening_source_unavailable(&io::ErrorKind::PermissionDenied.into()));
    }

    #[test]
    fn unmatched_change_advances_only_the_original_cursor_and_revisits() {
        let [tip, first, second] = [1, 2, 3].map(Hash64::from_u64_word);
        let mut scan = None;
        let mut deferred = false;
        for original in [first, second] {
            defer_pair_retry(&mut scan, &mut deferred, tip, original);
            assert_eq!(scan, Some((tip, Some(original))));
            assert!(deferred);
        }
    }

    #[test]
    fn indexed_answer_finishes_the_page_walk_and_rechecks_earlier_bookings() {
        use kaspa_consensus_core::palw_tb1::panel_material::PendingOpeningPage;

        struct Reader {
            daa: std::sync::atomic::AtomicU64,
            scans: Mutex<Vec<(Hash64, Option<Vec<u8>>)>>,
        }
        impl ConsensusApi for Reader {
            fn get_virtual_daa_score(&self) -> u64 {
                self.daa.load(std::sync::atomic::Ordering::Relaxed)
            }
            fn is_chain_ancestor_of(
                &self,
                low: Hash64,
                high: Hash64,
            ) -> kaspa_consensus_core::errors::consensus::ConsensusResult<bool> {
                Ok(low == Hash64::from_u64_word(1) && high == Hash64::from_u64_word(2))
            }
            fn palw_qf1_pending_opening_page(
                &self,
                tip: Hash64,
                _: Option<Hash64>,
                after: Option<&[u8]>,
            ) -> io::Result<PendingOpeningPage> {
                self.scans.lock().unwrap().push((tip, after.map(<[u8]>::to_vec)));
                Ok(PendingOpeningPage { next: after.is_none().then(|| vec![1]), ..Default::default() })
            }
        }
        let directory = tempfile::tempdir().unwrap();
        let [a, b] = [1, 2].map(Hash64::from_u64_word);
        let spec = serde_json::from_value(serde_json::json!({
            "discover_original": true, "discover_openings": true, "outpoints": [format!("{a}:0"),format!("{b}:0")]
        }))
        .unwrap();
        let mut answer = PanelAnswer {
            spec,
            directory: directory.path().into(),
            points: [a, b].map(|hash| TransactionOutpoint::new(hash, 0)),
            next_fee_pairs: vec![],
            retry_inputs: None,
            opening_scan: None,
            scan: None,
            deferred: false,
        };
        let reader = Reader { daa: 10.into(), scans: Default::default() };
        let page = Some(vec![1]);
        for (tip, daa) in [(a, 10), (b, 11), (b, 11), (b, 12), (b, 12), (a, 10), (a, 10), (a, 10)] {
            reader.daa.store(daa, std::sync::atomic::Ordering::Relaxed);
            assert!(answer.discovered_reply(&reader, tip).unwrap().is_none());
        }
        assert_eq!(
            *reader.scans.lock().unwrap(),
            [(a, None), (b, page.clone()), (b, None), (b, page.clone()), (b, None), (a, None), (a, page)]
        );
    }

    #[test]
    fn ready_fee_uses_only_the_named_input_and_payer_change_within_cap() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        assert!(ReadyFees::open(p).unwrap().is_none());
        let mut rows: [[Option<String>; 4]; 2] = Default::default();
        let point = TransactionOutpoint::new(Hash64::from_u64_word(5), 1);
        rows[1][2] = Some(format!("{}:{}", point.transaction_id, point.index));
        let write = |rows: &[[Option<String>; 4]; 2]| {
            fs::write(
                p.join("ready-fees.json"),
                serde_json::to_vec(&serde_json::json!({
                    "maximum_fee_sompi":1_000_000,"outpoints":rows
                }))
                .unwrap(),
            )
            .unwrap()
        };
        write(&rows);
        let seed = p.join("ready-fee.seed");
        fs::write(&seed, [6; 32]).unwrap();
        fs::set_permissions(seed, fs::Permissions::from_mode(0o600)).unwrap();
        let mut fees = ReadyFees::open(p).unwrap().unwrap();
        assert_eq!(fees.point(0, 2), None);
        assert_eq!(fees.point(1, 2), Some(point));
        let payer = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &kaspa_hashes::blake2b_512_address_payload(fees.payer.verification_key.as_ref()).as_bytes(),
        );
        let coin = UtxoEntry::new(25_000_000, payer.clone(), 0, false);
        let mut params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        params.palw_fast_final600 = None;
        let config = Config::new(params);
        fees.bind_operation_policy(&config.params).unwrap();
        let payload = vec![5; 3521];
        struct FundingReader {
            point: TransactionOutpoint,
            coin: UtxoEntry,
            locked: bool,
            transitional: bool,
            selected: Option<bool>,
        }
        impl ConsensusApi for FundingReader {
            fn is_consensus_in_transitional_ibd_state(&self) -> bool {
                self.transitional
            }
            fn get_sink(&self) -> Hash64 {
                Hash64::from_u64_word(500)
            }
            fn get_virtual_daa_score(&self) -> u64 {
                100
            }
            fn get_virtual_utxo_entry(&self, point: TransactionOutpoint) -> Option<UtxoEntry> {
                (point == self.point).then(|| self.coin.clone())
            }
            fn get_checked_virtual_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
                Ok(self.get_virtual_utxo_entry(point))
            }
            fn get_checked_selected_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
                match self.selected {
                    Some(true) => Ok(self.get_virtual_utxo_entry(point)),
                    Some(false) => Ok(None),
                    None => Err(io::Error::other("unavailable selected snapshot")),
                }
            }
            fn pruning_import_status(
                &self,
            ) -> kaspa_consensus_core::errors::pruning::PruningImportResult<(
                kaspa_consensus_core::pruning::PruningImportSessionStateV1,
                bool,
            )> {
                Ok((Default::default(), true))
            }
            fn palw_locked_bond_outpoints_checked_v3(
                &self,
            ) -> Result<Vec<TransactionOutpoint>, kaspa_consensus_core::palw_state_v2::PalwStateV2Error> {
                Ok(if self.locked { vec![self.point] } else { Vec::new() })
            }
        }
        let mut reader = FundingReader { point, coin: coin.clone(), locked: false, transitional: true, selected: None };
        let wait = fees.fund_unbonded(&reader, &config, reader.get_sink(), point, &coin, payload.clone()).unwrap_err();
        assert_eq!(wait.kind(), io::ErrorKind::WouldBlock);
        reader.transitional = false;
        for selected in [None, Some(false)] {
            reader.selected = selected;
            let err = fees.fund_unbonded(&reader, &config, reader.get_sink(), point, &coin, payload.clone()).unwrap_err();
            assert_eq!(err.kind(), if selected.is_none() { io::ErrorKind::Other } else { io::ErrorKind::WouldBlock });
            assert!(!fs::read_dir(p).unwrap().any(|f| f.unwrap().file_name().to_string_lossy().ends_with(".intent")));
        }
        reader.selected = Some(true);
        reader.locked = true;
        assert!(fees.fund_unbonded(&reader, &config, reader.get_sink(), point, &coin, payload.clone()).is_err());
        reader.locked = false;
        let tx = fees.fund_unbonded(&reader, &config, reader.get_sink(), point, &coin, payload.clone()).unwrap();
        assert_eq!(tx.inputs.len(), 1);
        assert_eq!(tx.inputs[0].previous_outpoint, point);
        assert_eq!(tx.outputs.len(), 1);
        assert_eq!(tx.outputs[0].script_public_key, payer);
        assert_eq!(tx.subnetwork_id, SUBNETWORK_ID_PALW_LIFECYCLE);
        assert_eq!(tx.payload, payload);
        assert_eq!(fees.fund_unbonded(&reader, &config, reader.get_sink(), point, &coin, payload.clone()).unwrap().id(), tx.id());
        assert!(
            fees.fund_unbonded(
                &reader,
                &config,
                reader.get_sink(),
                point,
                &UtxoEntry::new(25_000_000, Default::default(), 0, false),
                payload.clone()
            )
            .is_err()
        );
        use super::super::successor_exchange::SendPermit;
        let mut changed = tx.clone();
        changed.inputs[0].signature_script[0] ^= 1;
        assert!(fees.reserve_funded_send(&[&changed], 10, reader.get_sink()).is_err());
        assert_eq!(fees.reserve_funded_send(&[&tx], 10, reader.get_sink()).unwrap(), SendPermit::Ready);
        assert_eq!(fees.reserve_funded_send(&[&tx], 11, reader.get_sink()).unwrap(), SendPermit::Backoff);
        fees.cap = coin.amount - tx.outputs[0].value - 1;
        assert!(fees.fund_unbonded(&reader, &config, reader.get_sink(), point, &coin, payload).is_err());
        let other = TransactionOutpoint::new(point.transaction_id, point.index + 1);
        for (input, masks, valid) in [(point, [7, 7], false), (other, [7, 3], false), (other, [31, 7], false), (other, [15, 7], true)]
        {
            let spec = serde_json::json!({"maximum_fee_sompi":1_000_000,"outpoints":rows,
                "preparation":{"outpoint":format!("{}:{}", input.transaction_id, input.index),"dealer_masks":masks}});
            fs::write(p.join("ready-fees.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
            assert_eq!(ReadyFees::open(p).is_ok(), valid);
        }
        let unique = format!("{}:{}", point.transaction_id, point.index + 2);
        let prep = format!("{}:{}", other.transaction_id, other.index);
        for (batch, valid) in [
            ([None, None], false),
            ([rows[1][2].clone(), None], false),
            ([None, Some(prep.clone())], false),
            ([Some(unique.clone()), Some(unique.clone())], false),
            ([None, Some(unique)], true),
        ] {
            let spec = serde_json::json!({"maximum_fee_sompi":1_000_000,"outpoints":rows,
                "preparation":{"outpoint":prep,"dealer_masks":[7,7]},
                "publication":{"outboxes":["a","b","c","d"],"batch_outpoints":batch}});
            fs::write(p.join("ready-fees.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
            assert_eq!(ReadyFees::open(p).is_ok(), valid);
        }
        let batch = format!("{}:{}", point.transaction_id, point.index + 2);
        let certificate = format!("{}:{}", point.transaction_id, point.index + 3);
        for (certificates, valid) in [
            ([Some(batch.clone()), None], false),
            ([Some(prep.clone()), None], false),
            ([rows[1][2].clone(), None], false),
            ([None, Some(certificate.clone())], false),
            ([Some(certificate), None], true),
        ] {
            let spec = serde_json::json!({"maximum_fee_sompi":1_000_000,"outpoints":rows,
                "preparation":{"outpoint":prep,"dealer_masks":[7,7]},
                "publication":{"outboxes":["a","b","c","d"],"batch_outpoints":[batch,null],"certificate_outpoints":certificates}});
            fs::write(p.join("ready-fees.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
            assert_eq!(ReadyFees::open(p).is_ok(), valid);
        }
        let panel_key = p.join("panel-material.seed");
        fs::write(&panel_key, [11; 32]).unwrap();
        fs::set_permissions(panel_key, fs::Permissions::from_mode(0o600)).unwrap();
        let funds = [[None::<String>, None, None, None], Default::default()];
        for (second, valid) in [(prep.clone(), false), (batch.clone(), true)] {
            let spec = serde_json::json!({"maximum_fee_sompi":1_000_000,"outpoints":funds,
                "panel_material":{"outpoints":[prep,second],"original":point.transaction_id,
                "end_record":true}});
            fs::write(p.join("ready-fees.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
            let loaded = ReadyFees::open(p);
            assert_eq!(loaded.is_ok(), valid);
            if let Ok(Some(fees)) = loaded {
                assert_eq!(fees.pending_material_points(Hash64::default()).unwrap()[0], other);
                assert!(!fees.requires_exchange());
            }
        }
        rows[0][1] = rows[1][2].clone();
        write(&rows);
        assert!(ReadyFees::open(p).is_err());
    }
}

#[cfg(test)]
#[path = "material_retry_tests.rs"]
mod material_retry_tests;
