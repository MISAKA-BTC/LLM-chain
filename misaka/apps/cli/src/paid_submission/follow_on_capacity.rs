//! Read-only finite-series capacity preflight. Every exact demand comes from
//! the ordinary native P2 booking validator. Future jobs have lower bounds only.
use super::{error, input_binding, optional_record, JobGuard, MinerInputs, SignedStage};
use super::super::{assignment::Assignment, miner_series::SeriesAssignment};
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
        Ok(Self { selector, directory, request, miner, signers, pins: super::panel_pins(inputs)?, input: input_binding(inputs)? })
    }
}

pub(in crate::paid_submission) struct SeriesCapacity { genesis: Hash64, jobs: Vec<CapacityJob> }

pub(in crate::paid_submission) struct CapacityObservation {
    /// This only permits continuing to the exact current-job admission check.
    /// It never asserts that unresolved future jobs have obtained reservations.
    pub no_known_overcommit: bool,
    pub report: Value,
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

impl SeriesCapacity {
    pub(super) fn independent_pipeline(&self, version: Option<u8>) -> bool {
        self.jobs.len() > 1 && super::super::miner_series::independent_jobs(version, self.jobs.iter().map(|job| job.selector))
    }

    pub(in crate::paid_submission) fn new(genesis: Hash64, jobs: Vec<CapacityJob>) -> Arc<Self> {
        Arc::new(Self { genesis, jobs })
    }

