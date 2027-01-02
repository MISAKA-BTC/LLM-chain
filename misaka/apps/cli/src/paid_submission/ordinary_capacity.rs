//! Capacity of normal paid jobs at a selected state. A future slot is never booked by this inspection.
mod registered;
use super::{error, MinerInputs};
use crate::{wallet::NodeView, CliError};
use kaspa_consensus_core::{
    Hash64, palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    palw_tb1::{mad2_admission::registration, winner_capacity::{self, ServiceVector}},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use kaspa_rpc_core::RpcHeader;
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Clone, Copy)]
struct Demand { stock: u64, service: ServiceVector }

struct Room { stock_limit: Option<u64>, unassigned: u128, assigned: u128, service: ServiceVector }
struct Snapshot {
    parent: Hash64, parent_daa: u64, state_root: Hash64, daa: u64, stock_limit: Option<u64>, unassigned: u128, assigned: u128,
}

// P2 takes another pass over the series to evaluate capacity. Never
// publish a Job priced on the previous pass alongside a changed quote or
// a lower bound. A detached or otherwise unobserved series has no fresh
// collective approval. Ordinary inspection only takes one pass.
pub(super) fn check_reopened_quotes(jobs: &[Value], capacity: &Value) -> Result<(), CliError> {
    let exact = |q: &Value| q["status"] == "native-unsigned-admission-quote";
    for (index, job) in jobs.iter().enumerate() {
        let quote = &job["registrationQuote"];
        let row = &capacity["jobs"][index];
        let fresh = &row["quote"];
        // No pass is required for a retained obligation. A missing row
        // can never attest to an exact result, including an early stop.
        if !exact(quote) && !exact(fresh) && !exact(&row["originalQuote"]) && row["status"] != "exact-current-native-demand" {
            continue;
        }
        let lower_bound = row["status"] == "future-demand-lower-bound-only"
            && capacity["fullSeriesAdmissionProven"] == false && row["originalQuote"] == *quote && fresh.is_null();
        let same = row["status"] == "exact-current-native-demand" && fresh == quote
            && capacity["candidateBlue"] == quote["candidateBlue"] && capacity["candidateDaa"] == quote["candidateDaa"];
        if !exact(quote) || !quote["candidateObservation"].is_object() || row["job"].as_u64() != Some(index as u64)
            || !(same || lower_bound)
        {
            return Err(error("native series candidate withdrawn or repriced; refresh all Job quotes"));
        }
    }
    Ok(())
}

fn binds_stock(quote: &Value, parent: Hash64, parent_daa: u64, daa: u64, stock: u64) -> bool {
    let court = &quote["courtBucketAtParent"];
    stock != 0 && quote["point"] == parent.to_string() && parent_daa <= daa
        && ["workMaterialAtParent", "fundingAtParent", "courtBucketAtParent"].iter().all(|key|
            quote.get(*key).is_none_or(|m| m["block"] == quote["point"] && m["evaluatedAtDaa"].as_u64() == Some(daa)))
        && quote.get("workMaterialAtParent").is_none_or(|m| m["daa"].as_u64() == Some(parent_daa))
        && court.get("newReservedStockBytes").is_none_or(|v| v.as_u64() == Some(stock))
        && quote.get("executionContract").is_none_or(|c| c["nativePreview"]["reservedBytes"] == stock.to_string()
            && c["parent"] == quote["point"] && c["model"] == quote["class"]
            && c["registrationKey"] == quote["registrationKey"] && c["evaluatedDaa"] == daa.to_string())
}

