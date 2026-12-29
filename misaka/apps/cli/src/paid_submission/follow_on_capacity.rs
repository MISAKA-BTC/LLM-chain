//! Read-only finite-series capacity preflight. Every exact demand comes from
//! the ordinary native P2 booking validator. Future jobs have lower bounds only.
use crate::paid_submission::assignment::Assignment;
use super::{error, input_binding, optional_record, JobGuard, MinerInputs, SignedStage};
use super::super::miner_series::{QuotedAssignment, SeriesAssignment};
use crate::{wallet, CliError};
use kaspa_consensus_core::{
    Hash64, palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    palw_state_v2::gc2_panel_v2::minimum_exec_reservation_v2,
    palw_tb1::winner_capacity::{PeriodicCourtStages, ServiceVector},
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    tx::Transaction,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};

pub(in crate::paid_submission) struct CapacityJob {
    selector: SeriesAssignment,
    shared_exec: bool,
    directory: PathBuf,
    request: PathBuf,
    miner: PathBuf,
    signers: Option<PathBuf>,
    pins: Vec<Hash64>,
    input: Value,
}
impl CapacityJob {
    pub(in crate::paid_submission) fn new(selector: SeriesAssignment, directory: PathBuf,
        request: PathBuf, miner: PathBuf, signers: Option<PathBuf>, inputs: &MinerInputs,
    ) -> Result<Self, CliError> {
        Ok(Self { selector, shared_exec: inputs.route.shared(), directory, request, miner, signers, pins: super::panel_pins(inputs)?, input: input_binding(inputs)? })
    }
}

pub(in crate::paid_submission) struct SeriesCapacity { genesis: Hash64, manifest: Hash64, jobs: Vec<CapacityJob> }

pub(in crate::paid_submission) struct CapacityObservation {
    /// This only permits continuing to the exact current-job admission check.
    /// It never asserts that unresolved future jobs have obtained reservations.
    pub no_known_overcommit: bool,
    pub peers: DeferredPeers,
    pub report: Value,
}

// Lives only for this turn, inside the series outbox lease. No persistent
// permission is inferred from a previous preview, including after restart.
#[derive(Default)]
pub(in crate::paid_submission) struct DeferredPeers {
    directories: Vec<PathBuf>,
    unsigned_expiries: Vec<UnsignedExpiry>,
    /// Current admission only. Rebuild from the signing pass before
    /// reserving fees, even if no peer was deferred.
    demand: Option<Value>,
}

// The inspection adds a display contract, proof of the retained P2 opening
// and a zero private-key-read counter. The signing pass verifies that opening
// directly. Every shared admission field (including fees, stock, collateral,
// clocks and the complete stage list) must survive the second computation.
fn booking(report: &Value) -> Value {
    let mut common = report.clone();
    if let Some(row) = common.as_object_mut() {
        for key in ["executionContract", "p2OpeningDigest", "privateKeyReads"] {
            row.remove(key);
        }
    }
    common
}

impl DeferredPeers {
    pub(in crate::paid_submission) fn check(&self) -> Result<(), CliError> {
        for dir in &self.directories {
            if !unstarted(dir)? {
                return Err(error("deferred follow-on peer started; reconcile the series before signing"));
            }
        }
        for expiry in &self.unsigned_expiries {
            if !expiry.unchanged()? {
                return Err(error("unsigned follow-on expiry changed; reconcile the series before signing"));
            }
        }
        Ok(())
    }

