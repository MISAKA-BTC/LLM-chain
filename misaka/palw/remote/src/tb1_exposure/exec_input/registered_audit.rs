//! Drive independent replay, public acquisition and filing from a selected Original.
use kaspa_consensus_core::api::ConsensusApi;
use std::{fs::OpenOptions, io::{self, Read}, os::unix::fs::OpenOptionsExt, path::Path};

fn invalid(reason: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.to_string())
}
/// Capacity is a local retry condition, never a fabricated invalid filing.
fn filing_error(reason: kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1<String>) -> io::Error {
    use kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1;
    match reason {
        NativeDecodeErrorV1::Resource(reason) => io::Error::new(io::ErrorKind::WouldBlock, reason.to_string()),
        NativeDecodeErrorV1::Decode(reason) => invalid(reason),
    }
}
use kaspa_consensus_core::{Hash64, palw_qf1::TreeKind, palw_tb1::panel_material::PublicOpening};
use misaka_palw_tir_exec::node::decoder_court::{CourtWeightFile, history};
use crate::tb1_exposure::exec_input::material_request::audit_history_tile;

#[path = "history_discovery.rs"]
mod discovery;
#[path = "minimal_facts.rs"]
pub mod minimal_facts;
pub use discovery::Replay;

/// A P2 positive decision requires every numerical position from the signed O2
/// input and the independently determined stop. Court's partial discovery cache
/// and supplier archives cannot satisfy this function.
pub(crate) fn replay_selected_gc2_match(
    model: &Path, history: &kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::HistoryWork,
    context: &kaspa_consensus_core::palw_gc2::WorkContext, subject: &kaspa_consensus_core::palw_gc2::CertificationSubject,
    original_block: Hash64,
) -> io::Result<bool> {
    use misaka_palw_tir_exec::node::decoder_spec::DecoderSpec;
    if history.original_block != original_block || history.counts != subject.counts || history.roots != subject.roots
        || history.ticket != subject.ticket || history.descriptor != context.model_descriptor
        || history.decoder.spec.inventory_root != context.model_artifact.as_bytes() {
        return Err(invalid("P2 history differs from accepted Original, weights or registered decoder"));
    }
    kaspa_consensus_core::palw_gc2::work_weight(&context.ticket_target, &subject.ticket)
        .map_err(|_| invalid("P2 ticket misses original EXEC target"))?;
    let input = history.selected_gc2_replay_tokens(subject.attempt,subject.work_key)?;
    let artifact = crate::registered_artifact::open_selected(model, context.network_id, history.decoder.class_id, context.model_artifact)?;
    let spec = DecoderSpec::from_artifact(&artifact,history.limit,history.eos).map_err(invalid)?;
    spec.verify_registered_frame(&artifact, &history.decoder.class_id.to_string(), &context.model_descriptor.as_bytes(), &history.frame)
        .map_err(invalid)?;
    let replay = discovery::replay_live_original(&artifact,history,subject.original_id,input)?;
    Ok(replay.matches_original(subject.original_id,original_block))
}