fn lower_demand(
    node: &NodeView, view: &PalwStateCarriageVerifiedV1, daa: u64,
    request: &misaka_cli::paid_registration::RegistrationRequest<Option<Hash64>>,
    wire: &[u8], job_tokens: u32,
) -> Result<Demand,CliError> {
    let params=&node.params;
    let (model, decoder) = if let Some(m) = params.isolated_model_by_reference(request.accepted) {
        (m.model, registration::open_initial_hex64(request.accepted, &view.state, wire, params, daa))
    } else {
        let decision=view.state.common_admission_decision(request.accepted).ok_or_else(||error("missing reviewed model admission"))?;
        (decision.proposal.model, registration::open_registered_hex64(&decision.proposal,&view.state,wire,params,daa))
    };
    let class=view.state.tir_class_v1(&model).ok_or_else(||error("missing registered TIR model"))?;
    let mut decoder=decoder.ok_or_else(||error("opening does not reproduce the authorized registered model"))?;
    let gc2=params.isolated_gc2_profile_at(daa).is_some();
    if gc2 {decoder.frame_tokens=kaspa_consensus_core::palw_gc2::runtime::SEED_TOKENS;}
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle)=&params.palw_consensus_mode
        else { return Err(error("missing paid EXEC Court parameters")); };
    registered::check_limits(&decoder,job_tokens,request.decode_limit,request.max_leaves,bundle.court.max_step_leaf_count())
        .map_err(error)?;
    let clock=params.palw_winner_court_clock.filter(|c|c.from_daa<=daa).ok_or_else(||error("ordinary Court clock is inactive"))?;
    let split=params.palw_split_filing_policy_at(daa);
    let (stock,direct)=winner_capacity::check_registered_winner(params,&decoder,job_tokens,wire,&class.program,Some(clock),
        params.palw_local_evidence_policy_at(daa),split).map_err(error)?;
    // Every eventual registration carries at least zero context bytes. Native stage sizes
    // add the context length to fixed carriers; only the final contract can give the exact peak.
    let rate=if gc2 {winner_capacity::winner_service_rate_gc2}else{winner_capacity::winner_service_rate};
    let service=rate(params,0,job_tokens,request.max_leaves,clock,direct,split).map_err(error)?;
    Ok(Demand{stock,service})
}

/// Separate marker turns can share the maximum Mass, but each live slot
/// consumes its own stock and verification allowance. This is a lower bound
/// on concurrent occupancy; it never commits to when a successor will open.
fn concurrent_minimum(jobs: &[Demand]) -> Option<Demand> {
    let mut total=Demand{stock:0,service:ServiceVector::default()};
    for job in jobs {
        total.stock=total.stock.checked_add(job.stock)?;
        total.service.compute_mass=total.service.compute_mass.max(job.service.compute_mass);
        total.service.transient_mass=total.service.transient_mass.max(job.service.transient_mass);
        total.service.verification_units=total.service.verification_units.checked_add(job.service.verification_units)?;
    }
    Some(total)
}

fn concurrent_report(count:usize,minimum:Demand,stock:Option<&str>,service:Option<&str>)->Value {
    json!({"basis":"if-known-jobs-overlap-at-current-selected-state","knownJobs":count,
        "stockBytes":minimum.stock,"service":minimum.service,"stockRefusal":stock,"serviceRefusal":service,
        "overlapEstablished":false,"selectsNoFutureWindow":true})
}

fn resource_refusal(reason: &str) -> bool {
    matches!(reason, "insufficient winner material stock" | "winner service compute Mass exhausted" |
        "winner service transient Mass exhausted" | "winner service verification capacity exhausted")
}

fn status(refusal:bool,exact_jobs:usize,total_jobs:usize)->&'static str {
    if refusal {"prospective-set-refused"}
    else if total_jobs==1 && exact_jobs==1 {"exact-prospective-set-fits"}
    else {"future-demands-pending"}
}

pub(super) struct Review {
    jobs: Vec<Value>,
    wires: HashMap<Hash64,Vec<u8>>,
    minima: Vec<Demand>,
    exact: usize,
    bounded: usize,
    pub(super) refusal: Option<String>,
}

impl Review {
    pub(super) fn new()->Self { Self{jobs:Vec::new(),wires:HashMap::new(),minima:Vec::new(),exact:0,bounded:0,refusal:None} }

