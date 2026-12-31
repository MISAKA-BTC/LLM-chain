//! Independent replay of a selected Original followed by authenticated first-difference descent.
#[path = "history_discovery/canonical_trace.rs"]
mod canonical_trace;
use super::*;
use kaspa_consensus_core::{
    palw_carriage::PALW_CARRIAGE_MAX_OPENINGS_PER_CALL,
    palw_prompt_ids_v1::prompt_token_ids_root_v1,
    palw_tb1::qf1_terminal_carrier::{HistoryInputTokens, HistoryWork, Qf1TerminalRelation},
};
use misaka_palw_tir_exec::{
    TirExecutor,
    node::{TirArtifactV1, decoder_spec::DecoderSpec, decoder_trace::DecoderPositionTrace, decoder_work::DecoderWork},
    readout::DecoderReadout,
};

struct Position {
    tiles: u32,
    root: Hash64,
    first_readout: Option<u64>,
}

pub struct Replay {
    pub local_cache_until: Option<u64>,
    pub(super) claim: Hash64,
    pub(super) original_block: Hash64,
    pub(super) pending_operand: Option<PendingOperand>,
    inputs: HistoryInputTokens,
    positions: Vec<Position>,
    matches: bool,
    facts: Option<kaspa_consensus_core::palw_canonical_ccu_v1::CanonicalExecutionFactsV1>,
    roots: [Hash64; 4],
    last: u32,
    post_slot: u32,
    post_occurrence: u32,
    local_openings: LocalPositionOpenings,
}

/// Only locally reproduced openings are reusable across tips. Remote evidence
/// and pending requests are always read again from the selected branch.
#[derive(Default)]
struct LocalPositionOpenings {
    position: Option<u32>,
    tiles: std::collections::BTreeMap<u32, (Vec<u8>, Vec<Hash64>)>,
}

impl LocalPositionOpenings {
    fn get_or_open(
        &mut self,
        position: u32,
        tile: u32,
        count: u32,
        open: impl FnOnce() -> io::Result<(Vec<u8>, Vec<Hash64>)>,
    ) -> io::Result<&(Vec<u8>, Vec<Hash64>)> {
        if count == 0 || tile >= count {
            return Err(invalid("tile outside local position"));
        }
        if self.position != Some(position) {
            self.tiles.clear();
            self.position = Some(position);
        }
        if !self.tiles.contains_key(&tile) {
            let opening = open()?;
            // One leftmost probe and one new probe per level suffice on a
            // single descent. Competing branches may visit other subtrees.
            let limit = (1 + u32::BITS - (count - 1).leading_zeros()) as usize;
            if self.tiles.len() >= limit {
                self.tiles.clear();
            }
            self.tiles.insert(tile, opening);
        }
        Ok(self.tiles.get(&tile).expect("local opening present"))
    }
}

impl Replay {
    pub fn matches_original(&self, claim: Hash64, block: Hash64) -> bool {
        self.matches && self.claim == claim && self.original_block == block
    }
    pub(super) fn canonical_facts(&self) -> Option<&kaspa_consensus_core::palw_canonical_ccu_v1::CanonicalExecutionFactsV1> {
        self.facts.as_ref()
    }
}

pub(super) enum Finding {
    Lane(Lane),
    Filing(Vec<u8>),
    Request(Vec<PublicOpening>),
    Matches,
}

fn step(
    artifact: &TirArtifactV1,
    exec: &mut TirExecutor<'_>,
    readout: &DecoderReadout,
    input_len: usize,
    token: u32,
    row: &mut Vec<u8>,
    trace: &mut DecoderPositionTrace,
) -> io::Result<()> {
    if (exec.pos() as usize) + 1 < input_len {
        exec.step(token, trace).map_err(invalid)?;
    } else {
        trace.observe_readout(readout.slot);
        readout.step_with_trace(exec, token, row, trace).map_err(invalid)?;
    }
    artifact.check_weights_unmodified().map_err(invalid)
}