/// The minimal roles observe canonical CCU facts in the same successful
/// numerical replay that reproduced all four Original roots and its Ticket.
pub(crate) fn replay_selected_minimal_facts(
    model: &Path, work: &kaspa_consensus_core::palw_fast_worker_v1::minimal_review::ReplayWorkV1,
    prepared: &mut Option<misaka_palw_tir_exec::node::TirArtifactV1>,
    delivery: Option<&crate::delivery::DeliveryRun>,
) -> io::Result<Option<kaspa_consensus_core::palw_canonical_ccu_v1::CanonicalExecutionFactsV1>> {
    replay_minimal_content(model,prepared,&work.history,&work.context,&work.subject,work.original_block,work.claim,work.meter,delivery)
}
pub(crate) fn replay_minimal_original_facts(model:&Path,
    work:&kaspa_consensus_core::palw_fast_worker_v1::minimal_review::OriginalReplayWorkV1,
    delivery:Option<&crate::delivery::DeliveryRun>,
)->io::Result<Option<kaspa_consensus_core::palw_canonical_ccu_v1::CanonicalExecutionFactsV1>>{
    replay_minimal_content(model,&mut None,&work.history,&work.context,&work.subject,work.original_block,work.claim,work.meter,delivery)
}
fn replay_minimal_content(model:&Path,prepared:&mut Option<misaka_palw_tir_exec::node::TirArtifactV1>,
    history:&kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::HistoryWork,
    context:&kaspa_consensus_core::palw_gc2::WorkContext,subject:&kaspa_consensus_core::palw_gc2::CertificationSubject,
    original_block:Hash64,claim:Hash64,meter_policy:kaspa_consensus_core::palw_canonical_ccu_v1::CanonicalMeterPolicyV1,
    delivery:Option<&crate::delivery::DeliveryRun>,
)->io::Result<Option<kaspa_consensus_core::palw_canonical_ccu_v1::CanonicalExecutionFactsV1>>{
    use misaka_palw_tir_exec::node::decoder_spec::DecoderSpec;
    use kaspa_consensus_core::palw_canonical_ccu_v1::CheckedTirMeterV1;
    if history.original_block != original_block || claim != subject.original_id
        || history.counts != subject.counts || history.roots != subject.roots || history.ticket != subject.ticket
        || history.descriptor != context.model_descriptor
        || history.decoder.spec.inventory_root != context.model_artifact.as_bytes()
    { return Err(invalid("minimal replay differs from accepted Original and registered decoder")); }
    kaspa_consensus_core::palw_gc2::work_weight(&context.ticket_target, &subject.ticket)
        .map_err(|_| invalid("minimal replay Ticket misses original frozen target"))?;
    let input = history.selected_gc2_replay_tokens(subject.attempt, subject.work_key)?;
    // Keep the authenticated container in the caller's single slot. A
    // rebuilt meter and a complete numerical replay are required on every job.
    if prepared.is_none() {
        *prepared = Some(crate::registered_artifact::open_selected_with_delivery(
            model, context.network_id, history.decoder.class_id, context.model_artifact, delivery,
        )?);
    }
    let artifact = prepared.as_ref().ok_or_else(|| invalid("missing selected artifact"))?;
    artifact.check_weights_unmodified().map_err(invalid)?;
    if artifact.class().map_err(invalid)?.class_id(&context.model_artifact) != history.decoder.class_id
        || artifact.inventory_root().map_err(invalid)?.0 != context.model_artifact {
        return Err(invalid("prepared artifact differs from selected replay"));
    }
    let spec = DecoderSpec::from_artifact(artifact, history.limit, history.eos).map_err(invalid)?;
    spec.verify_registered_frame(artifact, &history.decoder.class_id.to_string(),
        &context.model_descriptor.as_bytes(), &history.frame).map_err(invalid)?;
    let meter = CheckedTirMeterV1::compile(&artifact.plan().program.encode(), meter_policy)?;
    let replay = discovery::replay_live_original_with_meter(artifact, history, subject.original_id, input, &meter)?;
    if !replay.matches_original(subject.original_id, original_block) { return Ok(None) }
    replay.canonical_facts().cloned().map(Some).ok_or_else(|| invalid("successful minimal replay lost observed canonical facts"))
}

type AuthenticatedOpening = (Vec<u8>, Vec<[u8; 64]>);

/// Direct supplier exports use the same bounded file format as the serving worker.
/// Unavailable or invalid local bytes leave the public acquisition path available.
pub(super) fn acquire(native: &dyn ConsensusApi, tip: Hash64, claim: Hash64,
    work: &kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::HistoryWork,
    directory: Option<&Path>, query: PublicOpening) -> io::Result<Option<AuthenticatedOpening>> {
    acquire_with_parent(native, tip, claim, work, directory, query, None)
}

/// A ticket assembly may already hold the authenticated Trace row for this
/// position on this exact view. Never retain it beyond the current assembly.
pub(super) fn acquire_with_parent(native: &dyn ConsensusApi, tip: Hash64, claim: Hash64,
    work: &kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::HistoryWork,
    directory: Option<&Path>, query: PublicOpening, parent: Option<&[u8]>) -> io::Result<Option<AuthenticatedOpening>> {
    use kaspa_consensus_core::palw_tb1::panel_material::{authenticate_direct_opening, material_reply_max_bytes, MAX_TRACE_PATH_DEPTH};
    if let Some(dir)=directory { super::opening_journal::payload_retirement::require_available(dir,claim)?; }
    if let Some(selected) = native.palw_qf1_public_opening(tip, claim, query)? { return Ok(Some(selected)); }
    let Some(directory) = directory else { return Ok(None) };
    let name = match query.tile {
        Some(tile) => format!("trace-{}-{tile}.opening", query.index),
        None => format!("{}-{}.opening", query.tree as u8, query.index),
    };
    let path = directory.join(claim.to_string()).join(name);
    let fetched = if query.tile.is_some() && parent.is_none() {
        acquire(native, tip, claim, work, Some(directory), PublicOpening { tile: None, ..query })?
    } else { None };
    let parent = parent.or_else(|| fetched.as_ref().map(|p| p.0.as_slice()));
    let authenticate = |bytes: &[u8]| authenticate_direct_opening(work, query, parent, bytes);
    let cap = material_reply_max_bytes(MAX_TRACE_PATH_DEPTH) as u64;
    let export = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path);
    if let Ok(file) = export
        && file.metadata().is_ok_and(|meta| meta.is_file() && meta.len() <= cap)
    {
        let mut bytes = Vec::new();
        if file.take(cap + 1).read_to_end(&mut bytes).is_ok() && bytes.len() as u64 <= cap
            && let Some(opening) = authenticate(&bytes)
        {
            return Ok(Some(opening));
        }
    }
    if work.local_cache_until.is_some()
        && let Ok(bytes) = super::opening_journal::opening(directory, claim, work, query, None)
    {
        return Ok(authenticate(&bytes));
    }
    Ok(None)
}