    pub(super) async fn observe(&mut self, node:&NodeView, view:&PalwStateCarriageVerifiedV1, head:&RpcHeader,
        inputs:&MinerInputs, quote:&Value)->Result<(),CliError> {
        let params=&node.params;
        let index=self.jobs.len();
        let reason=quote["status"].as_str().ok_or_else(||error("missing native registration quote status"))?;
        if reason=="court-capacity-refused" {self.refusal=Some(quote["reason"].as_str().unwrap_or("native Court capacity refused").into());}
        let pending=|why:&str| json!({"job":index,"status":"pending","reason":why,"registrationStatus":reason,
            "minimum":null,"upper":null,"selectedCapacityVerified":false});
        if reason=="retained-registration-requires-normal-resume" || reason=="court-capacity-refused" {
            self.jobs.push(pending(reason));return Ok(());
        }
        let exact=reason=="native-unsigned-admission-quote";
        let (stock,service,daa)=if exact {
            let (Some(stock),Some(daa))=(quote["reservedWorkMaterialBytes"].as_u64(),quote["candidateDaa"].as_u64()) else {
                self.jobs.push(pending("native job did not book quantified winner storage"));return Ok(());
            };
            if !binds_stock(quote, view.parent, view.parent_daa, daa, stock) {
                return Err(error("native material, funding and selected parent differ in the registration quote"));
            }
            let Some(service)=quote["courtBucketAtParent"].get("serviceDemandPerDaa") else {
                self.jobs.push(pending("native job did not book a quantified service vector"));return Ok(());
            };
            (stock,serde_json::from_value(service.clone()).map_err(error)?,daa)
        } else {
            let daa=head.daa_score;
            if params.isolated_gc2_profile_at(daa).is_some_and(|p|p.manifest().version==2)
                || !params.palw_ticket_qualified_panel_active_at(daa)
                || params.palw_winner_court_clock.is_none_or(|c|daa<c.from_daa) {
                self.jobs.push(pending("ordinary Court demand is not defined at this selected state"));return Ok(());
            }
            let request:misaka_cli::paid_registration::RegistrationRequest<Option<Hash64>>=
                serde_json::from_slice(&inputs.registration_bytes).map_err(error)?;
            let (class, anchor) = if let Some(m) = params.isolated_model_by_reference(request.accepted) {
                if view.state.paid_model_input_at(params, m.model, daa).map_err(error)? != Some((m.accepted, m.descriptor)) {
                    self.jobs.push(pending("awaiting active Genesis binding and market")); return Ok(());
                }
                self.wires.insert(m.accepted, m.disclosure.to_vec());
                (m.model, m.accepted)
            } else {
                let Some(vote)=view.state.common_admission_decision(request.accepted) else {
                    self.jobs.push(pending("awaiting selected registered model decision"));return Ok(());
                };
                let class=vote.proposal.model;
                if !vote.yes || view.state.effective_admission_receipt_at_cut(class,daa,params.palw_current_protocol_cut())!=Some((request.accepted,vote)) {
                    self.jobs.push(pending("reviewed decision is not the effective selected admission"));return Ok(());
                }
                if !view.state.model_mining_authorized_at_cut(class,daa,params.palw_current_protocol_cut())
                    || view.state.moe3_market(class).is_none() {
                    self.jobs.push(pending("awaiting mining authorization and the selected MOE3 market"));return Ok(());
                }
                if !self.wires.contains_key(&vote.anchor) {
                    let block=match super::qf1_source_body(node,&view.state,vote.anchor).await {
                        Ok(block)=>block,
                        Err(why)=>{self.jobs.push(pending(&format!("cannot authenticate selected model disclosure: {}",why.msg)));return Ok(());}
                    };
                    let mut matching=block.transactions.iter().filter(|tx|tx.subnetwork_id==SUBNETWORK_ID_PALW_LIFECYCLE)
                        .filter_map(|tx|tx.payload.strip_prefix(registration::HEX64_TAG.as_slice()))
                        .filter(|wire|registration::open_registered_hex64(&vote.proposal,&view.state,wire,params,daa).is_some());
                    let Some(wire)=matching.next() else {self.jobs.push(pending("verified model block has no matching HEX64 disclosure"));return Ok(());};
                    if matching.next().is_some(){return Err(error("ambiguous registered HEX64 disclosure"));}
                    self.wires.insert(vote.anchor,wire.to_vec());
                }
                (class, vote.anchor)
            };
            let tokenizer_bytes=misaka_cli::paid_hex64::read(&request.tokenizer,32<<20).map_err(error)?;
            let registered=view.state.tir_class_v1(&class).ok_or_else(||error("selected HEX64 class is missing"))?;
            if kaspa_consensus_core::palw_tokenizer_rendering_v1::palw_tokenizer_raw_commitment_v1(&tokenizer_bytes)!=registered.tokenizer_id {
                return Err(error("job tokenizer differs from selected model"));
            }
            let job=misaka_cli::paid_hex64::read(&request.job,32<<10).map_err(error)?;
            let ids=misaka_palw_base0::tokenizer::QwenTokenizer::from_json(&tokenizer_bytes).map_err(error)?
                .encode_without_specials(std::str::from_utf8(&job).map_err(error)?).map_err(error)?;
            let min=lower_demand(node,view,daa,&request,&self.wires[&anchor],u32::try_from(ids.len()).map_err(error)?)?;
            (min.stock,min.service,daa)
        };
        let Some(capacity)=params.palw_winner_service_capacity_at(daa) else {
            self.jobs.push(pending("selected service capacity inactive"));return Ok(());
        };
        let limit=params.palw_winner_material_stock_at(daa).zip(params.palw_winner_court_clock)
            .map(|(stock,c)|stock.min(c.network_stock_bytes));
        let (unassigned,assigned)=view.state.winner_work_material_totals(daa).map_err(error)?;
        let blue=if exact { quote["candidateBlue"].as_u64().ok_or_else(||error("missing exact candidate blue"))? } else {head.blue_score};
        let evaluated=if exact {
            serde_json::from_value(quote["courtBucketAtParent"]["serviceCapacityPerDaa"].clone()).map_err(error)?
        } else {
            // Without PREPARED the partition/phase is not yet selected. The full adopted
            // limit is an upper bound on available service. Even the least restrictive
            // shared-turn test must fit alongside existing native reservations.
            capacity
        };
        let stock_check=view.state.check_winner_material_stock(daa,std::iter::once(stock),limit);
        let service_check=if exact {Ok(())} else {view.state.check_shared_winner_service_vector(daa,daa,service,evaluated)};
        let mut unresolved_calendar=None;
        for why in stock_check.err().into_iter().chain(service_check.err()) {
            match why {
                why if resource_refusal(why)=>{self.refusal=Some(why.to_owned());}
                "GC2 occupies the shared Court marker window" | "historical winner still holds unquantified Court service" => {
                    unresolved_calendar=Some(why);
                }
                _=>return Err(error(why)),
            }
        }
        self.record(Demand{stock,service},Room{stock_limit:limit,unassigned,assigned,service:evaluated},
            reason,exact.then_some(blue),daa,unresolved_calendar);
        Ok(())
    }