pub(super) fn replay_live_original(
    artifact: &TirArtifactV1,
    work: &HistoryWork,
    claim: Hash64,
    inputs: HistoryInputTokens,
) -> io::Result<Replay> {
    replay_live_original_inner(artifact, work, claim, inputs, None)
}
pub(super) fn replay_live_original_with_meter(
    artifact: &TirArtifactV1,
    work: &HistoryWork,
    claim: Hash64,
    inputs: HistoryInputTokens,
    meter: &kaspa_consensus_core::palw_canonical_ccu_v1::CheckedTirMeterV1,
) -> io::Result<Replay> {
    replay_live_original_inner(artifact, work, claim, inputs, Some(meter))
}
fn replay_live_original_inner(
    artifact: &TirArtifactV1,
    work: &HistoryWork,
    claim: Hash64,
    inputs: HistoryInputTokens,
    meter: Option<&kaspa_consensus_core::palw_canonical_ccu_v1::CheckedTirMeterV1>,
) -> io::Result<Replay> {
    let spec = DecoderSpec::from_artifact(artifact, work.limit, work.eos).map_err(invalid)?;
    DecoderSpec::from_hex64_preimages(&work.descriptor.as_bytes(), &spec.encode(), &work.frame).map_err(invalid)?;
    let readout = DecoderReadout::resolve(artifact.plan()).map_err(invalid)?;
    let mut committed = DecoderWork::new(work.attempt, work.descriptor.as_bytes(), &inputs, readout.width).map_err(invalid)?;
    let mut exec = TirExecutor::new(artifact.plan(), artifact.params()).map_err(invalid)?;
    let mut positions = Vec::new();
    let mut generated = Vec::new();
    let mut routes = Vec::new();
    let mut route_values = 0u64;
    let mut row = Vec::new();
    let mut token = *inputs.first().ok_or_else(|| invalid("empty registered input"))?;
    loop {
        let pos = exec.pos();
        let mut trace = DecoderPositionTrace::new(pos);
        if let Some(meter) = meter {
            canonical_trace::step(
                artifact,
                &mut exec,
                &readout,
                inputs.len(),
                token,
                &mut row,
                &mut trace,
                meter,
                &mut routes,
                &mut route_values,
            )?;
        } else {
            step(artifact, &mut exec, &readout, inputs.len(), token, &mut row, &mut trace)?;
        }
        let (count, root) = trace.commitment(&work.descriptor.as_bytes()).map_err(invalid)?;
        let first_readout = trace.readout_first_tile();
        committed.position(pos, count, root, first_readout.map(|i| (i, row.as_slice()))).map_err(invalid)?;
        positions.push(Position { tiles: u32::try_from(count).map_err(invalid)?, root, first_readout });
        if let Some(next) = inputs.get(pos as usize + 1) {
            token = *next;
            continue;
        }
        let (_, logits) = exec.logits();
        if logits.is_empty() {
            return Err(invalid("empty registered decoder logits"));
        }
        let mut best = 0;
        for j in 1..logits.len() {
            if logits.get(j) > logits.get(best) {
                best = j;
            }
        }
        token = u32::try_from(best).map_err(invalid)?;
        generated.push(token);
        if Some(token) == work.eos || generated.len() == work.limit as usize {
            break;
        }
    }
    let result = committed.finish(&generated, work.eos, work.limit).map_err(invalid)?;
    let matches = result.counts == work.counts && result.roots == work.roots && result.ticket == work.ticket;
    let facts = meter
        .map(|meter| {
            use kaspa_consensus_core::palw_canonical_ccu_v1::{CanonicalExecutionFactsV1, CanonicalStopV1};
            let last_token = *generated.last().ok_or_else(|| invalid("canonical replay generated no token"))?;
            let facts = CanonicalExecutionFactsV1 {
                version: 1,
                input_tokens: u32::try_from(inputs.len()).map_err(invalid)?,
                generated_tokens: u32::try_from(generated.len()).map_err(invalid)?,
                stop: if Some(last_token) == work.eos { CanonicalStopV1::Eos } else { CanonicalStopV1::Limit },
                last_token,
                reused_prefix: None,
                routes,
            };
            facts.check_original_counts(result.counts, &work.decoder)?;
            facts.check_meter(meter)?;
            Ok::<_, io::Error>(facts)
        })
        .transpose()?;
    let mut tokens = inputs;
    work.append_replay_generated_prefix(&mut tokens, &generated[..generated.len() - 1])?;
    let post = artifact.plan().program.schedule.layers.len() + 1;
    Ok(Replay {
        local_cache_until: work.local_cache_until,
        post_slot: artifact.plan().slot_bases[post],
        post_occurrence: u32::try_from(post).map_err(invalid)?,
        local_openings: LocalPositionOpenings::default(),
        pending_operand: None,
        claim,
        original_block: work.original_block,
        inputs: tokens,
        positions,
        matches,
        facts,
        roots: result.roots,
        last: *generated.last().expect("nonempty answer"),
    })
}