    async fn retained_original(&self, job:&CapacityJob, node:&wallet::NodeView,
        view:&PalwStateCarriageVerifiedV1, prior:bool,
    )->Result<Option<(super::PriorIntake, Value)>,CliError> {
        let path=job.directory.join("original.json");
        let Some(stage) = super::signing_journal::read::<SignedStage>(&path,64<<20)? else {return Ok(None)};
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
        let mut reports=Vec::new();
        let mut prior=Vec::new();
        let mut assigned=std::collections::HashSet::new();
        let mut demands=Vec::new();
        let mut unresolved=0usize;
        let mut expired=0usize;
        let mut refused=None;
        let mut candidate=current.map(|(_,q,_)|Ok::<_,CliError>((
            q["candidateBlue"].as_u64().ok_or_else(||error("current native quote lacks blue"))?,
            q["candidateDaa"].as_u64().ok_or_else(||error("current native quote lacks DAA"))?,
        ))).transpose()?;
        for (index,job) in self.jobs.iter().enumerate() {
            let retained=JobGuard::recorded_assignment(&job.directory,self.genesis)?;
            let resolved=match job.selector.resolve(index,&prior) {
                Ok(Assignment::Exact(id))=>Some(id),
                Ok(Assignment::Successor{successor_of})=>view.state.tb1_cohort_successor(successor_of)
                    .map_err(error)?.map(|r|r[0]),
                Err(_)=>None,
            };
            unique_assignment(&mut assigned,resolved,retained.as_ref().map(|pin|pin.assignment))?;
            let signing=current.is_some_and(|(at,_,_)|at==index);
            if signing && (resolved.is_none() || job.directory.join("original.json").try_exists().map_err(error)?
                || job.directory.join("registration.json").try_exists().map_err(error)?) {
                return Err(error("fresh follow-on quote cannot replace an unresolved or retained signed job"));
            }
            prior.push(retained);
            if let Some((intake,original))=self.retained_original(job,node,view,current.is_some_and(|(at,_,version)|super::check_pipeline_peer(at,index,version))).await? {
                let status = if intake == super::PriorIntake::ClosedEmpty {
                    expired += 1;
                    "expired-empty-intake"
                } else {
                    "selected-original"
                };
                reports.push(json!({"job":index,"status":status,"original":original}));
                continue;
            }
            let inputs=super::reload_series(&job.request,&job.miner,job.signers.as_deref(),&job.pins)?;
            if input_binding(&inputs)?!=job.input { return Err(error("finite-series capacity authorization changed")); }
            let saved_registration=job.directory.join("registration.json").try_exists().map_err(error)?;
            let quote=if let Some((at,quote,_))=current.filter(|(at,_,_)|*at==index) {
                let _=at; quote.clone()
            } else if saved_registration {
                json!({"status":"retained-registration-requires-normal-resume"})
            } else { super::registration_quote(node,view,head,resolved,&inputs).await? };
            if quote["status"] == "registration-template-changed" {
                // Do not substitute a lower bound for a lost candidate in
                // the aggregate pre-signature check. Retry on a fresh view.
                return Ok(CapacityObservation { no_known_overcommit: false, report: json!({
                    "status":"registration-template-changed", "job":index, "stateParent":view.parent,
                    "fullSeriesAdmissionProven":false, "currentNativeAdmissionStillRequired":true,
                    "reservationsCreated":0, "signatures":0,
                }) });
            }
            if quote["completeP2PopulationVerified"]==true && quote["courtBucketAtParent"]["nativeAggregateInput"].is_object() {
                let input:AggregateInput=serde_json::from_value(quote["courtBucketAtParent"]["nativeAggregateInput"].clone()).map_err(error)?;
                if input.stock_bytes==0 || input.service.verification_units==0 {
                    return Err(error("exact native P2 quote has empty aggregate demand"));
                }
                let clock=(input.candidate_blue,input.candidate_daa);
                if signing && candidate!=Some(clock) {
                    return Err(error("follow-on reservation demand differs from its actual close candidate"));
                }
                if candidate.is_some_and(|c|c!=clock) { unresolved+=1; }
                candidate.get_or_insert(clock);
                reports.push(json!({"job":index,"status":"exact-current-native-demand","quote":quote}));
                demands.push(input);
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
            let (blue,daa)=candidate.unwrap_or((head.blue_score,head.daa_score));
            demands.push(AggregateInput { candidate_blue:blue,candidate_daa:daa,stock_bytes:minimum.material_bytes,
                last_hard:daa.checked_add(clock.hard).ok_or_else(||error("finite-series minimum horizon overflows"))?,
                // One nonzero native carrier is a strict lower bound; no actual
                // group is admitted using these deliberately incomplete peaks.
                service:ServiceVector { compute_mass:1,transient_mass:1,verification_units:minimum.verification_units },
                period,width,planned_close:None,stages:None });
            reports.push(json!({"job":index,"status":"future-demand-lower-bound-only","minimum":minimum,
                "originalQuote":quote,"selectedAssignment":resolved,"completePopulationVerified":false,
                "omitted":"actual work, population metadata, fault stock, carrier peaks and exact stage deadlines"}));
        }
        let (blue,daa)=candidate.unwrap_or((head.blue_score,head.daa_score));
        let requested=sum_stock(&demands)?;
        let (unassigned,assigned)=view.state.winner_work_material_totals(daa).map_err(error)?;
        let stock_limit=node.params.palw_winner_material_stock_at(daa);
        if !demands.is_empty() {
            if let Err(reason)=view.state.check_winner_material_stock(daa,demands.iter().map(|d|d.stock_bytes),stock_limit) {
                if capacity_refusal(reason) { refused=Some(reason.to_owned()); } else { return Err(error(reason)); }
            }
        }
        let mut phases=None;
        if !demands.is_empty() && refused.is_none() {
            if demands.len()>16 {
                refused=Some("finite prospective set exceeds the native sixteen-slot admission bound".into());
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
                    Err(reason) if capacity_refusal(reason)=>refused=Some(reason.to_owned()),
                    Err(reason)=>return Err(error(reason)),
                }
            }
        }
        let known_fit=refused.is_none();
        Ok(CapacityObservation { no_known_overcommit:known_fit, report:json!({
            "stateParent":view.parent,"stateParentDaa":view.parent_daa,"stateRoot":view.state_root,
            "candidateBlue":blue,"candidateDaa":daa,"jobs":reports,"unresolvedJobs":unresolved,
            "requestedBytes":requested,"unassignedBytes":unassigned.to_string(),"assignedBytes":assigned.to_string(),
            "limitBytes":stock_limit,"prospectivePhases":phases,"refusal":refused,
            "status":if !known_fit {"prospective-set-refused"} else if unresolved>0 {"future-demands-pending"} else {"exact-prospective-set-fits"},
            "fullSeriesAdmissionProven":known_fit && unresolved==0 && expired==0,
            "currentNativeAdmissionStillRequired":true,"reservationsCreated":0,"signatures":0,
            "interpretation":"same selected parent; future lower bounds can reject a known overcommit but cannot certify future jobs",
        })})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn demand(bytes:u64)->AggregateInput {
        AggregateInput { candidate_blue:1,candidate_daa:1,stock_bytes:bytes,last_hard:2,
            service:ServiceVector { compute_mass:1,transient_mass:1,verification_units:1 },
            period:8,width:10,planned_close:None,stages:None }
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