    fn record(&mut self, minimum:Demand, room:Room, reason:&str, candidate_blue:Option<u64>, daa:u64, unresolved_calendar:Option<&str>) {
        let exact=candidate_blue.is_some();
        let demand=json!({"stockBytes":minimum.stock,"service":minimum.service});
        self.minima.push(minimum);
        self.bounded+=1;
        if exact {self.exact+=1;}
        self.jobs.push(json!({"job":self.jobs.len(),"status":if exact {"exact-native-admission"}else{"selected-state-lower-bound"},
            "registrationStatus":reason,"candidateBlue":candidate_blue,"evaluatedAtDaa":daa,
            "minimum":demand,"upper":if exact {Some(&demand)}else{None},
            "selectedCapacityVerified":exact,"unresolvedCalendar":unresolved_calendar,"stockLimitBytes":room.stock_limit,
            "unassignedBytes":room.unassigned.to_string(),"assignedBytes":room.assigned.to_string(),"serviceCapacity":room.service,
            "currentNativeAdmissionStillRequired":true}));
    }

    pub(super) fn finish(self,node:&NodeView,view:&PalwStateCarriageVerifiedV1,head:&RpcHeader)->Result<Value,CliError> {
        let daa=head.daa_score;
        let (unassigned,assigned)=view.state.winner_work_material_totals(daa).map_err(error)?;
        let limit=node.params.palw_winner_material_stock_at(daa).zip(node.params.palw_winner_court_clock)
            .map(|(v,c)|v.min(c.network_stock_bytes));
        let mut concurrent=Value::Null;
        let minimum=concurrent_minimum(&self.minima).ok_or_else(||error("finite series aggregate stock or verification demand overflows"))?;
        if !self.minima.is_empty() && let (Some(limit),Some(cap))=(limit,node.params.palw_winner_service_capacity_at(daa)) {
            let stock=view.state.check_winner_material_stock(daa,std::iter::once(minimum.stock),Some(limit)).err();
            let service=view.state.check_shared_winner_service_vector(daa,daa,minimum.service,cap).err();
            for why in [stock,service].into_iter().flatten() {
                if !resource_refusal(why) && !matches!(why,"GC2 occupies the shared Court marker window"|"historical winner still holds unquantified Court service") {
                    return Err(error(why));
                }
            }
            concurrent=concurrent_report(self.minima.len(),minimum,stock,service);
        }
        let cut=Snapshot{parent:view.parent,parent_daa:view.parent_daa,state_root:view.state_root,daa,stock_limit:limit,unassigned,assigned};
        Ok(self.finish_report(cut,minimum,concurrent))
    }