fn local_tile(
    model: &Path,
    work: &HistoryWork,
    inputs: &[u32],
    target: &Position,
    pos: u32,
    index: u32,
) -> io::Result<(Vec<u8>, Vec<Hash64>)> {
    let artifact = TirArtifactV1::open(model).map_err(invalid)?;
    let readout = DecoderReadout::resolve(artifact.plan()).map_err(invalid)?;
    let mut exec = TirExecutor::new(artifact.plan(), artifact.params()).map_err(invalid)?;
    let input_len = usize::try_from(work.counts[0]).map_err(invalid)?;
    let mut row = Vec::new();
    for at in 0..=pos {
        let token = inputs[at as usize];
        if at < pos {
            exec.step(token, &mut misaka_palw_tir_exec::NoSink).map_err(invalid)?;
            continue;
        }
        let mut trace = DecoderPositionTrace::with_opening(pos, target.tiles, index).map_err(invalid)?;
        step(&artifact, &mut exec, &readout, input_len, token, &mut row, &mut trace)?;
        if trace.commitment(&work.descriptor.as_bytes()).map_err(invalid)?.1 != target.root {
            return Err(invalid("local replay position changed"));
        }
        let proof = trace.into_opening().map_err(invalid)?;
        let (_, operand) = proof.opened.into_iter().next().ok_or_else(|| invalid("missing local tile"))?;
        return Ok((operand.bytes, proof.siblings));
    }
    Err(invalid("missing local position"))
}

fn filing(work: &HistoryWork, relation: Qf1TerminalRelation, wire: &[u8]) -> io::Result<Finding> {
    use kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1TerminalCarrier;
    let packet = Qf1TerminalCarrier { original_block: work.original_block, relation, disclosure: wire };
    Ok(Finding::Filing(packet.encode().map_err(|_| invalid("oversized direct disclosure"))?))
}

fn changed_lane(position: u32, actual: &[u8], expected: &[u8]) -> io::Result<Lane> {
    let rank = *expected.get(14).ok_or_else(|| invalid("short local tile header"))?;
    let header = 20 + usize::from(rank) * 4;
    if expected.len() < header || actual.len() != expected.len() || actual[..header] != expected[..header] {
        return Err(invalid("committed tile geometry differs from registered program"));
    }
    let count = usize::from(expected[header - 1]);
    let bytes = expected.len() - header;
    if !(1..=64).contains(&count) || bytes == 0 || !bytes.is_multiple_of(count) {
        return Err(invalid("invalid local tile extent"));
    }
    let offset =
        expected[header..].iter().zip(&actual[header..]).position(|(a, b)| a != b).ok_or_else(|| invalid("identical tile"))?
            / (bytes / count);
    let first = u32::from_le_bytes(expected[header - 5..header - 1].try_into().unwrap());
    Ok(Lane {
        position,
        node: u16::from_le_bytes(expected[11..13].try_into().unwrap()),
        layer: u16::from_le_bytes(expected[9..11].try_into().unwrap()),
        lane: first.checked_add(offset as u32).ok_or_else(|| invalid("tile offset overflow"))?,
    })
}

fn descriptor_bytes(work: &HistoryWork, wire: &mut Vec<u8>) {
    let base = work.decoder.spec.encode();
    wire.extend((base.len() as u32).to_le_bytes());
    wire.extend((work.frame.len() as u32).to_le_bytes());
    wire.extend(base);
    wire.extend(&work.frame);
}

fn headers(work: &HistoryWork, wire: &mut Vec<u8>) {
    for (count, root) in work.counts.iter().zip(work.roots) {
        wire.extend(count.to_le_bytes());
        wire.extend(root.as_bytes());
    }
}

fn record_geometry(work: &HistoryWork, tree: TreeKind, index: u64, record: &[u8], path: &[[u8; 64]]) -> io::Result<Finding> {
    let mut wire = vec![2, tree as u8];
    wire.extend(index.to_le_bytes());
    headers(work, &mut wire);
    wire.extend(u16::try_from(record.len()).map_err(invalid)?.to_le_bytes());
    wire.extend(record);
    for hash in path {
        wire.extend(hash);
    }
    filing(work, Qf1TerminalRelation::TraceGeometry, &wire)
}