struct Lane {
    position: u32,
    layer: u16,
    node: u16,
    lane: u32,
}

pub fn audit_live_original(native: &dyn ConsensusApi, tip: Hash64, claim: Hash64, model: &Path, directory: Option<&Path>, cache: &mut Option<Replay>)
    -> io::Result<Option<[Vec<u8>; 2]>> {
    audit_live_original_for(native, tip, claim, model, directory, cache, None)
}

pub fn audit_live_original_for(native: &dyn ConsensusApi, tip: Hash64, claim: Hash64, model: &Path, directory: Option<&Path>, cache: &mut Option<Replay>, payer: Option<Hash64>)
    -> io::Result<Option<[Vec<u8>; 2]>> {
    if let Some(dir)=directory { super::opening_journal::payload_retirement::require_available(dir,claim)?; }
    let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
    let result = next_pair(native, tip, epoch, claim, model, directory, cache, payer)?;
    super::check_audit_view(native, tip, epoch)?;
    Ok(result)
}

/// Resolve the selected seat's terminal-material handoff on the holder's own chain.
pub fn audit_terminal_handoff(native: &dyn ConsensusApi, tip: Hash64, claim: Hash64, original: Hash64,
    directory: &Path, payer: Hash64) -> io::Result<Option<[Vec<u8>; 2]>> {
    super::opening_journal::payload_retirement::require_available(directory,claim)?;
    let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
    let Some(work) = native.palw_qf1_history_work(tip, claim)? else { return Ok(None) };
    if work.original_block != original { return Ok(None); }
    let result = match discovery::terminal_openings(native, tip, claim, &work, Some(directory))? {
        discovery::Finding::Request(openings) => native.palw_qf1_public_opening_request(tip, claim, &openings)?,
        discovery::Finding::Filing(wire) => native.palw_qf1_history_filing_for(tip, claim, &wire, Some(payer))?,
        _ => return Err(invalid("unexpected terminal investigation step")),
    };
    super::check_audit_view(native, tip, epoch)?;
    Ok(result)
}

/// A hint about the first unavailable input of a localized arithmetic filing.
#[derive(Clone, Copy)]
struct PendingOperand {
    tip: Hash64,
    epoch: u64,
    opening: PublicOpening,
}

impl PendingOperand {
    fn applies(&self, tip: Hash64, epoch: u64, ancestor: impl FnOnce(Hash64, Hash64) -> io::Result<bool>) -> io::Result<bool> {
        if self.epoch != epoch { return Ok(false); }
        if self.tip == tip { return Ok(true); }
        ancestor(self.tip, tip)
    }
}