    fn finish_report(self,cut:Snapshot,minimum:Demand,concurrent:Value)->Value {
        let s=status(self.refusal.is_some(),self.exact,self.jobs.len());
        json!({"profile":"ordinary-paid","stateParent":cut.parent,"stateParentDaa":cut.parent_daa,"stateRoot":cut.state_root,
            "evaluatedAtDaa":cut.daa,"status":s,"fullSeriesAdmissionProven":s=="exact-prospective-set-fits",
            "fixedInputBoundsComplete":!self.jobs.is_empty() && self.bounded==self.jobs.len(),"exactJobs":self.exact,"unresolvedJobs":self.jobs.len()-self.exact,
            "requestedBytes":if self.minima.is_empty(){None}else{Some(minimum.stock)},"limitBytes":cut.stock_limit,
            "unassignedBytes":cut.unassigned.to_string(),"assignedBytes":cut.assigned.to_string(),"concurrentLowerBound":concurrent,
            "currentNativeAdmissionStillRequired":true,"runtimeRecheck":"ordinary-exec-registration-before-signing",
            "refusal":self.refusal,"jobs":self.jobs,"reservationsCreated":0,"signatures":0})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordinary_two_job_emitter_is_read_by_the_lifecycle_preflight() {
        use std::{process::{Command,Stdio},io::Write};
        let parent=Hash64::from_u64_word(1);let root=Hash64::from_u64_word(2);
        let mut review=Review::new();
        let limit=ServiceVector{compute_mass:100,transient_mass:200,verification_units:300};
        for stock in [23,24] {
            review.record(Demand{stock,service:ServiceVector{compute_mass:10,transient_mass:20,verification_units:30}},
                Room{stock_limit:Some(100),unassigned:2,assigned:1,service:limit},"awaiting-selected-PREPARED",None,50,None);
        }
        let minimum=concurrent_minimum(&review.minima).unwrap();
        let simultaneous=concurrent_report(review.minima.len(),minimum,None,None);
        let capacity=review.finish_report(Snapshot{parent,parent_daa:49,state_root:root,daa:50,stock_limit:Some(100),unassigned:2,assigned:1},minimum,simultaneous);
        let body=json!({"checkpoint":{"parent":parent,"parentStateRoot":root},"capacity":capacity});
        let mut child=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),
            "/../../../scripts/drills/tests/test_testnet12_lifecycle_preflight.py")).arg("--native-ordinary-boundary")
            .stdin(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(&serde_json::to_vec(&body).unwrap()).unwrap();
        assert!(child.wait().unwrap().success());
    }
    #[test]
    fn concurrent_minimum_adds_stock_and_verification_but_only_overlapping_mass_peaks() {
        let first=Demand{stock:10,service:ServiceVector{compute_mass:7,transient_mass:4,verification_units:11}};
        let next=Demand{stock:12,service:ServiceVector{compute_mass:3,transient_mass:6,verification_units:15}};
        let joined=concurrent_minimum(&[first,next]).unwrap();
        assert_eq!((joined.stock,joined.service),(22,ServiceVector{compute_mass:7,transient_mass:6,verification_units:26}));
        assert!(concurrent_minimum(&[first,Demand{stock:u64::MAX,..next}]).is_none());
        assert!(concurrent_minimum(&[first,Demand{service:ServiceVector{verification_units:u64::MAX,..next.service},..next}]).is_none());
    }
    #[test]
    fn series_read_discards_withdrawn_or_repriced_same_daa_candidate() {
        let parent = Hash64::from_u64_word(1);
        let quote = json!({"status":"native-unsigned-admission-quote","point":parent,"candidateBlue":10,"candidateDaa":9,
            "candidateObservation":{"blueScore":10,"daa":9,"stateRoot":parent,"sink":parent,"parents":[parent]},
            "courtBucketAtParent":{"block":parent,"evaluatedAtDaa":9,"newReservedStockBytes":7},
            "workMaterialAtParent":{"block":parent,"daa":8,"evaluatedAtDaa":9},
            "fundingAtParent":{"block":parent,"evaluatedAtDaa":9,"rewardSompi":10}});
        assert!(binds_stock(&quote,parent,8,9,7));
        assert!(!binds_stock(&quote,parent,7,9,7));
        assert!(!binds_stock(&quote,parent,8,9,6));
        let mut different = quote.clone();
        different["courtBucketAtParent"]["block"] = json!(Hash64::from_u64_word(2));
        assert!(!binds_stock(&different,parent,8,9,7));
        let jobs = [json!({"registrationQuote":quote})];
        let capacity = json!({"candidateBlue":10,"candidateDaa":9,
            "jobs":[{"job":0,"status":"exact-current-native-demand","quote":quote}]});
        check_reopened_quotes(&jobs,&capacity).unwrap();
        let mut changed = capacity.clone();
        changed["jobs"][0]["quote"]["fundingAtParent"]["rewardSompi"] = json!(9);
        assert!(check_reopened_quotes(&jobs,&changed).is_err());
        assert!(check_reopened_quotes(&jobs,&json!({"status":"registration-template-changed"})).is_err());
        assert!(check_reopened_quotes(&jobs,&json!({"status":"exact-prospective-set-fits","jobs":[]})).is_err());
        let mut stripped = jobs.clone();
        stripped[0]["registrationQuote"].as_object_mut().unwrap().remove("candidateObservation");
        changed["jobs"][0]["quote"] = stripped[0]["registrationQuote"].clone();
        assert!(check_reopened_quotes(&stripped,&changed).is_err());
        check_reopened_quotes(&jobs,&capacity).unwrap();
    }

    #[test]
    fn unresolved_or_sequential_candidates_never_prove_series_admission() {
        assert_eq!(status(false,0,2),"future-demands-pending");
        assert_eq!(status(false,1,2),"future-demands-pending");
        assert_eq!(status(false,2,2),"future-demands-pending");
        assert_eq!(status(true,1,1),"prospective-set-refused");
        assert_eq!(status(false,1,1),"exact-prospective-set-fits");
    }
}