fn decision_material(
    native: &dyn ConsensusApi,
    tip: Hash64,
    claim: Hash64,
    model: &Path,
    work: &HistoryWork,
    replay: &Replay,
    position: u32,
    first_readout: u64,
    directory: Option<&Path>,
) -> io::Result<Option<Finding>> {
    let decision = u64::from(position) + 1 - work.counts[0];
    let indexed = |tree, index| PublicOpening { tree, index, tile: None };
    let nested = |tile| PublicOpening { tree: TreeKind::Trace, index: u64::from(position), tile: Some(tile) };
    if work.roots[1] != replay.roots[1] {
        let opening = indexed(TreeKind::Answer, decision);
        let Some((record, path)) = acquire(native, tip, claim, work, directory, opening)? else {
            return Ok(Some(Finding::Request(vec![opening])));
        };
        let chosen = record.as_slice().try_into().ok().map(u32::from_le_bytes);
        let Some(chosen) = chosen.filter(|token| *token < work.decoder.vocab) else {
            return record_geometry(work, TreeKind::Answer, decision, &record, &path).map(Some);
        };
        if work.eos == Some(chosen) && decision + 1 < work.counts[1] {
            let mut wire = b"PALWEOS1".to_vec();
            headers(work, &mut wire);
            descriptor_bytes(work, &mut wire);
            wire.extend((decision as u32).to_le_bytes());
            wire.extend(chosen.to_le_bytes());
            for hash in path {
                wire.extend(hash);
            }
            return filing(work, Qf1TerminalRelation::EarlyEos, &wire).map(Some);
        }
        let expected = replay.inputs.get(position as usize + 1).copied().unwrap_or(replay.last);
        if expected != chosen {
            use kaspa_consensus_core::palw_qf1::hex64_tiles::greedy::DecisionLogits;
            let artifact = TirArtifactV1::open(model).map_err(invalid)?;
            let plan = artifact.plan();
            let logits = DecisionLogits::for_node(
                &work.descriptor.as_bytes(),
                position,
                &plan.program,
                &plan.info,
                plan.program.schedule.layers.len() + 1,
                plan.program.logits,
            )
            .map_err(invalid)?;
            let mut wire = Vec::new();
            for value in [position, chosen, expected] {
                wire.extend(value.to_le_bytes());
            }
            for id in [chosen, expected] {
                let index = logits.index(id).map_err(invalid)?;
                let Some(data) = audit_history_tile(native, tip, claim, work, position, index, directory)? else {
                    return Ok(Some(Finding::Request(vec![nested(index)])));
                };
                wire.extend((data.len() as u32).to_le_bytes());
                wire.extend(data);
            }
            for hash in path {
                wire.extend(hash);
            }
            return filing(work, Qf1TerminalRelation::DecodeDecision, &wire).map(Some);
        }
    }
    if work.roots[2] != replay.roots[2] {
        let chunks = work.decoder.spec.width.div_ceil(64);
        for chunk in 0..chunks {
            let lane = chunk * 64;
            let opening = indexed(TreeKind::Readout, decision * u64::from(chunks) + u64::from(chunk));
            let Some((record, path)) = acquire(native, tip, claim, work, directory, opening)? else {
                return Ok(Some(Finding::Request(vec![opening])));
            };
            if record.len() != 8 + 4 * (work.decoder.spec.width - lane).min(64) as usize
                || record.get(..4) != Some((decision as u32).to_le_bytes().as_slice())
                || record.get(4..8) != Some(lane.to_le_bytes().as_slice())
            {
                return record_geometry(work, TreeKind::Readout, opening.index, &record, &path).map(Some);
            }
            let index = u32::try_from(first_readout + u64::from(chunk)).map_err(invalid)?;
            let Some(data) = audit_history_tile(native, tip, claim, work, position, index, directory)? else {
                return Ok(Some(Finding::Request(vec![nested(index)])));
            };
            let mut row = b"PALWROW1".to_vec();
            descriptor_bytes(work, &mut row);
            row.extend(&record[8..]);
            for hash in path {
                row.extend(hash);
            }
            if kaspa_consensus_core::palw_qf1::hex64_tiles::check_ticket_readout(
                &work.descriptor.as_bytes(),
                &work.attempt,
                &work.ticket,
                position,
                lane,
                &data,
                &row,
            )
            .map_err(invalid)?
            .is_some()
            {
                let mut wire = position.to_le_bytes().to_vec();
                wire.extend(lane.to_le_bytes());
                wire.extend((data.len() as u32).to_le_bytes());
                wire.extend(data);
                wire.extend(row);
                return filing(work, Qf1TerminalRelation::ReadoutChunk, &wire).map(Some);
            }
        }
    }
    Ok(None)
}