fn next_pair(native: &dyn ConsensusApi, tip: Hash64, epoch: u64, claim: Hash64, model: &Path, directory: Option<&Path>, cache: &mut Option<Replay>, payer: Option<Hash64>)
    -> io::Result<Option<[Vec<u8>; 2]>> {
    if matches!(native.palw_qf1_selected_verdict(tip, claim)?,
        Some((kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::Refuted, _))) {
        *cache = None;
        return Ok(None);
    }
    let Some(work) = native.palw_qf1_history_work(tip, claim)? else {
        *cache = None;
        return Ok(None);
    };
    // The caller may lend a previous Claim's replay. Invalidate before even
    // looking at pending requests or returning an availability wait.
    if let Some(replay) = cache.as_ref()
        && replay.local_replay_key != work.local_replay_key_v1(claim)? {
        *cache = None;
    }
    if let Some(replay) = cache.as_mut() {
        if let Some(wait) = replay.pending_operand.take()
            && replay.claim == claim && replay.original_block == work.original_block
            && wait.applies(tip, epoch, |prior, current| {
                use kaspa_consensus_core::errors::consensus::ConsensusError;
                match native.is_chain_ancestor_of(prior, current) {
                    Ok(value) => Ok(value),
                    Err(ConsensusError::BlockNotFound(_) | ConsensusError::MissingData(_)) => Ok(false),
                    Err(error) => Err(io::Error::other(error)),
                }
            })?
            && acquire(native, tip, claim, &work, directory, wait.opening)?.is_none() {
            // Re-quote on each view: a nested coordinate may first need its
            // parent, and available funding, stock and service windows can move.
            replay.pending_operand = Some(PendingOperand { tip, ..wait });
            return native.palw_qf1_public_opening_request(tip, claim, &[wait.opening]);
        }
    }
    let lane = match discovery::discover(native, tip, claim, model, &work, directory, cache)? {
        discovery::Finding::Filing(wire) => return native.palw_qf1_history_filing_for(tip, claim, &wire, payer),
        discovery::Finding::Lane(lane) => lane,
        discovery::Finding::Request(openings) => {
            return native.palw_qf1_public_opening_request(tip, claim, &openings);
        }
        discovery::Finding::Matches => return Ok(None),
    };
    let q = history::Request { spec: work.descriptor.as_bytes(), attempt: work.attempt, ticket: work.ticket,
        position: lane.position, layer: lane.layer, node: lane.node, lane: lane.lane };
    let model = CourtWeightFile::open(model).map_err(invalid)?;
    let mut missing = None;
    let mut read_error = None;
    let mut load = |position: u32, tile: u32| {
        use kaspa_consensus_core::palw_qf1::hex64_history::{TOKEN_OPERAND, token_operand, token_position};
        let opening = if tile == TOKEN_OPERAND { token_position(work.counts[0], position) } else {
            PublicOpening { tree: TreeKind::Trace, index: u64::from(position), tile: Some(tile) }
        };
        let operand = if tile == TOKEN_OPERAND {
            acquire(native, tip, claim, &work, directory, opening).and_then(|row| row.map(|(record, path)| {
                token_operand(&work.counts, &work.roots, &record, &path.concat()).map_err(invalid)
            }).transpose())
        } else { audit_history_tile(native, tip, claim, &work, position, tile, directory) };
        match operand {
            Ok(Some(data)) => Ok(data),
            Ok(None) => {
                missing = Some(opening);
                Err("public tile pending".to_owned())
            }
            Err(e) => { read_error = Some(e); Err("public tile lookup failed".to_owned()) }
        }
    };
    let result = history::prepare(&model, work.limit, work.eos, &work.frame, &q, &mut load)
        .map_err(kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Decode)
        .and_then(|params| {
            use kaspa_consensus_core::palw_qf1::hex64_history::{local_filing_native_v1, retained_filing_native_v1};
            let filing = if work.local_cache_until.is_some() { local_filing_native_v1(&params, &q, &mut load)? }
                else { retained_filing_native_v1(&params, &q, &mut load)? };
            Ok(filing.map(|wire| (params, wire)))
        });
    if let Some(error) = read_error { return Err(error); }
    if let Some(opening) = missing {
        if let Some(replay) = cache.as_mut() { replay.pending_operand = Some(PendingOperand { tip, epoch, opening }); }
        return native.palw_qf1_public_opening_request(tip, claim, &[opening]);
    }
    match result.map_err(filing_error)? {
        Some((_, filing)) if work.local_cache_until.is_some() => native.palw_qf1_history_filing_for(tip, claim, &filing, payer),
        Some((params, filing)) => native.palw_qf1_next_history_step(tip, claim, &params, &filing),
        None => Ok(None),
    }
}

#[cfg(test)]
mod pending_operand_tests {
    use super::*;

    #[test]
    fn local_filing_capacity_is_retryable_and_malformed_input_is_not() {
        use kaspa_consensus_core::palw_native_resource_v1::{NativeCoverageV1, NativeDecodeErrorV1};
        let capacity = NativeDecodeErrorV1::Resource(NativeCoverageV1::unsupported::<Replay>(
            "Court inventory", "local allocation unavailable"));
        assert_eq!(filing_error(capacity).kind(), io::ErrorKind::WouldBlock);
        assert_eq!(filing_error(NativeDecodeErrorV1::Decode("bad operand".to_owned())).kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn only_the_same_import_and_selected_descendants_keep_the_wait() {
        let id = Hash64::from_u64_word;
        let wait = PendingOperand { tip: id(1), epoch: 4, opening: PublicOpening { tree: TreeKind::Input, index: 3, tile: None } };
        assert!(wait.applies(id(1), 4, |_, _| panic!("same tip")).unwrap());
        assert!(!wait.applies(id(1), 6, |_, _| panic!("new import")).unwrap());
        assert!(wait.applies(id(2), 4, |a, b| Ok((a, b) == (id(1), id(2)))).unwrap());
        assert!(!wait.applies(id(3), 4, |_, _| Ok(false)).unwrap());
        assert!(wait.applies(id(3), 4, |_, _| Err(io::ErrorKind::InvalidData.into())).is_err());
    }
}
