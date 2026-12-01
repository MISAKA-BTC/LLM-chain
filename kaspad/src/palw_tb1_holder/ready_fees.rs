//! An operator may dedicate one existing fee input to each Ready row. This
//! bounds each row to one spend on the selected chain, including after restart.
use super::*;
#[path = "public_scan.rs"]
mod public_scan;
use kaspa_consensus_core::{
    config::Config,
    palw_state_v2::PalwBondKeyV2,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use libcrux_ml_dsa::ml_dsa_87;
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
    public_request: bool,
    #[serde(default)]
    after_public_last_chunk: bool,
    original: Option<kaspa_consensus_core::Hash64>,
    outpoints: [String; 2],
    end_record: bool,
    #[serde(default)]
    retry_from_change: bool,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PanelAnswerFunding {
    #[serde(default)]
    retry_from_change: bool,
    #[serde(default)]
    discover_original: bool,
    original: Option<kaspa_consensus_core::Hash64>,
    actor: AnswerActor,
    outpoints: [String; 2],
}

#[derive(Clone, Copy, Eq, PartialEq, Hash, serde::Deserialize)]
#[serde(untagged)]
enum AnswerActor {
    Fixed(kaspa_consensus_core::Hash64),
    Public(SharedPosition),
}

#[derive(Clone, Copy, Eq, PartialEq, Hash, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum SharedPosition { PublicEnd, PublicLastChunk }

impl AnswerActor {
    fn key(self, original: kaspa_consensus_core::Hash64) -> kaspa_consensus_core::Hash64 {
        use kaspa_consensus_core::palw_tb1::panel_material::PublicEndRecord;
        match self {
            Self::Fixed(actor) => actor,
            Self::Public(SharedPosition::PublicEnd) => PublicEndRecord::End.request_key(original),
            Self::Public(SharedPosition::PublicLastChunk) => PublicEndRecord::LastChunk.request_key(original),
        }
    }
}
struct PanelAnswer {
    retry_inputs: Option<(kaspa_consensus_core::Hash64, [TransactionOutpoint; 2])>,
    spec: PanelAnswerFunding,
    points: [TransactionOutpoint; 2],
    directory: std::path::PathBuf,
    scan: Option<(kaspa_consensus_core::Hash64, Option<kaspa_consensus_core::Hash64>)>,
    deferred: bool,
}
#[derive(Clone, Copy)]
pub(super) enum MaterialTask {
    Request,
    Answer(usize),
}

struct PanelMaterial {
    public_scan: Option<public_scan::PublicScan>,
    spec: PanelMaterialFunding,
    points: [TransactionOutpoint; 2],
    seat: Option<MLDSA87KeyPair>,
    retry_inputs: Option<(kaspa_consensus_core::Hash64, [TransactionOutpoint; 2])>,
    deferred_draw: bool,
    scan: Option<(kaspa_consensus_core::Hash64, Option<kaspa_consensus_core::Hash64>)>,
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
pub(super) struct ReadyFees {
    pub(super) material_only_genesis: Option<kaspa_consensus_core::Hash64>,
    material_view: Option<(std::sync::Weak<dyn ConsensusApi>, u64)>,
    pub(super) preparation: Option<(TransactionOutpoint, [u8; 2])>,
    publication: Option<Publication>,
    pub(super) panel_close: Option<PanelClose>,
    panel_material: Option<PanelMaterial>,
    answers: Vec<PanelAnswer>,
    cap: u64,
    points: [[Option<TransactionOutpoint>; 4]; 2],
    payer: ml_dsa_87::MLDSA87KeyPair,
}
fn invalid(reason: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.to_string())
}

fn same_material_branch(
    native: &dyn ConsensusApi, prior: kaspa_consensus_core::Hash64, current: kaspa_consensus_core::Hash64,
) -> io::Result<bool> {
    use kaspa_consensus_core::errors::consensus::ConsensusError;
    match native.is_chain_ancestor_of(prior, current) {
        Ok(on_branch) => Ok(on_branch),
        Err(ConsensusError::BlockNotFound(_) | ConsensusError::MissingData(_)) => Ok(false),
        Err(error) => Err(io::Error::other(error)),
    }
}

impl ReadyFees {
    pub(super) fn open(root: &Path) -> io::Result<Option<Self>> {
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
            .map(|spec| -> io::Result<_> {
                if spec.after_public_last_chunk && !(spec.public_request && spec.end_record) {
                    return Err(invalid("ordered End requires a public End request"));
                }
                if spec.retry_from_change && spec.original.is_none() {
                    return Err(invalid("PANEL retry funding requires a named Original"));
                }
                let points = [parse(&spec.outpoints[0])?, parse(&spec.outpoints[1])?];
                let seat = if spec.public_request { None } else { Some(ml_dsa_87::generate_key_pair(read_key(&root.join("panel-material.seed"))?)) };
                let public_scan = spec.public_request.then(|| public_scan::PublicScan::new(root));
                Ok(PanelMaterial { public_scan, spec, points, seat, retry_inputs: None, scan: None, deferred_draw: false })
            })
            .transpose()?;
        let mut answers = Vec::new();
        let mut subjects: HashSet<(Option<kaspa_consensus_core::Hash64>, AnswerActor)> = HashSet::new();
        for spec in spec.panel_answers {
            if spec.discover_original == spec.original.is_some() || (spec.discover_original && spec.retry_from_change) {
                return Err(invalid("select one named Original or explicit discovery using the initial fee inputs"));
            }
            for &(other_id, other_actor) in &subjects {
                let overlaps = match (spec.original, other_id) {
                    (Some(id), Some(other)) if id != other => false,
                    (Some(id), _) | (_, Some(id)) => spec.actor.key(id) == other_actor.key(id),
                    (None, None) => match (spec.actor, other_actor) {
                        (AnswerActor::Fixed(_), AnswerActor::Public(_)) | (AnswerActor::Public(_), AnswerActor::Fixed(_)) => true,
                        (left, right) => left == right,
                    },
                };
                if overlaps { return Err(invalid("overlapping QF1 material answer assignments")); }
            }
            subjects.insert((spec.original, spec.actor));
            let points = [parse(&spec.outpoints[0])?, parse(&spec.outpoints[1])?];
            answers.push(PanelAnswer { spec, points, directory: root.to_owned(), scan: None, deferred: false, retry_inputs: None });
        }
        if seen.is_empty() || spec.maximum_fee_sompi == 0 {
            return Err(invalid("missing Ready fee input or cap"));
        }
        Ok(Some(Self {
            material_only_genesis: spec.material_only_genesis,
            material_view: None,
            cap: spec.maximum_fee_sompi,
            preparation,
            panel_close,
            panel_material,
            answers,
            publication,
            points,
            payer: ml_dsa_87::generate_key_pair(read_key(&root.join("ready-fee.seed"))?),
        }))
    }

    pub(super) fn requires_exchange(&self) -> bool {
        self.points.iter().flatten().any(Option::is_some)
            || self.preparation.is_some()
            || self.publication.is_some()
            || self.panel_close.is_some()
    }

    pub(super) fn bind_material_view(&mut self, instance: std::sync::Weak<dyn ConsensusApi>, epoch: u64) {
        if self.material_view.as_ref().is_some_and(|(prior, e)| prior.ptr_eq(&instance) && *e == epoch) {
            return;
        }
        if let Some(plan) = &mut self.panel_material {
            if self.material_view.is_some() && let Some(scan) = &mut plan.public_scan { scan.invalidate(); }
            plan.scan = None;
            plan.deferred_draw = false;
            plan.retry_inputs = None;
        }
        for answer in &mut self.answers {
            answer.retry_inputs = None;
            answer.scan = None;
            answer.deferred = false;
        }
        self.material_view = Some((instance, epoch));
    }

    pub(super) fn material_tasks(&self) -> Vec<MaterialTask> {
        self.panel_material.iter().map(|_| MaterialTask::Request).chain((0..self.answers.len()).map(MaterialTask::Answer)).collect()
    }

    pub(super) fn task_points(&self, tip: kaspa_consensus_core::Hash64, task: MaterialTask) -> Option<[TransactionOutpoint; 2]> {
        match task {
            MaterialTask::Request => self.pending_material_points(tip),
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
        let [a, b] = answer.points;
        let funding = match (native.get_virtual_utxo_entry(a), native.get_virtual_utxo_entry(b)) {
            (Some(first), Some(second)) => Some([(a, first), (b, second)]),
            _ if answer.spec.retry_from_change => None,
            _ => return Ok(None),
        };
        if matches!(answer.spec.actor, AnswerActor::Public(_))
            && !kaspa_consensus_core::palw_tb1::bootstrap::holder_public_material_at(
                &config.params, native.get_header(tip).map_err(io::Error::other)?.daa_score,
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
                Some((previous, Some(cursor))) if matches!(answer.spec.actor, AnswerActor::Public(_))
                    && same_material_branch(native, previous, tip)? =>
                {
                    // Finish the pass, then rescan for claims inserted before the cursor.
                    answer.deferred = true;
                    Some(cursor)
                }
                _ => {
                    answer.deferred = false;
                    None
                }
            };
            let (pending, next) = match answer.spec.actor {
                AnswerActor::Fixed(actor) => {
                    let (pending, next) = native.palw_qf1_pending_material_page(tip, actor, after)?;
                    (pending.first().copied(), next)
                }
                subject @ AnswerActor::Public(_) => {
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
        let actor = answer.spec.actor.key(original);
        let prepared = end_material_reply(native, tip, original, actor, || {
            let path = answer.directory.join(format!("{original}.end"));
            let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)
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
        });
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
            let Some(change) = material_pair_retry_inputs(native, tip, case.request_block(), answer.points, [&reply, &reference])? else {
                return Ok(None);
            };
            answer.retry_inputs = Some((tip, [change[0].0, change[1].0]));
            change
        };
        Ok(Some([
            self.fund_unbonded(native, config, a, &first, reply)?,
            self.fund_unbonded(native, config, b, &second, reference.to_vec())?,
        ]))
    }

    pub(super) fn pending_material_points(&self, tip: kaspa_consensus_core::Hash64) -> Option<[TransactionOutpoint; 2]> {
        let plan = self.panel_material.as_ref()?;
        Some(match plan.retry_inputs {
            Some((parent, points)) if parent == tip => points,
            _ => plan.points,
        })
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
        let [a, b] = plan.points;
        let funding = match (native.get_virtual_utxo_entry(a), native.get_virtual_utxo_entry(b)) {
            (Some(x), Some(y)) => Some([(a, x), (b, y)]),
            _ if plan.spec.retry_from_change => None,
            _ => return Ok(None),
        };
        // A completed scan stays idle until a new selected tip. A partial scan
        // resumes on the same tip; every signed draw is also checked by slot.
        let after = match plan.scan {
            Some((head, None)) if head == tip => return Ok(None),
            Some((head, after)) if head == tip => after,
            _ => {
                plan.deferred_draw = false;
                None
            }
        };
        let (original_block, [packet, reference]) = if let Some(seat) = &plan.seat {
            let actor = actor_id(&seat.verification_key);
            let page = native.palw_qf1_material_duties(tip, actor, after, 64)?;
            let Some(draw) = page.draws.iter().find(|draw| plan.spec.original.is_none_or(|id| id == draw.original)) else {
                // A peer may resupply a missing body without advancing the sink.
                // Finish this pass before revisiting skipped draws on the next tick.
                plan.scan = if plan.deferred_draw && page.next_after.is_none() { None } else { Some((tip, page.next_after)) };
                return Ok(None);
            };
            let opening = if plan.spec.end_record { EndOpening::End } else { EndOpening::LastReadoutChunk };
            // Deterministic ML-DSA signing lets a restarted seat recognize the
            // same pending transaction while its paired input is still available.
            let (packet, reference) = match end_material_request_for_draw(native, tip, draw, opening, seat, [0; 32]) {
                Ok(pair) => pair,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && plan.spec.original.is_none() => {
                    // A pruned Original must not starve other eligible seats on this tip.
                    plan.deferred_draw = true;
                    plan.scan = Some((tip, Some(draw.original)));
                    return Ok(None);
                }
                Err(e) => return Err(e),
            };
            (draw.original_block, [packet, reference.encode().to_vec()])
        } else {
            use kaspa_consensus_core::palw_tb1::panel_material::PublicEndRecord;
            use misaka_palw_remote::tb1_exposure::exec_input::material_request::public_end_material_request;
            let record = if plan.spec.end_record { PublicEndRecord::End } else { PublicEndRecord::LastChunk };
            let scan = plan.public_scan.as_mut().expect("public request has a page cursor");
            let scope = public_scan::Scope { genesis: config.params.genesis.hash, points: plan.points,
                original: plan.spec.original, end_record: plan.spec.end_record };
            let (start, after, revisit) = scan.resume(scope, tip, |prior, current| same_material_branch(native, prior, current))?;
            let (claims, next) = native.palw_qf1_live_original_page(tip, after)?;
            let mut request = None;
            for (claim, block) in claims {
                if plan.spec.original.is_some_and(|id| id != claim) { continue; }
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
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock && plan.spec.original.is_none() => plan.deferred_draw = true,
                    Err(error) => return Err(error),
                }
            }
            let Some(request) = request else {
                let revisit = revisit || plan.deferred_draw || start != tip;
                scan.advance(scope, start, tip, next, revisit)?;
                plan.scan = if revisit && next.is_none() { None } else { Some((tip, next)) };
                return Ok(None);
            };
            request
        };
        let [(a, input), (b, reference_input)] = if let Some(funding) = funding {
            funding
        } else {
            use misaka_palw_remote::tb1_exposure::exec_input::material_request::material_pair_retry_inputs;
            let Some(change) = material_pair_retry_inputs(native, tip, original_block, plan.points, [&packet, &reference])? else {
                plan.scan = Some((tip, None));
                return Ok(None);
            };
            plan.retry_inputs = Some((tip, [change[0].0, change[1].0]));
            change
        };
        Ok(Some([
            self.fund_unbonded(native, config, a, &input, packet)?,
            self.fund_unbonded(native, config, b, &reference_input, reference)?,
        ]))
    }

    pub(super) fn point(&self, round: usize, dealer: usize) -> Option<TransactionOutpoint> {
        self.points[round][dealer]
    }

    fn fund(&self, config: &Config, point: TransactionOutpoint, entry: &UtxoEntry, packet: Vec<u8>) -> io::Result<Transaction> {
        kaspa_pq_validator_core::palw_carrier::fund_holder_carrier(config, &self.payer, point, entry, packet, self.cap).map_err(invalid)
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
        let Some(point) = self.points[round][dealer] else { return Ok(None) };
        let Some(entry) = native.get_virtual_utxo_entry(point) else { return Ok(None) };
        let Some(packet) = duty.current_ready(native, plan, dealer as u32, storage, outbox)? else { return Ok(None) };
        self.fund_unbonded(native, config, point, &entry, packet).map(Some)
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
        let Some(publication) = &self.publication else { return Ok(None) };
        let Some(point) = publication.batch[round] else { return Ok(None) };
        let Some(entry) = native.get_virtual_utxo_entry(point) else { return Ok(None) };
        let Some(batch) = duty.publication_batch(native, &publication.dirs)? else { return Ok(None) };
        self.fund_unbonded(native, config, point, &entry, batch.payload).map(Some)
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
        if native.get_virtual_utxo_entry(batch).is_some() {
            return Ok(None);
        }
        let Some(entry) = native.get_virtual_utxo_entry(point) else { return Ok(None) };
        let Some(reference) = duty.certificate_reference(native, batch)? else { return Ok(None) };
        let tx = self.fund_unbonded(native, config, point, &entry, reference)?;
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
        let Some(entry) = native.get_virtual_utxo_entry(panel.point) else { return Ok(None) };
        let assignments = ReleaseOutbox::open(&panel.assignments)?;
        let Some(payload) = exec.panel_close_payload(native, plan, &panel.policy, &assignments)? else { return Ok(None) };
        let tx = self.fund_unbonded(native, config, panel.point, &entry, payload)?;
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
        let Some(entry) = native.get_virtual_utxo_entry(point) else { return Ok(None) };
        let head = native.get_header(tip).map_err(io::Error::other)?;
        let daa = native.get_virtual_daa_score();
        if head.blue_score != plan.ready_blue
            || daa >= plan.rounds[0][1]
            || config.params.private_moe2_registration_from().map_or_else(
                || holder_plan_at(&config.params, daa).is_none(), |from| daa < from,
            )
        {
            return Ok(None);
        }
        let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            config.params.net.to_string().as_bytes(),
            Some(config.params.genesis.hash),
        );
        let marker =
            kaspa_consensus_core::palw_tb1::bootstrap::qualified_preparation_marker(native, plan, chain.as_bytes(), tip, masks)?;
        let tx = self.fund_unbonded(native, config, point, &entry, plan.carrier(masks))?;
        Ok(Some((tx, kaspa_consensus_core::Hash64::from_bytes(marker))))
    }

    fn fund_unbonded(
        &self,
        native: &dyn ConsensusApi,
        config: &Config,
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
        self.fund(config, point, entry, packet)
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
            fn get_virtual_utxo_entry(&self, _: TransactionOutpoint) -> Option<UtxoEntry> {
                Some(UtxoEntry::new(5_000_000, Default::default(), 0, false))
            }
            fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> kaspa_consensus_core::errors::consensus::ConsensusResult<bool> {
                Ok(low == Hash64::from_u64_word(8) && high == Hash64::from_u64_word(9))
            }
            fn palw_qf1_live_original_page(&self, tip: Hash64, after: Option<Hash64>)
                -> io::Result<(Vec<(Hash64, Hash64)>, Option<Hash64>)> {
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
        let config = Config::new(Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12)));
        let payload = vec![5; 3521];
        let tx = fees.fund(&config, point, &coin, payload.clone()).unwrap();
        assert_eq!(tx.inputs.len(), 1);
        assert_eq!(tx.inputs[0].previous_outpoint, point);
        assert_eq!(tx.outputs.len(), 1);
        assert_eq!(tx.outputs[0].script_public_key, payer);
        assert_eq!(tx.subnetwork_id, SUBNETWORK_ID_PALW_LIFECYCLE);
        assert_eq!(tx.payload, payload);
        assert_eq!(fees.fund(&config, point, &coin, payload.clone()).unwrap().id(), tx.id());
        assert!(fees.fund(&config, point, &UtxoEntry::new(25_000_000, Default::default(), 0, false), payload.clone()).is_err());
        fees.cap = coin.amount - tx.outputs[0].value - 1;
        assert!(fees.fund(&config, point, &coin, payload).is_err());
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