fn retained_job(dir: Option<&Path>, work: &HistoryWork) -> io::Result<Option<Vec<u32>>> {
    let Some(dir) = dir else { return Ok(None) };
    let path = dir.join(format!("{}.job", work.job));
    let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let size = u64::from(work.job_tokens) * 4;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() != size {
        return Err(invalid("incorrect retained job size"));
    }
    let mut bytes = Vec::new();
    file.take(size + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size {
        return Err(invalid("retained job changed"));
    }
    Ok(Some(bytes.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()))
}

/// Independent Input openings may be fetched together. Recheck the complete
/// job commitment before using any off-chain input in a local replay.
fn direct_job(
    native: &dyn ConsensusApi,
    tip: Hash64,
    claim: Hash64,
    work: &HistoryWork,
    directory: &Path,
) -> io::Result<Option<Vec<u32>>> {
    super::super::opening_journal::payload_retirement::require_available(directory, claim)?;
    if work.local_cache_until.is_none() {
        return Ok(None);
    }
    if let Ok(tokens) = super::super::opening_journal::signed_job(directory, claim, work) {
        return Ok(Some(tokens));
    }
    let first = work.job_input_offset()?;
    let end = first.checked_add(u64::from(work.job_tokens)).ok_or_else(|| invalid("input range overflow"))?;
    let mut tokens = Vec::new();
    let mut index = first;
    while index < end {
        let after = end.min(index.saturating_add(PALW_CARRIAGE_MAX_OPENINGS_PER_CALL as u64));
        let batch = std::thread::scope(|scope| {
            let reads: Vec<_> = (index..after)
                .map(|index| {
                    scope.spawn(move || {
                        acquire(native, tip, claim, work, Some(directory), PublicOpening { tree: TreeKind::Input, index, tile: None })
                    })
                })
                .collect();
            reads
                .into_iter()
                .map(|read| read.join().map_err(|_| invalid("direct Input reader stopped"))?)
                .collect::<io::Result<Vec<_>>>()
        })?;
        for opening in batch {
            let Some((bytes, _)) = opening else { return Ok(None) };
            let Some(id) = bytes.as_slice().try_into().ok().map(u32::from_le_bytes).filter(|id| *id < work.decoder.vocab) else {
                return Ok(None);
            };
            tokens.push(id);
        }
        index = after;
    }
    Ok((prompt_token_ids_root_v1(&tokens).ok() == Some(work.job)).then_some(tokens))
}

pub(super) fn discover(
    native: &dyn ConsensusApi,
    tip: Hash64,
    claim: Hash64,
    model: &Path,
    work: &HistoryWork,
    directory: Option<&Path>,
    cache: &mut Option<Replay>,
) -> io::Result<Finding> {
    if let Some(dir) = directory {
        super::super::opening_journal::payload_retirement::require_available(dir, claim)?;
    }
    if cache.as_ref().is_none_or(|r| (r.claim, r.original_block) != (claim, work.original_block)) {
        // Local job material is an optional acquisition shortcut. Only a matching
        // commitment may replace the selected Input openings, including after restart.
        let local = retained_job(directory, work).ok().flatten().filter(|ids| prompt_token_ids_root_v1(ids).ok() == Some(work.job));
        let local = match (local, directory) {
            (None, Some(dir)) => direct_job(native, tip, claim, work, dir)?,
            (local, _) => local,
        };
        let job = if let Some(job) = local {
            job
        } else {
            let start = work.job_input_offset()?;
            let mut job = Vec::new();
            let mut missing = Vec::new();
            for index in start..start + u64::from(work.job_tokens) {
                let opening = PublicOpening { tree: TreeKind::Input, index, tile: None };
                if let Some((bytes, _)) = native.palw_qf1_public_opening(tip, claim, opening)? {
                    let id = bytes.as_slice().try_into().ok().map(u32::from_le_bytes);
                    let Some(id) = id.filter(|id| *id < work.decoder.vocab) else {
                        // Include the complete ordered prefix so the Node can reach this leaf.
                        if missing.is_empty() {
                            return filing(
                                work,
                                Qf1TerminalRelation::ExecInput,
                                kaspa_consensus_core::palw_qf1::hex64_input::SELECTED_JOB,
                            );
                        }
                        break;
                    };
                    job.push(id);
                } else {
                    missing.push(opening);
                    if missing.len() == PALW_CARRIAGE_MAX_OPENINGS_PER_CALL {
                        break;
                    }
                }
            }
            if !missing.is_empty() {
                return Ok(Finding::Request(missing));
            }
            job
        };
        if prompt_token_ids_root_v1(&job).map_err(invalid)? != work.job {
            return filing(work, Qf1TerminalRelation::ExecInput, kaspa_consensus_core::palw_qf1::hex64_input::SELECTED_JOB);
        }
        let inputs = work.replay_input_tokens(&job)?;
        *cache = Some(replay_live_original(&TirArtifactV1::open(model).map_err(invalid)?, work, claim, inputs)?);
    }
    let replay = cache.as_mut().expect("initialized replay");
    if replay.matches {
        return Ok(Finding::Matches);
    }
    if replay.roots[0] != work.roots[0] {
        let start = usize::try_from(work.job_input_offset()?).map_err(invalid)?;
        let end = start.checked_add(work.job_tokens as usize).ok_or_else(|| invalid("job extent overflow"))?;
        let job = replay.inputs.get(start..end).ok_or_else(|| invalid("job outside rendered input"))?;
        let wire: Vec<_> = job.iter().flat_map(|id| id.to_le_bytes()).collect();
        return filing(work, Qf1TerminalRelation::ExecInput, &wire);
    }
    for (position, expected) in replay.positions.iter().enumerate().take(work.counts[3].saturating_sub(1) as usize) {
        let position = u32::try_from(position).map_err(invalid)?;
        let outer = PublicOpening { tree: TreeKind::Trace, index: u64::from(position), tile: None };
        let Some((frame, siblings)) = acquire(native, tip, claim, work, directory, outer)? else {
            // The Node filters already published and pending coordinates. Keep
            // the terminal record outside the range of position commitments.
            let positions = (replay.positions.len() as u64).min(work.counts[3].saturating_sub(1));
            let end = positions.min(outer.index + PALW_CARRIAGE_MAX_OPENINGS_PER_CALL as u64);
            let openings = (outer.index..end).map(|index| PublicOpening { index, ..outer }).collect();
            return Ok(Finding::Request(openings));
        };
        let suffix = expected.first_readout.map(u64::to_le_bytes);
        if !matches!(frame.len(), 78 | 86)
            || frame[0] != 1
            || frame[1..5] != position.to_le_bytes()
            || frame[5..13] != u64::from(expected.tiles).to_le_bytes()
            || frame[77] != u8::from(suffix.is_some())
            || &frame[78..] != suffix.as_ref().map_or(&[][..], |b| b.as_slice())
        {
            let mut wire = vec![1];
            wire.extend(position.to_le_bytes());
            for (count, root) in work.counts.iter().zip(work.roots) {
                wire.extend(count.to_le_bytes());
                wire.extend(root.as_bytes());
            }
            wire.extend(u16::try_from(frame.len()).map_err(invalid)?.to_le_bytes());
            wire.extend(frame);
            for sibling in siblings {
                wire.extend(sibling);
            }
            return filing(work, Qf1TerminalRelation::TraceGeometry, &wire);
        }
        if frame[13..77] == expected.root.as_bytes() {
            if let Some(first) = expected.first_readout
                && let Some(finding) = decision_material(native, tip, claim, model, work, replay, position, first, directory)?
            {
                return Ok(finding);
            }
            continue;
        }
        let mut tile = 0;
        loop {
            let opening = PublicOpening { tile: Some(tile), ..outer };
            let Some((actual, siblings)) = acquire(native, tip, claim, work, directory, opening)? else {
                return Ok(Finding::Request(vec![opening]));
            };
            let (bytes, local) = replay
                .local_openings
                .get_or_open(position, tile, expected.tiles, || local_tile(model, work, &replay.inputs, expected, position, tile))?;
            if bytes.as_slice() != actual.as_slice() {
                let header = 20 + usize::from(bytes[14]) * 4;
                let layer = u16::from_le_bytes(bytes[9..11].try_into().unwrap());
                let slot = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
                let post = layer == u16::MAX && slot >= replay.post_slot;
                if bytes.len() != actual.len() || bytes.get(..header) != actual.get(..header) {
                    let occurrence = if post {
                        replay.post_occurrence
                    } else if layer == u16::MAX {
                        0
                    } else {
                        u32::from(layer) + 1
                    };
                    let Some(ticket_tile) = audit_history_tile(native, tip, claim, work, position, tile, directory)? else {
                        return Ok(Finding::Request(vec![opening]));
                    };
                    let mut wire = vec![0];
                    wire.extend(position.to_le_bytes());
                    wire.extend(occurrence.to_le_bytes());
                    wire.extend(&bytes[11..13]);
                    wire.extend(&bytes[header - 5..header - 1]);
                    wire.extend(ticket_tile);
                    return filing(work, Qf1TerminalRelation::TraceGeometry, &wire);
                }
                let mut lane = changed_lane(position, &actual, bytes)?;
                if post {
                    lane.layer = kaspa_consensus_core::palw_qf1::hex64_history::POST_BLOCK;
                }
                return Ok(Finding::Lane(lane));
            }
            if siblings.len() != local.len() {
                return Err(invalid("inconsistent tile path lengths"));
            }
            let mut path = siblings.iter().zip(local);
            let mut at = u64::from(tile);
            let mut count = u64::from(expected.tiles);
            let mut span = 1u64;
            let mut next = None;
            while count > 1 {
                if (at ^ 1) < count {
                    let (remote, local) = path.next().ok_or_else(|| invalid("short tile path"))?;
                    if *remote != local.as_bytes() {
                        if at % 2 != 0 {
                            return Err(invalid("inconsistent matched tile prefix"));
                        }
                        next = Some(u32::try_from((at + 1) * span).map_err(invalid)?);
                        break;
                    }
                }
                at /= 2;
                count = count.div_ceil(2);
                span *= 2;
            }
            tile = next.filter(|&next| next > tile && next < expected.tiles).ok_or_else(|| invalid("no differing tile subtree"))?;
        }
    }
    terminal_openings(native, tip, claim, work, directory)
}

pub(super) fn terminal_openings(
    native: &dyn ConsensusApi,
    tip: Hash64,
    claim: Hash64,
    work: &HistoryWork,
    directory: Option<&Path>,
) -> io::Result<Finding> {
    if work.counts[1] == 0 || work.counts[3] == 0 {
        return Err(invalid("empty terminal tree"));
    }
    let mut records = Vec::new();
    let mut paths = Vec::new();
    for (tree, count) in [(TreeKind::Answer, work.counts[1]), (TreeKind::Trace, work.counts[3])] {
        let opening = PublicOpening { tree, index: count - 1, tile: None };
        let Some((record, path)) = acquire(native, tip, claim, work, directory, opening)? else {
            return Ok(Finding::Request(vec![opening]));
        };
        if (tree == TreeKind::Answer && record.len() != 4) || (tree == TreeKind::Trace && record.len() != 210) {
            return record_geometry(work, tree, count - 1, &record, &path);
        }
        records.extend(record);
        for hash in path {
            paths.extend(hash);
        }
    }
    let mut wire = b"PALWEND1".to_vec();
    headers(work, &mut wire);
    descriptor_bytes(work, &mut wire);
    wire.extend(records);
    wire.extend(paths);
    filing(work, Qf1TerminalRelation::End, &wire)
}

#[cfg(test)]
mod local_opening_tests {
    use super::*;

    #[test]
    fn local_probes_are_reused_only_at_the_same_position_and_bounded_by_depth() {
        let mut cache = LocalPositionOpenings::default();
        let open = || Ok((vec![7], Vec::new()));
        cache.get_or_open(1, 0, 4, open).unwrap();
        cache.get_or_open(1, 0, 4, || panic!("replayed retained tile")).unwrap();
        for tile in 1..4 {
            cache.get_or_open(1, tile, 4, open).unwrap();
        }
        assert!(cache.tiles.len() <= 3);
        assert!(cache.get_or_open(2, 3, 4, || Err(invalid("replay failed"))).is_err());
        assert!(cache.tiles.is_empty());
        cache.get_or_open(2, 3, 4, open).unwrap();
        assert!(cache.get_or_open(2, 4, 4, || panic!("out of bounds")).is_err());
    }
}