    pub(in crate::paid_submission) fn check_report(&self, report: &Value) -> Result<(), CliError> {
        self.check()?;
        if let Some(expected) = &self.demand
            && expected != &booking(report)
        {
            return Err(error("current native demand changed after the independent capacity check"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StageInput { notice: u64, windows: [u64;4], markers: [u64;3], first_hard: u64 }

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AggregateInput {
    candidate_blue: u64,
    candidate_daa: u64,
    stock_bytes: u64,
    last_hard: u64,
    service: ServiceVector,
    period: u8,
    width: u64,
    planned_close: Option<u64>,
    stages: Option<StageInput>,
}
impl AggregateInput {
    fn stages(&self) -> Option<(PeriodicCourtStages,u64)> {
        self.stages.as_ref().map(|s|(PeriodicCourtStages { notice:s.notice, windows:s.windows, markers:s.markers },s.first_hard))
    }
}

// A read-only diagnostic may encounter a future job before the first
// concrete candidate. Resolve only those relative minimum horizons once
// the common clock is known. Never move an exact signed deadline.
fn set_minimum_horizons(
    demands: &mut [AggregateInput], minimums: &[(usize, u64)], (blue, daa): (u64, u64),
) -> Result<(), CliError> {
    for &(idx, hard) in minimums {
        let demand = demands.get_mut(idx).ok_or_else(|| error("missing finite-series minimum demand"))?;
        demand.last_hard = daa.checked_add(hard).ok_or_else(|| error("finite-series minimum horizon overflows"))?;
        demand.candidate_blue = blue;
        demand.candidate_daa = daa;
    }
    Ok(())
}

fn capacity_refusal(reason: &str) -> bool {
    matches!(reason,
        "insufficient winner material stock"
        | "winner service compute Mass exhausted" | "winner service transient Mass exhausted"
        | "winner service verification capacity exhausted"
        | "no remaining independent Court marker turn"
        | "native Court marker is reserved by another winner slot"
        | "legacy winner still has an exclusive Court marker"
        | "historical winner still holds unquantified Court service"
        | "GC2 occupies the shared Court marker window"
        | "no distinct Court phases meet all slot deadlines"
        | "no distinct Court phases preserve the funded dealer pair"
        | "shared stock or ordinary supply exhausted"
        | "shared ordinary and Court verification capacity exhausted")
}

fn sum_stock(inputs: &[AggregateInput]) -> Result<u64,CliError> {
    inputs.iter().try_fold(0u64,|sum,row|sum.checked_add(row.stock_bytes)
        .ok_or_else(||error("finite-series material sum overflows")))
}

// Different selectors can name the same assignment. Keep expired and
// disconnected pins in the inventory, even for jobs with no Original.
fn unique_assignment(
    assigned:&mut std::collections::HashSet<Hash64>, selected:Option<Hash64>, retained:Option<Hash64>,
)->Result<(),CliError> {
    if let Some(pin)=retained && selected.is_some_and(|id|id!=pin) {
        return Err(error("selected assignment differs from the retained series slot"));
    }
    if let Some(id)=retained.or(selected) && !assigned.insert(id) {
        return Err(error("two finite series slots name the same selected or retained assignment"));
    }
    Ok(())
}

fn detached_assignment(index: usize, id: Hash64, parent: Hash64) -> CapacityObservation {
    CapacityObservation {
        peers: DeferredPeers::default(), no_known_overcommit: false,
        report: json!({"status":"assignment-reconciliation-pending","reason":"assignment-detached",
            "job":index,"retainedAssignment":id,"stateParent":parent,"resumeCondition":"reselect-recorded-successor",
            "fullSeriesAdmissionProven":false,"currentNativeAdmissionStillRequired":true,
            "reservationsCreated":0,"signatures":0}),
    }
}

// Registration may have been reserved, partially signed or sealed before
// registration.json is published. A changed cwd can change its journal digest,
// so check for any registration journal in this dedicated job directory.
fn no_registration(directory: &std::path::Path, expect_expiry: bool) -> Result<bool, CliError> {
    match directory.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(!expect_expiry),
        Err(e) => return Err(error(e)),
        Ok(meta) if !meta.is_dir() => return Err(error("invalid finite-series job directory")),
        Ok(_) => {}
    }
    // If the directory is too large to inspect, retain the old conservative
    // demand instead of treating an incomplete scan as absence of a journal.
    const MAX_ENTRIES: usize = 256;
    let mut expired = false;
    for (index, entry) in std::fs::read_dir(directory).map_err(error)?.enumerate() {
        if index >= MAX_ENTRIES { return Ok(false); }
        let name = entry.map_err(error)?.file_name();
        expired |= name.as_encoded_bytes() == b"expired.json";
        if matches!(name.as_encoded_bytes(), b"registration.json" | b"original.json" | b"original.json.miss.json")
            || name.as_encoded_bytes().starts_with(b".palw-attempt-")
            || name.as_encoded_bytes().starts_with(b".palw-registration-")
            || (expect_expiry && name.as_encoded_bytes().starts_with(b"archive-"))
        {
            return Ok(false);
        }
    }
    Ok(expired == expect_expiry)
}

fn unstarted(directory: &std::path::Path) -> Result<bool, CliError> {
    no_registration(directory, false)
}

// Expiry is a terminal local outcome, never evidence that the chain
// released a reservation. Omit only the duplicate future *new* demand
// once the authorized deadline has passed on this selected head.
struct UnsignedExpiry {
    directory: PathBuf,
    genesis: Hash64,
    manifest: Hash64,
    assignment: Hash64,
}

impl UnsignedExpiry {
    fn unchanged(&self) -> Result<bool, CliError> {
        if !no_registration(&self.directory, true)? { return Ok(false); }
        super::super::miner_series::recorded_job_expiry(
            &self.directory, self.genesis, self.manifest, Assignment::Exact(self.assignment),
        )
    }

    fn eligible(&self, signer: Option<usize>, index: usize, head_daa: u64, deadline: u64) -> Result<bool, CliError> {
        if signer.is_none_or(|at| at == index) || head_daa < deadline { return Ok(false); }
        self.unchanged()
    }
}

fn has_native_demand(quote: &Value) -> bool {
    quote["completeP2PopulationVerified"] == true && quote["courtBucketAtParent"]["nativeAggregateInput"].is_object()
}

// Aggregate quotes have to describe a single candidate. A stale peer
// requires a fresh pass; a mismatch inside one quote is never a retry.
fn same_candidate(
    quote: &Value, parent: Hash64, head: Hash64, clock: (u64, u64), candidate: Option<(u64, u64)>,
) -> Result<bool, CliError> {
    if quote["point"] != json!(parent) || quote["freezeParent"] != json!(head)
        || quote["candidateBlue"].as_u64() != Some(clock.0) || quote["candidateDaa"].as_u64() != Some(clock.1)
    {
        return Err(error("finite-series aggregate input differs from its native quote"));
    }
    Ok(candidate.is_none_or(|expected| expected == clock))
}

// These unavailable peers yield before aggregation. Ready peers are
// priced together first. A changed template invalidates the pass. Malformed
// quotes, missing authorizations and ambiguous journals never enable deferral.
fn defer_peer(signer: Option<usize>, index: usize, quote: &Value, directory: &std::path::Path) -> Result<bool, CliError> {
    if signer.is_none_or(|at| at == index)
        || !matches!(quote["status"].as_str(), Some(
            "model-intake-paused" | "model-paused-at-preparation"
            | "awaiting-selected-PREPARED" | "registration-window-closed"
            | "candidate-outside-registration-window" | "awaiting-actual-close-candidate"
            | "awaiting-original-owner-opening" | "awaiting-exec-template-room"
            | "awaiting-selected-allocation" | "awaiting-selected-model" | "court-capacity-refused"
        ))
    {
        return Ok(false);
    }
    unstarted(directory)
}

const SLOT_LIMIT: &str = "finite prospective set exceeds the native sixteen-slot admission bound";
const PHASE_SEARCH_LIMIT: &str = "public Court phase search bound exceeded";

fn retry_ready_set(reason: Option<&str>, minimums: usize, shared_exec: bool) -> bool {
    minimums == 0 && !shared_exec
        && reason.is_some_and(|why| why == SLOT_LIMIT || why == PHASE_SEARCH_LIMIT || capacity_refusal(why))
}

struct Preview {
    bytes: u64,
    phases: Option<Vec<(u8, u8, u64)>>,
    refused: Option<String>,
}

impl Preview {
    // A bounded public placement search can run out of work on a combined
    // quote even when each item was priced exactly. Only a smaller native
    // preview can resolve that error. Never turn an inconclusive search on
    // the retained set into a successful quote or a permanent wait.
    fn checked(self) -> Result<Self, CliError> {
        if self.refused.as_deref() == Some(PHASE_SEARCH_LIMIT) {
            return Err(error(PHASE_SEARCH_LIMIT));
        }
        Ok(self)
    }
}

// Only a diagnosed capacity refusal can trigger a second preview. Every
// started peer stays in the charged set. Never guess a demand from a lower
// bound or split an EXEC that the producer must price as a whole.
fn retry_independent(
    signer: usize, exact_jobs: &[usize], demands: &[AggregateInput],
    mut unreserved: impl FnMut(usize) -> Result<bool, CliError>,
    mut preview: impl FnMut(&[AggregateInput]) -> Result<Preview, CliError>,
) -> Result<Option<(Preview, Vec<usize>)>, CliError> {
    if exact_jobs.len() != demands.len() || !exact_jobs.contains(&signer) || !unreserved(signer)? {
        return Ok(None);
    }
    let mut keep = Vec::new();
    let mut deferred = Vec::new();
    for (&index, demand) in exact_jobs.iter().zip(demands) {
        if index != signer && unreserved(index)? {
            deferred.push(index);
        } else {
            keep.push(demand.clone());
        }
    }
    if deferred.is_empty() { return Ok(None); }
    let turn = preview(&keep)?;
    Ok(Some((turn, deferred)))
}

impl SeriesCapacity {
    pub(super) fn independent_pipeline(&self, version: Option<u8>) -> bool {
        self.jobs.len() > 1 && super::super::miner_series::independent_jobs(version, self.jobs.iter().map(|job| job.selector))
    }

    pub(in crate::paid_submission) fn new(genesis: Hash64, manifest: Hash64, jobs: Vec<CapacityJob>) -> Arc<Self> {
        Arc::new(Self { genesis, manifest, jobs })
    }

    async fn retained_original(&self, stage:Option<SignedStage>, node:&wallet::NodeView,
        view:&PalwStateCarriageVerifiedV1, prior:bool,
    )->Result<Option<(super::PriorIntake, Value)>,CliError> {
        let Some(stage) = stage else {return Ok(None)};
        if stage.genesis!=self.genesis { return Err(error("finite-series retained Original has another genesis")); }
        let group=stage.transactions.into_iter().map(Transaction::try_from).collect::<Result<Vec<_>,_>>().map_err(error)?;
        let reference=Moe2AwardReference::from_transactions(&group).map_err(|e|error(e.reason()))?;
        let Some((block,_))=view.state.qf1_original_receipt(reference.claim) else {
            if prior && super::closed_empty_intake(node,&view.state,&reference).await? {
                return Ok(Some((super::PriorIntake::ClosedEmpty,json!({
                    "claim":reference.claim,"reservation":reference.reservation,"close":reference.close,"slot":reference.slot,
                    "capacityAccounting":"no new demand; existing native reservations remain charged",
                }))));
            }
            return Ok(None);
        };
        let body=super::super::qf1_source_body(node,&view.state,block).await?;
        if !super::super::contains_signed_group(&body.transactions,&group) {
            return Err(error("finite-series retained Original differs from the selected source"));
        }
        Ok(Some((super::PriorIntake::Selected,json!({"claim":reference.claim,"source":block,"reservation":reference.reservation,
            "retainedBytes":view.state.winner_work_material_bytes(reference.reservation),
            "capacityAccounting":"already-in-native-state; no duplicate demand"}))))
    }

    pub(in crate::paid_submission) async fn evaluate(&self,node:&wallet::NodeView,
        view:&PalwStateCarriageVerifiedV1,head:&kaspa_rpc_core::RpcHeader,
        current:Option<(usize,&Value,Option<u8>)>,
    )->Result<CapacityObservation,CliError> {
        if node.params.genesis.hash!=self.genesis { return Err(error("finite-series capacity genesis differs")); }
        let profile=node.params.isolated_gc2_profile_at(head.daa_score)
            .filter(|p|p.manifest().version==2).ok_or_else(||error("finite-series capacity needs the selected P2 profile"))?;
        if current.is_some_and(|(at,_,_)|at >= self.jobs.len()) {
            return Err(error("follow-on candidate is outside its finite-series inventory"));
        }
        // Older profiles without native aggregate quotes keep the full check.
        // The current demand is decoded and checked against its actual clock
        // below, even if a deferred job occurs earlier in manifest order.
        let independent_signer=current.and_then(|(at,quote,version)|
            (self.independent_pipeline(version) && has_native_demand(quote)).then_some(at));
        let mut deferred=Vec::new();
        let mut unsigned_expiries = Vec::new();
        let mut reports=Vec::new();
        let mut prior=Vec::new();
        let mut assigned=std::collections::HashSet::new();
        let mut demands=Vec::new();
        let mut demand_jobs=Vec::new();
        let mut minimums=Vec::new();
        let mut unresolved=0usize;
        let mut expired=0usize;
        let mut misses=0usize;
        let mut refused=None;
        let mut candidate=current.map(|(_,q,_)|Ok::<_,CliError>((
            q["candidateBlue"].as_u64().ok_or_else(||error("current native quote lacks blue"))?,
            q["candidateDaa"].as_u64().ok_or_else(||error("current native quote lacks DAA"))?,
        ))).transpose()?;
        for (index,job) in self.jobs.iter().enumerate() {
            let retained=JobGuard::recorded_assignment(&job.directory,self.genesis)?;
            let resolved = match job.selector.quote_assignment(
                &view.state, self.genesis, index, &prior, &job.directory, retained.as_ref(),
            )? {
                QuotedAssignment::Current(id) => id,
                QuotedAssignment::Detached(id) => {
                    unique_assignment(&mut assigned, None, Some(id))?;
                    return Ok(detached_assignment(index, id, view.parent));
                }
            };
            unique_assignment(&mut assigned,resolved,retained.as_ref().map(|pin|pin.assignment))?;
            let signing=current.is_some_and(|(at,_,_)|at==index);
            if signing && (resolved.is_none() || job.directory.join("original.json").try_exists().map_err(error)?
                || job.directory.join("registration.json").try_exists().map_err(error)?) {
                return Err(error("fresh follow-on quote cannot replace an unresolved or retained signed job"));
            }
            let inputs = super::reload_series(&job.request, &job.miner, job.signers.as_deref(), &job.pins)?;
            if input_binding(&inputs)? != job.input { return Err(error("finite-series capacity authorization changed")); }
            let sealed = super::super::registration_resume::sealed_registration(
                &job.directory, self.genesis, resolved, &job.miner, &inputs, job.shared_exec,
            )?;
            if signing && sealed.is_some() {
                return Err(error("fresh follow-on quote cannot replace a sealed registration"));
            }
            let (miss, original) = if job.shared_exec {
                (None, super::signing_journal::read::<SignedStage>(&job.directory.join("original.json"),64<<20)?)
            } else {
                super::super::miner_series::selected_miss::local_outcome(node,&job.directory,&inputs,sealed.as_ref())?
            };
            if let Some(miss) = miss {
                if signing || job.directory.join("original.json").try_exists().map_err(error)?
                    || job.directory.join("expired.json").try_exists().map_err(error)?
                {
                    return Err(error("finite-series Ticket miss conflicts with another outcome or fresh signature"));
                }
                let selector = job.selector.resolve(index, &prior)?;
                let selected = super::super::miner_series::selected_miss::reconcile(
                    node, view, selector, resolved, retained.as_ref(), &job.directory, &job.miner, &inputs, &miss,
                ).await?;
                if let Some(accounting) = selected {
                    prior.push(retained);
                    misses += 1;
                    reports.push(json!({"job":index,"status":"selected-ticket-miss","accounting":accounting}));
                    continue;
                }
                // Never infer release from a local file on a detached branch.
                return Ok(CapacityObservation { peers: DeferredPeers::default(), no_known_overcommit:false, report:json!({
                    "status":"ticket-miss-reconciliation-pending","job":index,"stateParent":view.parent,
                    "resumeCondition":"selected EXEC and native reservation or closed empty intake",
                    "fullSeriesAdmissionProven":false,"currentNativeAdmissionStillRequired":true,
                    "reservationsCreated":0,"signatures":0,
                }) });
            }
            prior.push(retained);
            if let Some((intake,original))=self.retained_original(original,node,view,current.is_some_and(|(at,_,version)|super::check_pipeline_peer(at,index,version))).await? {
                let status = if intake == super::PriorIntake::ClosedEmpty {
                    expired += 1;
                    "expired-empty-intake"
                } else {
                    "selected-original"
                };
                reports.push(json!({"job":index,"status":status,"original":original}));
                continue;
            }
            // The Original read may have awaited its retained source. Reopen
            // authorization and registration before considering new demand.
            let inputs=super::reload_series(&job.request,&job.miner,job.signers.as_deref(),&job.pins)?;
            if input_binding(&inputs)?!=job.input { return Err(error("finite-series capacity authorization changed")); }
            if let SeriesAssignment::Selected(Assignment::Exact(id)) = job.selector {
                let expiry = UnsignedExpiry {
                    directory: job.directory.clone(), genesis: self.genesis, manifest: self.manifest, assignment: id,
                };
                let deadline = inputs.intent.deadline();
                if expiry.eligible(independent_signer, index, head.daa_score, deadline)? {
                    unsigned_expiries.push(expiry);
                    expired += 1;
                    reports.push(json!({"job":index,"status":"expired-unsigned-intake",
                        "selectedAssignment":id,"deadlineExclusiveDaa":deadline,"selectedHeadDaa":head.daa_score,
                        "capacityAccounting":"no fresh registration; existing native reservations remain charged"}));
                    continue;
                }
            }
            let saved_registration = super::super::registration_resume::sealed_job(
                &job.directory, self.genesis, resolved, &job.miner, &inputs, job.shared_exec,
            )?;
            if saved_registration != sealed.is_some() {
                return Err(error("finite-series registration changed during capacity review"));
            }
            if signing && saved_registration {
                return Err(error("fresh follow-on quote cannot replace a sealed registration"));
            }
            let quote=if let Some((at,quote,_))=current.filter(|(at,_,_)|*at==index) {
                let _=at; quote.clone()
            } else if saved_registration {
                json!({"status":"retained-registration-requires-normal-resume"})
            } else { super::registration_quote(node,view,head,resolved,&inputs).await? };
            if quote["status"] == "registration-template-changed" {
                // Do not substitute a lower bound for a lost candidate in
                // the aggregate pre-signature check. Retry on a fresh view.
                return Ok(CapacityObservation { peers: DeferredPeers::default(), no_known_overcommit: false, report: json!({
                    "status":"registration-template-changed", "job":index, "stateParent":view.parent,
                    "fullSeriesAdmissionProven":false, "currentNativeAdmissionStillRequired":true,
                    "reservationsCreated":0, "signatures":0,
                }) });
            }
            if has_native_demand(&quote) {
                let input:AggregateInput=serde_json::from_value(quote["courtBucketAtParent"]["nativeAggregateInput"].clone()).map_err(error)?;
                if input.stock_bytes==0 || input.service.verification_units==0 {
                    return Err(error("exact native P2 quote has empty aggregate demand"));
                }
                let clock=(input.candidate_blue,input.candidate_daa);
                if !same_candidate(&quote, view.parent, head.hash, clock, candidate)? {
                    return Ok(CapacityObservation { peers: DeferredPeers::default(), no_known_overcommit:false, report:json!({
                        "status":"registration-template-changed","job":index,"stateParent":view.parent,
                        "expectedCandidate":candidate,"observedCandidate":clock,"resumeCondition":"refresh all native quotes",
                        "fullSeriesAdmissionProven":false,"currentNativeAdmissionStillRequired":true,
                        "reservationsCreated":0,"signatures":0,
                    }) });
                }
                candidate.get_or_insert(clock);
                reports.push(json!({"job":index,"status":"exact-current-native-demand","quote":quote}));
                demand_jobs.push(index);
                demands.push(input);
                continue;
            }
            if !saved_registration && defer_peer(independent_signer,index,&quote,&job.directory)? {
                unresolved+=1;
                deferred.push(index);
                reports.push(json!({"job":index,"status":"independent-unsigned-deferred",
                    "selectedAssignment":resolved,"originalQuote":quote,
                    "capacityAccounting":"no concurrent close; existing native reservations remain charged",
                    "resumeCondition":"recheck this assignment on its own next unsigned admission"}));
                continue;
            }
            if quote["status"]=="court-capacity-refused"
                && quote["nativeCapacity"]["kind"]!="p2-population-pending" {
                refused=Some(quote["reason"].as_str().unwrap_or("native job capacity refused").to_owned());
            }
            unresolved+=1;
            let opening=inputs.intent.opening_path().map(|path|optional_record(path)).transpose()?.flatten()
                .map(|raw|serde_json::from_slice::<misaka_cli::paid_registration::p2_opening::SignedOpening>(&raw)
                    .map_err(error)).transpose()?;
            let (clock,split)=if let Some(opening)=opening {
                opening.check_source(&node.client,&node.params).await.map_err(error)?;
                let (context,_,_)=opening.parts().map_err(error)?;
                let row=kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistration::inspect_context(&context)
                    .map_err(|_|error("invalid finite-series signed opening"))?;
                if row.gc2_terms.is_none_or(|t|t.protocol_profile!=profile.id()) {
                    return Err(error("finite-series opening has another native profile"));
                }
                (row.court_policy.ok_or_else(||error("finite-series opening omits its Court policy"))?,row.split_filing_policy)
            } else {
                (kaspa_consensus_core::palw_gc2::court_schedule::opening_policy(&node.params,head.daa_score).map_err(error)?,
                    node.params.palw_split_filing_policy_at(head.daa_score))
            };
            let minimum=minimum_exec_reservation_v2(profile,clock,split).map_err(error)?;
            let shared=node.params.palw_post_final_policy_at(head.daa_score).and_then(|p|p.deferred_award)
                .filter(|p|p.from_daa<=head.daa_score).ok_or_else(||error("finite-series Court calendar is inactive"))?;
            let (period,width)=shared.marker_calendar(&node.params,clock).map_err(error)?;
            demand_jobs.push(index);
            minimums.push((demands.len(), clock.hard));
            demands.push(AggregateInput { candidate_blue:0,candidate_daa:0,stock_bytes:minimum.material_bytes,
                last_hard:0,
                // One nonzero native carrier is a strict lower bound; no actual
                // group is admitted using these deliberately incomplete peaks.
                service:ServiceVector { compute_mass:1,transient_mass:1,verification_units:minimum.verification_units },
                period,width,planned_close:None,stages:None });
            reports.push(json!({"job":index,"status":"future-demand-lower-bound-only","minimum":minimum,
                "originalQuote":quote,"selectedAssignment":resolved,"completePopulationVerified":false,
                "omitted":"actual work, population metadata, fault stock, carrier peaks and exact stage deadlines"}));
        }
        let (blue,daa)=candidate.unwrap_or((head.blue_score,head.daa_score));
        set_minimum_horizons(&mut demands, &minimums, (blue,daa))?;
        let (unassigned,assigned)=view.state.winner_work_material_totals(daa).map_err(error)?;
        let stock_limit=node.params.palw_winner_material_stock_at(daa);
        let preview = |demands: &[AggregateInput], mut refused: Option<String>| -> Result<Preview, CliError> {
            let requested = sum_stock(demands)?;
            if !demands.is_empty() {
                if let Err(reason)=view.state.check_winner_material_stock(daa,demands.iter().map(|d|d.stock_bytes),stock_limit) {
                    if capacity_refusal(reason) { refused=Some(reason.to_owned()); } else { return Err(error(reason)); }
                }
            }
            let mut phases=None;
            if !demands.is_empty() && refused.is_none() {
                if demands.len()>16 {
                    refused=Some(SLOT_LIMIT.into());
                } else {
                    let cap=node.params.palw_winner_service_capacity_at(daa).ok_or_else(||error("missing adopted finite-series service capacity"))?;
                    let planned=node.params.palw_prospective_court_close_bound(&view.state,blue,daa).map_err(error)?;
                    let partition=if planned.is_some(){None}else{node.params.palw_shared_winner_mass_at(daa)};
                    let cap=view.state.winner_service_room_at(blue,daa,cap,partition).map_err(error)?;
                    let slots=demands.iter().map(|d|(d.last_hard,d.service,d.period,d.width)).collect::<Vec<_>>();
                    let stages=demands.iter().map(AggregateInput::stages).collect::<Vec<_>>();
                    let planned=demands.iter().filter_map(|d|d.planned_close).chain(planned).max();
                    match view.state.preview_shared_court_admission(blue,daa,cap,requested,&slots,&stages,planned) {
                        Ok(value)=>phases=Some(value),
                        Err(PHASE_SEARCH_LIMIT) if demands.len() > 1 => refused=Some(PHASE_SEARCH_LIMIT.into()),
                        Err(reason) if capacity_refusal(reason)=>refused=Some(reason.to_owned()),
                        Err(reason)=>return Err(error(reason)),
                    }
                }
            }
            Ok(Preview { bytes: requested, phases, refused })
        };
        let mut chosen = preview(&demands, refused)?;
        let mut aggregate = None;
        let mut ready_deferred = Vec::new();
        if let Some(at) = independent_signer
            && retry_ready_set(chosen.refused.as_deref(), minimums.len(), self.jobs.iter().any(|job| job.shared_exec))
            && let Some((turn, others)) = retry_independent(at, &demand_jobs, &demands,
                |index| unstarted(&self.jobs[index].directory), |subset| preview(subset, None))?
        {
            aggregate = Some(json!({"requestedBytes":chosen.bytes, "refusal":chosen.refused,
                "exactJobs":demand_jobs,"heldForSeparateTurn":others}));
            chosen = turn;
            for &index in &others {
                let row = reports.get_mut(index).filter(|r| r["job"].as_u64()==Some(index as u64))
                    .ok_or_else(|| error("missing independently deferred native quote"))?;
                row["status"] = json!("independent-ready-deferred");
                row["resumeCondition"] = json!("fresh turn with selected reservations and original deadlines");
            }
            unresolved += others.len();
            deferred.extend_from_slice(&others);
            demand_jobs.retain(|index| !others.contains(index));
            ready_deferred = others;
        }
        let Preview { bytes: requested, phases, mut refused } = chosen.checked()?;
        // Other quote/source lookups may have yielded while a peer started.
        // Reconcile on a fresh pass instead of proceeding with a stale omission.
        for &index in &deferred {
            if !unstarted(&self.jobs[index].directory)? {
                refused=Some("independent peer started during capacity preflight".into());
                break;
            }
        }
        if let Some((index,_,_))=current {
            let directory=&self.jobs[index].directory;
            super::super::registration_resume::check_empty_outcome(&directory.join("original.json"))?;
            super::super::check_new_miner_output(&directory.join("expired.json"))?;
            super::super::check_new_miner_output(&directory.join("registration.json"))?;
        }
        for expiry in &unsigned_expiries {
            if !expiry.unchanged()? {
                refused = Some("unsigned expiry changed during capacity preflight".into());
                break;
            }
        }
        let expired_unsigned = unsigned_expiries.len();
        let peers = DeferredPeers {
            directories: deferred.iter().map(|&i| self.jobs[i].directory.clone()).collect(),
            demand: current.map(|(_, quote, _)| booking(quote)),
            unsigned_expiries,
        };
        let known_fit=refused.is_none();
        Ok(CapacityObservation { peers, no_known_overcommit:known_fit, report:json!({
            "aggregateAttempt":aggregate,"independentlyDeferredReadyJobs":ready_deferred,
            "deferredJobs":deferred,"currentJob":current.map(|(index,_,_)|index),
            "stateParent":view.parent,"stateParentDaa":view.parent_daa,"stateRoot":view.state_root,
            "candidateBlue":blue,"candidateDaa":daa,"jobs":reports,"unresolvedJobs":unresolved,
            "requestedBytes":requested,"unassignedBytes":unassigned.to_string(),"assignedBytes":assigned.to_string(),
            "limitBytes":stock_limit,"prospectivePhases":phases,"prospectiveJobs":demand_jobs,"refusal":refused,
            "status":if !known_fit {"prospective-set-refused"} else if unresolved>0 {"future-demands-pending"} else {"exact-prospective-set-fits"},
            "selectedTicketMisses":misses,"expiredUnsignedIntakes":expired_unsigned,
            "fullSeriesAdmissionProven":known_fit && unresolved==0 && expired==0 && misses==0,
            "currentNativeAdmissionStillRequired":true,"reservationsCreated":0,"signatures":0,
            "interpretation":if deferred.is_empty() {
                "same selected parent; future lower bounds can reject a known overcommit but cannot certify future jobs"
            } else {
                "same selected parent; deferred unsigned peers must repeat native admission before signing"
            },
        })})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_daa_does_not_authorize_combining_two_blue_candidates() {
        let parent = Hash64::from_u64_word(10);
        let head = Hash64::from_u64_word(11);
        let quote = json!({"point":parent,"freezeParent":head,"candidateBlue":13,"candidateDaa":8});
        let check = |other| same_candidate(&quote, parent, head, (13,8), other).unwrap();
        assert!(check(None));
        assert!(check(Some((13,8))));
        assert!(!check(Some((14,8))));
        assert!(!check(Some((13,9))));
        assert!(same_candidate(&quote, head, parent, (13,8), None).is_err());
        assert!(same_candidate(&quote, parent, head, (12,8), None).is_err());
        assert!(same_candidate(&quote, parent, head, (13,7), None).is_err());
    }

    #[test]
    fn detached_assignment_cannot_clear_the_pre_signature_capacity_check() {
        let h = Hash64::from_u64_word;
        let wait = detached_assignment(2, h(3), h(4));
        assert!(!wait.no_known_overcommit);
        assert!(wait.peers.directories.is_empty());
        assert_eq!(wait.report["retainedAssignment"], json!(h(3)));
        assert_eq!(wait.report["stateParent"], json!(h(4)));
        assert_eq!(wait.report["signatures"], 0);
        assert_eq!(wait.report["reservationsCreated"], 0);
        assert_eq!(wait.report["fullSeriesAdmissionProven"], false);
    }

    #[test]
    fn aliases_cannot_reissue_a_disconnected_or_expired_series_assignment() {
        let h=Hash64::from_u64_word;
        let mut ids=std::collections::HashSet::new();
        unique_assignment(&mut ids,None,None).unwrap();
        unique_assignment(&mut ids,None,Some(h(1))).unwrap();
        assert!(unique_assignment(&mut ids,Some(h(1)),None).is_err());
        assert!(unique_assignment(&mut ids,Some(h(2)),Some(h(3))).is_err());
        unique_assignment(&mut ids,Some(h(2)),Some(h(2))).unwrap();
        assert!(unique_assignment(&mut ids,None,Some(h(2))).is_err());
    }
    #[test]
    fn only_an_unavailable_unsigned_independent_peer_yields() {
        let dir = tempfile::tempdir().unwrap();
        let peer = dir.path().join("later");
        for status in ["court-capacity-refused", "model-intake-paused", "registration-window-closed",
            "awaiting-selected-PREPARED", "awaiting-selected-allocation"] {
            let quote = json!({"status":status});
            assert!(defer_peer(Some(0), 1, &quote, &peer).unwrap());
            assert!(defer_peer(Some(1), 0, &quote, &peer).unwrap());
            assert!(!defer_peer(Some(0), 0, &quote, &peer).unwrap());
            assert!(!defer_peer(None, 1, &quote, &peer).unwrap());
        }
        for status in ["registration-template-changed", "native-unsigned-admission-quote",
            "missing-owner-opening-output-path", "retained-registration-requires-normal-resume", "unknown"] {
            assert!(!defer_peer(Some(0), 1, &json!({"status":status}), &peer).unwrap());
        }
    }

    #[test]
    fn lower_bound_or_missing_native_aggregate_never_enables_deferral() {
        let mut quote = json!({"completeP2PopulationVerified":false,
            "courtBucketAtParent":{"nativeAggregateInput":{"stockBytes":1}}});
        assert!(!has_native_demand(&quote));
        quote["completeP2PopulationVerified"] = json!(true);
        assert!(has_native_demand(&quote));
        quote["courtBucketAtParent"]["nativeAggregateInput"] = Value::Null;
        assert!(!has_native_demand(&quote));
    }

    #[test]
    fn partial_or_recovered_registration_cannot_be_omitted_as_unsigned() {
        let quote = json!({"status":"court-capacity-refused"});
        for marker in ["registration.json", "original.json", "expired.json", "original.json.miss.json",
            ".palw-attempt-old.outcome.json", ".palw-attempt-old.json", ".palw-registration-old.reserved",
            ".palw-registration-old.stages", ".palw-registration-old.json"] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join(".follow-on-assignment.json"), b"pin").unwrap();
            assert!(defer_peer(Some(0), 1, &quote, dir.path()).unwrap());
            let path = dir.path().join(marker);
            if marker.ends_with(".stages") { std::fs::create_dir(path).unwrap(); }
            else { std::fs::write(path, b"retained").unwrap(); }
            assert!(!unstarted(dir.path()).unwrap(), "{marker}");
            assert!(!defer_peer(Some(0), 1, &quote, dir.path()).unwrap(), "{marker}");
        }
    }
    fn expired_peer(dir: &std::path::Path) -> UnsignedExpiry {
        let h = Hash64::from_u64_word;
        let expiry = UnsignedExpiry { directory: dir.to_owned(), genesis: h(1), manifest: h(2), assignment: h(3) };
        let marker = json!({"version":1,"genesis":h(1),"manifest":h(2),"assignment":h(3),
            "outcome":"window_expired","countsAsMissingCycle":true});
        std::fs::write(dir.join("expired.json"), serde_json::to_vec(&marker).unwrap()).unwrap();
        expiry
    }

    #[test]
    fn unsigned_expiry_needs_the_same_authority_and_an_elapsed_selected_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let mut expiry = expired_peer(dir.path());
        assert!(!expiry.eligible(None, 1, 100, 100).unwrap());
        assert!(!expiry.eligible(Some(1), 1, 100, 100).unwrap());
        assert!(!expiry.eligible(Some(0), 1, 99, 100).unwrap());
        assert!(expiry.eligible(Some(0), 1, 100, 100).unwrap());
        assert!(!unstarted(dir.path()).unwrap());
        expiry.manifest = Hash64::from_u64_word(4);
        assert!(expiry.eligible(Some(0), 1, 101, 100).is_err());
        expiry.manifest = Hash64::from_u64_word(2);
        expiry.assignment = Hash64::from_u64_word(4);
        assert!(expiry.eligible(Some(0), 1, 101, 100).is_err());
    }

    #[test]
    fn an_expiry_cannot_hide_retained_work_or_change_before_signing() {
        for name in ["registration.json", "original.json", "original.json.miss.json", ".palw-attempt-old.json",
            ".palw-registration-old.reserved", ".palw-registration-old.stages", "archive-pending.json", "expired.json"] {
            let dir = tempfile::tempdir().unwrap();
            let expiry = expired_peer(dir.path());
            let quote = json!({"completeP2PopulationVerified":true,"courtBucketAtParent":{
                "nativeAggregateInput":{"candidateBlue":9,"candidateDaa":12,"stockBytes":4}}});
            let guard = DeferredPeers { directories: vec![], unsigned_expiries: vec![expiry],
                demand: Some(booking(&quote)) };
            guard.check_report(&quote).unwrap();
            if name == "expired.json" {
                std::fs::remove_file(dir.path().join(name)).unwrap();
            } else {
                std::fs::write(dir.path().join(name), b"retained").unwrap();
            }
            assert!(!guard.unsigned_expiries[0].eligible(Some(1), 0, 12, 12).unwrap(), "{name}");
            assert!(guard.check_report(&quote).is_err(), "{name}");
        }
    }

    fn demand(bytes:u64)->AggregateInput {
        AggregateInput { candidate_blue:1,candidate_daa:1,stock_bytes:bytes,last_hard:2,
            service:ServiceVector { compute_mass:1,transient_mass:1,verification_units:1 },
            period:8,width:10,planned_close:None,stages:None }
    }
    #[test]
    fn only_complete_individual_native_capacity_refusals_can_split() {
        for reason in [SLOT_LIMIT, PHASE_SEARCH_LIMIT, "insufficient winner material stock", "no distinct Court phases meet all slot deadlines"] {
            assert!(retry_ready_set(Some(reason), 0, false));
            assert!(!retry_ready_set(Some(reason), 1, false));
            assert!(!retry_ready_set(Some(reason), 0, true));
        }
        assert!(!retry_ready_set(None, 0, false));
        assert!(!retry_ready_set(Some("invalid paid dealer calendar"), 0, false));
        assert!(!retry_ready_set(Some("public Court reservation position limit exceeded"), 0, false));
        assert!(!retry_ready_set(Some("registration-template-changed"), 0, false));
    }

    #[test]
    fn exhausted_public_search_requires_a_new_conclusive_native_preview() {
        let rows = [demand(2), demand(3), demand(5)];
        let preview = |subset: &[AggregateInput]| -> Result<Preview, CliError> {
            Ok(Preview { bytes: sum_stock(subset)?, phases: None,
                refused: (subset.len() > 1).then(|| PHASE_SEARCH_LIMIT.to_owned()) })
        };
        let all = preview(&rows).unwrap();
        assert!(retry_ready_set(all.refused.as_deref(), 0, false));
        assert!(all.checked().is_err());
        let jobs = [0, 1, 2];
        let (single, deferred) = retry_independent(1, &jobs, &rows, |_| Ok(true), preview).unwrap().unwrap();
        assert_eq!(deferred, [0, 2]);
        assert_eq!(single.checked().unwrap().bytes, 3);
        let (held, deferred) = retry_independent(1, &jobs, &rows, |i| Ok(i != 2), preview).unwrap().unwrap();
        assert_eq!(deferred, [0]);
        assert!(held.checked().is_err());
    }

    #[test]
    fn ready_jobs_take_separate_turns_without_spending_the_same_room() {
        // Non-contiguous indices: an already selected job and a paused job
        // are not present in this vector. Their native charges remain live.
        let jobs = [1, 4];
        let batch = [demand(4), demand(4)];
        let check = |booked: u64, rows: &[AggregateInput]| -> Result<Preview, CliError> {
            let bytes = sum_stock(rows)?;
            let refused = (booked + bytes > 10).then(|| "insufficient winner material stock".to_owned());
            Ok(Preview { bytes, phases: None, refused })
        };
        assert!(check(3, &batch).unwrap().refused.is_some());
        for signer in jobs {
            let retry = |booked| retry_independent(signer, &jobs, &batch, |_| Ok(true), |rows| check(booked, rows));
            let (turn, deferred) = retry(3).unwrap().unwrap();
            assert!(turn.refused.is_none());
            assert_eq!(turn.bytes, 4);
            assert_eq!(deferred, vec![if signer == 1 { 4 } else { 1 }]);
            assert!(retry(7).unwrap().unwrap().0.refused.is_some());
        }
    }

    #[test]
    fn partial_and_signed_peers_retain_stock_service_and_deadlines_across_repricing() {
        let jobs = [0, 2, 3, 5];
        let mut batch = [demand(3), demand(7), demand(4), demand(11)];
        batch[3].last_hard = 99;
        batch[3].service.verification_units = 401;
        let (turn, deferred) = retry_independent(3, &jobs, &batch, |i| Ok(i == 0 || i == 3), |rows| {
            assert_eq!(rows.iter().map(|r| r.stock_bytes).collect::<Vec<_>>(), [7, 4, 11]);
            assert_eq!((rows[2].last_hard, rows[2].service.verification_units), (99, 401));
            Ok(Preview { bytes: sum_stock(rows)?, phases: None, refused: Some("still full".into()) })
        }).unwrap().unwrap();
        assert_eq!(deferred, [0]);
        assert_eq!(turn.bytes, 22);
        assert!(turn.refused.is_some());
        for signer in [0, 6] {
            assert!(retry_independent(signer, &jobs, &batch, |i| Ok(i != 0), |_| unreachable!()).unwrap().is_none());
        }
        assert!(retry_independent(3, &jobs, &batch, |i| Ok(i == 3), |_| unreachable!()).unwrap().is_none());
        assert!(retry_independent(3, &jobs, &batch, |_| Ok(true), |_| Err(error("invalid calendar"))).is_err());
    }

    #[test]
    fn exact_booking_rechecks_full_costs_without_deferred_peers() {
        let report = json!({"candidateDaa":9,"candidateBlue":10,"registrationKey":"r","point":"p",
            "feeQuotes":[{"feeSompi":7}],"fundingAtParent":{"rewardSompi":4},
            "nonContextualMassByStage":[{"computeMass":8}],"privateKeyReads":null});
        let mut preview = report.clone();
        preview["privateKeyReads"] = json!(0);
        preview["executionContract"] = json!({"scope":"candidate"});
        preview["p2OpeningDigest"] = json!("opening");
        let guard = DeferredPeers { demand: Some(booking(&preview)), ..Default::default() };
        guard.check_report(&report).unwrap();
        for path in ["/point", "/registrationKey", "/feeQuotes/0/feeSompi",
            "/fundingAtParent/rewardSompi", "/nonContextualMassByStage/0/computeMass"] {
            let mut changed = report.clone();
            *changed.pointer_mut(path).unwrap() = Value::Null;
            assert!(guard.check_report(&changed).is_err(), "{path}");
        }
        guard.check_report(&report).unwrap();
    }

    #[test]
    fn deferred_check_rejects_new_journals_and_changed_native_demand_before_reservation() {
        let dir = tempfile::tempdir().unwrap();
        let quote = json!({"completeP2PopulationVerified":true,"courtBucketAtParent":{
            "nativeAggregateInput":{"candidateBlue":3,"candidateDaa":2,"stockBytes":4}}});
        let guard = DeferredPeers { directories: vec![dir.path().to_owned()], unsigned_expiries: vec![],
            demand: Some(booking(&quote)) };
        guard.check_report(&quote).unwrap();
        let mut changed = quote.clone();
        changed["courtBucketAtParent"]["nativeAggregateInput"]["candidateBlue"] = json!(4);
        assert!(guard.check_report(&changed).is_err());
        assert!(guard.check_report(&Value::Null).is_err());
        std::fs::write(dir.path().join(".palw-registration-peer.reserved"), b"held").unwrap();
        assert!(guard.check().is_err());
        assert!(guard.check_report(&quote).is_err());
    }

    #[test]
    fn unresolved_horizons_use_the_first_real_candidate_in_either_order() {
        for idx in [0usize,1] {
            let mut batch = [demand(10), demand(20)];
            let exact = &mut batch[1-idx];
            exact.candidate_blue = 30;
            exact.candidate_daa = 23;
            exact.last_hard = 37;
            set_minimum_horizons(&mut batch, &[(idx, 5)], (30,23)).unwrap();
            assert_eq!(batch[idx].last_hard, 28);
            assert_eq!(batch[1-idx].last_hard, 37);
            assert!(batch.iter().all(|d| (d.candidate_blue,d.candidate_daa) == (30,23)));
            assert_eq!(sum_stock(&batch).unwrap(),30);
        }
        assert!(set_minimum_horizons(&mut [demand(5)], &[(0, 2)], (3, u64::MAX-1)).is_err());
    }

    #[test]
    fn finite_stock_keeps_each_pool_and_checks_overflow() {
        assert_eq!(sum_stock(&vec![demand(180_577_897);4]).unwrap(),722_311_588);
        assert!(sum_stock(&[demand(u64::MAX),demand(1)]).is_err());
    }
    #[test]
    fn corrupt_history_is_not_reclassified_as_capacity_wait() {
        assert!(capacity_refusal("insufficient winner material stock"));
        assert!(capacity_refusal("shared ordinary and Court verification capacity exhausted"));
        assert!(!capacity_refusal("invalid paid dealer calendar"));
        assert!(!capacity_refusal("assigned winner service vector missing Claim"));
    }
}
