//! Admission guard for a finite ordinary miner series. Native workers keep
//! owning ROLE/PANEL/GC2 publication; this module never signs, funds or mines.
use super::{error, signing_journal, SignedStage, MinerInputs};
use crate::{CliError, CliResult, wallet};
use kaspa_consensus_core::{
    Hash64, palw_model_market_v1::moe2::{award_reference::Moe2AwardReference, settlement::Moe2ExecSlot},
    palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    palw_state_v2::{PalwChainStateV2, gc2_dealer_funding::FundingPolicy, moe3_award::DeferredCustodyPhase,
        gc2_dealer_lifecycle::{plan2::EVENT_VERSION, selected_history::conditional_status}},
    palw_tb1::exec_registration::ExecRegistration,
    tx::{Transaction, TransactionOutpoint},
};
use misaka_cli::paid_hex64::{Funding, read};
use kaspa_rpc_core::api::rpc::RpcApi;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::{Path, PathBuf}, sync::Arc};

const MAX_RECORD: usize = 2 << 20;

#[path = "follow_on_guard.rs"]
mod guard;
pub(super) use guard::response_hold;
#[path = "follow_on_limits.rs"]
mod limits;
#[path = "follow_on_capacity.rs"]
mod capacity;
pub(super) use capacity::{CapacityJob, SeriesCapacity};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Goal {
    /// The exact retained ordinary Original, never an independently supplied Work ID.
    pub original: PathBuf,
    pub claim: Hash64,
    /// Local observation/admission limit; it does not change any signed deadline.
    pub until_daa: u64,
    /// Optional local completion requirement. It never grants or backfills credit.
    #[serde(default)]
    pub require_exec_credit: bool,
    /// Optional tighter local caps. Existing exact input grants remain mandatory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub funding_limits_sompi: Option<Vec<u64>>,
    /// Version 1 authorizes overlap of selected, still unconfirmed follow-on
    /// Originals. An old manifest never acquires additional spending authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline_version: Option<u8>,
}

impl Goal {
    pub(super) fn funding_total(&self, jobs: usize) -> Result<Option<u64>, CliError> {
        if let Some(version) = self.pipeline_version {
            if version != 1 || self.funding_limits_sompi.is_none() {
                return Err(error("independent job pipeline requires version 1 and explicit funding limits per job"));
            }
        }
        limits::total(self.funding_limits_sompi.as_deref(), jobs).map_err(error)
    }
}

/// Public authorizations and normal command inputs. Private key paths inside
/// these records are references only and are never traversed by this reader.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RoleInputs {
    pub owner_grant: PathBuf,
    pub panel_specs: Vec<PathBuf>,
    pub plan_draft: PathBuf,
    pub policy: PathBuf,
    pub service_funding: Vec<PathBuf>,
    pub plan_funding: PathBuf,
    pub deal_funding: PathBuf,
    pub plan_packet: PathBuf,
    pub deal_packet: PathBuf,
    pub ordinary_c1_funding: PathBuf,
    pub dealer_bonds: [TransactionOutpoint; 4],
}

impl RoleInputs {
    pub(super) fn validate(&self) -> CliResult {
        if self.panel_specs.is_empty() || self.panel_specs.len() > 64
            || self.service_funding.is_empty() || self.service_funding.len() > 64
            || self.dealer_bonds.iter().collect::<HashSet<_>>().len() != 4 {
            return Err(error("follow-on needs bounded Panel/service inputs and four distinct dealer Bonds"));
        }
        Ok(())
    }

    pub(super) fn funding_files(&self, base: &Path) -> Vec<PathBuf> {
        let mut files = vec![base.join(&self.plan_funding), base.join(&self.deal_funding),
            base.join(&self.ordinary_c1_funding)];
        files.extend(self.service_funding.iter().map(|path| base.join(path)));
        files
    }

    fn records(&self, base: &Path) -> Vec<(String, PathBuf)> {
        let mut files = vec![("ownerGrant".into(),base.join(&self.owner_grant)),
            ("planDraft".into(),base.join(&self.plan_draft)), ("fundingPolicy".into(),base.join(&self.policy)),
            ("planFunding".into(),base.join(&self.plan_funding)), ("dealFunding".into(),base.join(&self.deal_funding)),
            ("planPacket".into(),base.join(&self.plan_packet)), ("dealPacket".into(),base.join(&self.deal_packet)),
            ("ordinaryC1Funding".into(),base.join(&self.ordinary_c1_funding))];
        files.extend(self.panel_specs.iter().enumerate().map(|(i,p)|(format!("panelSpec{i}"),base.join(p))));
        files.extend(self.service_funding.iter().enumerate().map(|(i,p)|(format!("serviceFunding{i}"),base.join(p))));
        files
    }
}

pub(super) fn sha(bytes: &[u8]) -> String { faster_hex::hex_string(&Sha256::digest(bytes)) }

fn optional_record(path: &Path) -> Result<Option<Vec<u8>>,CliError> {
    match path.try_exists().map_err(error)? {
        false => Ok(None),
        true => read(path,MAX_RECORD).map(Some).map_err(error),
    }
}

fn public_fee(path: &Path) -> Result<Option<Funding>,CliError> {
    optional_record(path)?.map(|raw| serde_json::from_slice(&raw).map_err(error)).transpose()
}

pub(super) fn fee_description(purpose: &str, fee: &Funding) -> Value {
    json!({"purpose":purpose,"outpoint":fee.point,"inputSompi":fee.output.value,
        "scriptPublicKey":fee.output.script_public_key,"acceptingDaa":fee.accepting_daa,
        "maximumFeeSompi":fee.approved_fee_cap(),"coinSelection":"exact-authorized-input"})
}

/// Parse only already validated public request fields. This deliberately does
/// not recurse through paths: a payer/owner/signer seed must never be read.
pub(super) fn public_fees(inputs: &MinerInputs) -> Result<Vec<(String,Funding)>,CliError> {
    authorized_fees(&inputs.intent, &inputs.miner, inputs.signers.as_deref())
}

pub(super) fn authorized_fees(
    intent: &misaka_cli::paid_registration::RegistrationIntent,
    miner: &misaka_cli::paid_hex64::MinerAuthorization,
    signers: Option<&[super::panel_directions::Signer]>,
) -> Result<Vec<(String,Funding)>,CliError> {
    let mut fees:Vec<_> = intent.fee_authorizations().into_iter().enumerate()
        .map(|(i,f)|(format!("registration-{i}"),f.clone())).collect();
    let miner = miner.public_funding().map_err(error)?;
    for (i, fee) in miner.carriers.iter().enumerate() {
        fees.push((format!("miner-{i}"), fee.clone()));
    }
    if let Some(publication) = miner.publication {
        fees.push(("supplier-publication".into(), publication.clone()));
    }
    for (i, signer) in signers.into_iter().flatten().enumerate() {
        fees.push((format!("panel-direction-{i}"), signer.read_funding()?.0));
    }
    Ok(fees)
}

pub(super) fn supplier_response_inputs(inputs:&MinerInputs)->Result<Vec<TransactionOutpoint>,CliError> {
    Ok(inputs.miner.public_funding().map_err(error)?.replies.map(Vec::from).unwrap_or_default())
}

pub(super) fn check_unique_fees<'a>(fees: impl IntoIterator<Item=&'a Funding>, spent: &mut HashSet<TransactionOutpoint>) -> CliResult {
    reserve_public_inputs(fees, [], spent)
}

/// Validate exactly the public grant inventory used by the unsigned series
/// report. Include supplier replies even though those have no payer fee row.
pub(super) fn reserve_public_inputs<'a>(
    fees: impl IntoIterator<Item=&'a Funding>, replies: impl IntoIterator<Item=TransactionOutpoint>,
    spent: &mut HashSet<TransactionOutpoint>,
) -> CliResult {
    super::admission::stage_inputs(spent, fees.into_iter().map(|fee| {
        (fee.point, fee.output.value, fee.approved_fee_cap())
    }), replies).map_err(error)
}

/// Re-read only named public fee records. Future records may be absent, but
/// every input that is present belongs to exactly one job and one purpose.
pub(super) struct SeriesFunding {
    fixed: HashSet<TransactionOutpoint>,
    role_files: Vec<(usize, PathBuf)>,
    collateral: HashSet<TransactionOutpoint>,
    originals: Vec<PathBuf>,
}

fn check_pipeline_peer(index: usize, other: usize, version: Option<u8>) -> bool {
    other < index || (other > index && version == Some(1))
}

impl SeriesFunding {
    pub(super) fn new(fixed: HashSet<TransactionOutpoint>, role_files: Vec<(usize, PathBuf)>,
        collateral: HashSet<TransactionOutpoint>, originals: Vec<PathBuf>) -> Arc<Self> {
        Arc::new(Self { fixed, role_files, collateral, originals })
    }

    pub(super) fn check(&self) -> CliResult {
        self.inventory().map(|_| ())
    }

    fn inventory(&self) -> Result<HashSet<TransactionOutpoint>,CliError> {
        let mut spent = self.fixed.clone();
        for (job, path) in &self.role_files {
            let Some(fee) = public_fee(path)? else { continue };
            if !spent.insert(fee.point) {
                return Err(error(format!(
                    "finite series job {job} reuses input {}:{} from another job or purpose in public funding record {}",
                    fee.point.transaction_id, fee.point.index, path.display(),
                )));
            }
        }
        if !spent.is_disjoint(&self.collateral) {
            return Err(error("follow-on funds overlap producer, supplier or dealer collateral"));
        }
        Ok(spent)
    }

    pub(super) fn independent(&self, state:&PalwChainStateV2, claim:Hash64) -> Result<HashSet<TransactionOutpoint>, CliError> {
        let custody = state.moe3_deferred_custody_view(claim).map_err(error)?
            .ok_or_else(|| error("follow-on custody is not selected"))?;
        let spent = self.inventory()?;
        if spent.contains(&custody.original_funding)
            || custody.remainder.is_some_and(|(point,_)| spent.contains(&point))
            || spent.iter().any(|p| state.bond(&kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(*p)).is_some()) {
            return Err(error("follow-on needs independent inputs outside award custody and registered bonds"));
        }
        Ok(spent)
    }

    // Never promote a retained packet to Work or use it to release custody.
    // Only the selected branch can charge the prior job to the native ledger.
    async fn pipeline(&self, index: usize, target: &Target, node: &wallet::NodeView,
        state: &PalwChainStateV2) -> Result<Pipeline, CliError> {
        let mut pipeline = Pipeline::default();
        let spent = self.independent(state, target.goal.claim)?;
        pipeline.record(&target.reference)?;
        // A paused earlier model may resume after another independent job.
        // Include every other retained Original in the custody and pipeline
        // checks, even across a restart with a non-prefix set of results.
        for (_, path) in self.originals.iter().enumerate()
            .filter(|(other, _)| check_pipeline_peer(index, *other, target.goal.pipeline_version)) {
            let Some(stage) = signing_journal::read::<SignedStage>(path,64<<20)? else { continue };
            if stage.genesis != target.genesis {return Err(error("prior follow-on Original belongs to a different genesis"));}
            let group = stage.transactions.into_iter().map(Transaction::try_from).collect::<Result<Vec<_>,_>>().map_err(error)?;
            let job = Moe2AwardReference::from_transactions(&group).map_err(|why|error(why.reason()))?;
            if let Some(custody) = state.moe3_deferred_custody_view(job.claim).map_err(error)? {
                if spent.contains(&custody.original_funding)
                    || custody.remainder.is_some_and(|(point,_)| spent.contains(&point)) {
                    return Err(error("series funding overlaps an earlier job's deferred award custody"));
                }
            }
            let resolved = state.moe3_follow_on_resolved(job.claim).map_err(error)?;
            let selected = state.qf1_original_receipt(job.claim);
            let booked = state.winner_work_material_bytes(job.reservation);
            let intake = if selected.is_some() {
                PriorIntake::Selected
            } else if target.goal.pipeline_version == Some(1) && closed_empty_intake(node, state, &job).await? {
                PriorIntake::ClosedEmpty
            } else {
                PriorIntake::Missing
            };
            if let Some(reason) = pipeline.hold(&job, target.goal.pipeline_version, resolved, intake, booked)? {
                pipeline.wait = Some((job.claim,reason));
                break;
            }
            // Resolution is a fact about the selected Claim. It is never
            // proof that the local packet belongs to this branch or slot.
            if intake == PriorIntake::Selected {
                let (block,_) = selected.ok_or_else(||error("missing selected pipeline Original"))?;
                let body = super::qf1_source_body(node,state,block).await?;
                if !selected_original(&body.transactions, &group, job) {
                    return Err(error("prior pipeline Original differs from selected signed bytes"));
                }
            }
        }
        Ok(pipeline)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PriorIntake {
    Missing,
    Selected,
    ClosedEmpty,
}

/// An expired local packet cannot establish absence on a new branch.
/// Check the committed parent itself. The uncommitted tip could still
/// contain the last legal Original if only its own clock closed the window.
async fn closed_empty_intake(
    node: &wallet::NodeView, state: &PalwChainStateV2, job: &Moe2AwardReference,
) -> Result<bool, CliError> {
    use kaspa_consensus_core::palw_tb1::exec_close_carrier::ExecCloseCarrier;
    let Some(parent) = state.last_point() else { return Ok(false) };
    if state.qf1_original_receipt(job.claim).is_some()
        || state.qf1_panel_intake(job.close, parent.block).is_none()
        || state.qf1_original_for_slot(job.close, job.slot).map_err(error)?.is_some()
    {
        return Ok(false);
    }
    let (receipt, _) = state.read_certified_exec(parent.block, job.close).map_err(error)?;
    let Some(rounds) = state.tb1_prepared_mining_pair(receipt.preparation, parent.block).map_err(error)? else {
        return Ok(false);
    };
    let close = super::qf1_source_body(node, state, job.close).await?;
    let (_, registration, _) = ExecCloseCarrier::read_accepted_registration(&close, &receipt, job.slot)
        .map_err(|why| error(format!("invalid prior EXEC registration: {why:?}")))?;
    let slot = Moe2ExecSlot {
        registration: registration.key, slot: job.slot, close: job.close, close_daa: close.header.daa_score,
        quote: registration.quote.ok_or_else(|| error("prior EXEC has no signed quote"))?,
    };
    if slot.reservation_key() != job.reservation {
        return Err(error("prior Original does not name its selected EXEC reservation"));
    }
    Ok(registration.ticket_qualified_panel && super::IntakeEnd::selected(
        parent.blue_score, parent.daa_score, rounds.panel().close_blue_score,
        registration.post_final.map(|terms| terms.last_final_daa),
    ).is_some())
}

fn selected_original(body: &[Transaction], group: &[Transaction], job: Moe2AwardReference) -> bool {
    group.iter().filter(|tx|tx.payload.starts_with(kaspa_consensus_core::palw_tb1::qf1_original_carrier::TAG)).count()==1
        && Moe2AwardReference::from_transactions(body).ok()==Some(job)
        && super::contains_signed_group(body,group)
}

#[derive(Default)]
struct Pipeline {
    claims: HashSet<Hash64>,
    reservations: HashSet<Hash64>,
    slots: HashSet<(Hash64, u64)>,
    pending: Vec<Hash64>,
    wait: Option<(Hash64, &'static str)>,
}

impl Pipeline {
    fn record(&mut self, job:&Moe2AwardReference) -> CliResult {
        let slot=(job.close,job.slot);
        if self.claims.contains(&job.claim) || self.reservations.contains(&job.reservation) || self.slots.contains(&slot) {
            return Err(error("repeated Claim, EXEC slot or reservation in follow-on series"));
        }
        self.claims.insert(job.claim);
        self.reservations.insert(job.reservation);
        self.slots.insert(slot);
        Ok(())
    }

    fn hold(&mut self, job: &Moe2AwardReference, version: Option<u8>, resolved: bool,
        intake: PriorIntake, booked: Option<u64>) -> Result<Option<&'static str>,CliError> {
        self.record(job)?;
        if intake == PriorIntake::ClosedEmpty && version == Some(1) && !resolved { return Ok(None); }
        if intake != PriorIntake::Selected { return Ok(Some("selected-original-reconciliation")); }
        if resolved { return Ok(None); }
        if version != Some(1) { return Ok(Some("selected certification or terminal failure")); }
        if booked.unwrap_or_default() == 0 { return Ok(Some("selected-work-material-reservation")); }
        self.pending.push(job.claim);
        Ok(None)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AssignmentPin { genesis:Hash64, pub(super) assignment:Hash64, pub(super) authority:Hash64 }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TargetPin { claim:Hash64, original:Hash64, award:Hash64, source:Hash64,
    reservation:Hash64, award_work:Hash64, work:Hash64, profile:Hash64 }

pub(super) struct Target {
    goal:Goal,
    genesis:Hash64,
    group:Vec<Transaction>,
    reference:Moe2AwardReference,
    original_sha256:String,
    root:PathBuf,
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Decision { Admit, Wait, Stop }

pub(super) enum SignReview {
    Admit(capacity::DeferredPeers),
    Wait,
    Stop,
}

pub(super) struct Observation { pub decision:Decision, pub complete:bool, pub terminal:bool, pub report:Value }

impl Observation {
    fn released(mut report: Value, reservation: Hash64, expires_at: u64, released: u64) -> Self {
        report["status"] = json!("target-unawarded-reservation-released");
        report["terminal"] = json!(true);
        report["reservation"] = json!(reservation);
        report["expiresAt"] = json!(expires_at);
        report["releasedSompi"] = json!(released);
        Self { decision: Decision::Stop, complete: false, terminal: true, report }
    }
}

// A reorg can detach a perfectly valid authorization. Keep the old
// binding intact and allow observation, but never sign against its replacement.
fn pinned_target(saved: &TargetPin, selected: &TargetPin) -> Result<bool,CliError> {
    if (saved.claim,saved.reservation,saved.work,saved.profile)!=(selected.claim,selected.reservation,selected.work,selected.profile) {
        return Err(error("follow-on authorization differs from the retained Claim, reservation, Work or contract"));
    }
    Ok(saved==selected)
}

impl Target {
    pub(super) fn load(base:&Path,root:&Path,genesis:Hash64,goal:&Goal)->Result<Arc<Self>,CliError> {
        let raw=read(&base.join(&goal.original),64<<20).map_err(error)?;
        let stage:SignedStage=serde_json::from_slice(&raw).map_err(error)?;
        let group=stage.transactions.into_iter().map(Transaction::try_from).collect::<Result<Vec<_>,_>>().map_err(error)?;
        let reference=Moe2AwardReference::from_transactions(&group).map_err(|e|error(e.reason()))?;
        if stage.genesis!=genesis || reference.claim!=goal.claim || goal.until_daa==0
            || group.iter().filter(|tx|tx.payload.starts_with(kaspa_consensus_core::palw_tb1::qf1_original_carrier::TAG)).count()!=1 {
            return Err(error("follow-on target differs from its one retained Original or bounded genesis/Claim"));
        }
        Ok(Arc::new(Self{goal:goal.clone(),genesis,group,reference,original_sha256:sha(&raw),root:root.into()}))
    }

    pub(super) fn original_unchanged(&self, base: &Path) -> bool {
        read(&base.join(&self.goal.original), 64 << 20).is_ok_and(|bytes| sha(&bytes) == self.original_sha256)
    }

    pub(super) fn identity(&self)->Value {
        json!({"genesis":self.genesis,"claim":self.goal.claim,"originalSha256":self.original_sha256,
            "untilDaa":self.goal.until_daa,"requireExecCredit":self.goal.require_exec_credit})
    }

    pub(super) async fn observe(&self,node:&wallet::NodeView,view:&PalwStateCarriageVerifiedV1,persist_tip:Option<Hash64>)->Result<Observation,CliError> {
        let state=&view.state;
        if node.params.genesis.hash!=self.genesis {return Err(error("follow-on selected genesis differs"));}
        let mut report=json!({"claim":self.goal.claim,"stateParent":view.parent,"stateParentDaa":view.parent_daa,
            "innerStateRoot":view.state_root,"untilDaa":self.goal.until_daa,"nativeMaturityCommitted":false,
            "nativeCreditIssued":false,"complete":false,"signatures":0});
        let mut pending=|status:&str| { report["status"]=json!(status);
            Observation{decision:if view.parent_daa>=self.goal.until_daa {Decision::Stop}else{Decision::Wait},
                complete:false,terminal:false,report:report.clone()} };
        let job=&self.reference;
        let Some((original,_))=state.qf1_original_receipt(job.claim) else {return Ok(pending("target-original-not-selected"))};
        let body=super::qf1_source_body(node,state,original).await?;
        if !selected_original(&body.transactions,&self.group,*job) {return Err(error("follow-on selected Original differs from retained target bytes"));}
        let close=super::qf1_source_body(node,state,job.close).await?;
        use kaspa_consensus_core::{palw_tb1::qf1_original_carrier::authenticate_certified_original,
            palw_model_market_v1::moe2::award_reference::Moe2AwardSource};
        let source=Moe2AwardSource::from_transactions(body.transactions.iter()).map_err(|e|error(e.reason()))?;
        let chain=kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(node.params.net.to_string().as_bytes(),Some(self.genesis));
        let (carrier,registration,_,_)=authenticate_certified_original(&chain.as_bytes(),state,source,&close,&body).map_err(error)?;
        let annex=carrier.gc2.as_ref().ok_or_else(||error("finite confirmation target requires its native GC2 Original"))?;
        let terms=registration.gc2_terms.ok_or_else(||error("target registration omits its GC2 contract"))?;
        if let Some((expires_at, released)) = super::selected_award::selected_release(view, job)? {
            return Ok(Observation::released(report, job.reservation, expires_at, released));
        }
        let Some(marker)=state.qf1_final_attempt_owner_for(*job).map_err(error)? else {return Ok(pending("awaiting-target-final"))};
        let finalized=state.fow1_public_final_receipt(&marker.as_bytes()).filter(|r|r.claim==job.claim)
            .ok_or_else(||error("target Final does not belong to the original Claim"))?;
        let Some(award)=state.moe3_award_receipt(job.claim) else {return Ok(pending("awaiting-target-award"))};
        super::selected_award::verify_receipt(state,job,&finalized,&award)?;
        let pin=TargetPin{claim:job.claim,original,award:award.block,source:award.source,reservation:award.reservation,
            award_work:award.work,work:annex.binding.work_key,profile:terms.protocol_profile};
        let pin_path=self.root.join(".follow-on-target.json");
        let saved=signing_journal::read::<TargetPin>(&pin_path,4096)?;
        if let Some(retained)=&saved && !pinned_target(retained,&pin)? {
            let mut observed=pending("target-award-not-on-retained-branch");
            observed.report["retainedTarget"]=json!(retained);
            observed.report["selectedTarget"]=json!(pin);
            observed.report["resumeCondition"]=json!("await-retained-award-or-independent-authorization");
            return Ok(observed);
        }
        let own=state.gc2_selected_certification_receipt(pin.work).map_err(error)?;
        if own.as_ref().is_some_and(|c|(c.original,c.attempt,c.execution_anchor)!=(job.claim,annex.binding.attempt,job.close)) {
            return Err(error("target certification belongs to another Original, attempt or EXEC"));
        }
        let custody=state.moe3_deferred_custody_view(job.claim).map_err(error)?
            .ok_or_else(||error("GC2 target award has no native deferred custody"))?;
        if (custody.award,custody.source)!=(pin.award,pin.source) {return Err(error("target custody changed original Award/source"));}
        let maturity=custody.maturity;
        let credit=state.exec_credit_state(award.work,view.parent_daa);
        let phase=custody.phase;
        let terminal=matches!(phase,DeferredCustodyPhase::MarketExpiredV2|DeferredCustodyPhase::MarketRetainedV1|DeferredCustodyPhase::WorkerForfeited);
        let complete=phase==DeferredCustodyPhase::MarketFilled && maturity.is_some() && (!self.goal.require_exec_credit || credit.is_some());
        let native=state.moe3_deferred_award_status(job.claim).map_err(error)?
            .ok_or_else(||error("target maturity has no native status"))?;
        let (decision, resume)=recovery_decision(&native,pin.profile,pin.award,own.is_some(),maturity.is_some(),
            terminal,view.parent_daa>=self.goal.until_daa);
        report["selectedEconomics"]=super::selected_award::selected_economics(state,job,&award,view.parent_daa)?;
        report["resumeCondition"]=json!(resume);
        report["originalQuoteDeadline"]=json!(custody.original_quote_deadline);
        report["originalFunding"]=json!(custody.original_funding);
        report["retainedCustody"]=json!(custody.remainder);
        report["status"]=json!(phase.as_str()); report["target"]=serde_json::to_value(&pin).map_err(error)?;
        report["ownCertificate"]=json!(own.map(|c|c.certificate)); report["nativeMaturityCommitted"]=json!(maturity.is_some());
        report["maturityBlock"]=json!(maturity.map(|p|p.block)); report["maturityDaa"]=json!(maturity.map(|p|p.daa));
        report["nativeCreditIssued"]=json!(credit.is_some()); report["execCreditState"]=json!(credit.as_ref().map(|s|format!("{s:?}")));
        let schedule=maturity.map(|at|node.params.palw_exec_schedule.as_ref().is_some_and(|p|at.daa>=p.activation_daa && p.credit_lifetime_daa>0));
        report["requireExecCredit"]=json!(self.goal.require_exec_credit);report["scheduleActiveAtFirstMaturity"]=json!(schedule);
        report["creditObservation"]=json!(if credit.is_some(){"native-issued-receipt"}
            else if schedule==Some(false){"original-schedule-inactive-no-backfill"}
            else{"no-native-receipt; historical first-maturity eligibility is not inferred from current state"});
        report["confirmation"]=json!(native); report["complete"]=json!(complete); report["terminal"]=json!(terminal);
        report["marketTerminalBlock"]=json!(custody.market_terminal.map(|p|p.block));
        report["marketTerminalDaa"]=json!(custody.market_terminal.map(|p|p.daa));
        report["awardAllocation"]=misaka_palw_sdk::moe3_position::holdings::award_allocation(
            state, job.claim, award.model, award.miner,
        ).map_err(error)?;
        report["marketReserveDebit"]=json!(custody.market_reserve.map(|debit|json!({
            "block":debit.point.block,"daa":debit.point.daa,"input":debit.input,
            "inputSompi":debit.input_amount,"inputUtxoDaa":debit.input_utxo_daa,
            "debitSompi":debit.debit,"remainder":debit.remainder})));
        if phase==DeferredCustodyPhase::MarketFilled {
            let recipient=state.moe3_award_position_destination(job.claim).map_err(error)?;
            let (owner,bond)=super::selected_award::position_account(recipient,finalized.payout,award.miner);
            let position=state.moe3_position_view(award.model,owner,owner,bond).map_err(error)?;
            if position.root!=view.state_root || award.market_terminal!=custody.market_terminal.map(|p|p.block) {
                return Err(error("target POSITION or market terminal differs from the native settlement"));
            }
            report["position"]=json!({"owner":owner,"positionRecipient":recipient,
                "positionDestination":report["awardAllocation"]["positionDestination"],"ownerAtoms":position.balance.to_string(),"issuedAtoms":position.market.issued.to_string(),
                "inventoryAtoms":position.market.inventory.to_string(),"holderAtoms":position.market.holders.to_string(),
                "retiredAtoms":position.market.retired.to_string(),"reserveSompi":position.market.real_cash.to_string(),
                "effectiveReserveSompi":position.market.effective_reserve().map_err(|e|error(format!("{e:?}")))?.to_string()});
        }
        // Do not create an immutable pin until the full selected receipt and
        // the locally authorized group have both been reconciled.
        if saved.is_none() && let Some(tip)=persist_tip {
            if super::worker_sink(node).await?!=tip {
                return Ok(Observation {decision: Decision::Wait, complete:false, terminal:false,
                    report:json!({"claim":job.claim,"status":"target-publication-changed","complete":false,
                        "newSignatureAllowed":false,"resumeCondition":"refresh-selected-parent"})});
            }
            signing_journal::retain(&pin_path,&pin,4096)?;
        }
        Ok(Observation{decision,complete,terminal,report})
    }

    pub(super) async fn finish(&self,ctx:&crate::node::Ctx,checkpoint:Option<super::PaidCheckpointPin>)->CliResult {
        let node=wallet::connect(ctx).await?;
        super::check_paid_profile(&node).await?;
        let anchor=match checkpoint {Some(pin)=>Some(pin.open(&node).await?),None=>None};
        let mut prior=None;
        loop {
            let tip=super::worker_sink(&node).await?;
            if prior==Some(tip) {tokio::time::sleep(std::time::Duration::from_millis(500)).await;continue;}
            let (view,_)=super::selected_carriage(&node,tip).await?;
            let mut observed=self.observe(&node,&view,Some(tip)).await?;
            if observed.decision==Decision::Admit {
                // No remaining authorizations. Show only this selected sweep,
                // without treating an unobserved Original as a shortfall.
                observed.report["selectedSweepEstimate"]=json!(view.state.moe3_follow_on_estimate(self.goal.claim,&[]).map_err(error)?);
                observed.report["resumeCondition"]=json!("await-selected-confirmations-no-fresh-authorizations");
            }
            if let Some(anchor)=anchor {anchor.check(&node).await?;}
            if super::worker_sink(&node).await?!=tip {continue;}
            prior=Some(tip);println!("{}",json!({"outcome":"follow_on_observation","target":observed.report,
                "freshJobsRemaining":0,"nextAction":"ordinary-role-services"}));
            if observed.complete {return Ok(());}
            if observed.terminal || view.parent_daa>=self.goal.until_daa {
                return Err(error("finite authorizations ended without the exact target's requested native maturity/credit and filled settlement; retained duties remain resumable"));
            }
        }
    }
}

fn same_target_receipt(current:&Value, report:&Value, head:Hash64)->bool {
    let target=&report["target"];
    let receipt=&current["receipt"];
    let permit=&receipt["consumedExecSlot"];
    let source=&report["selectedEconomics"]["fundingOutput"];
    let funding=&current["fundingOutput"];
    let custody=&current["deferredCustody"];
    custody["phase"]=="locked" && custody["claim"]==target["claim"] && custody["awardBlock"]==target["award"]
        && custody["sourceBlock"]==target["source"] && custody["originalFunding"]==*source
        && current["currentCustodyOutput"]==*source
        && receipt["block"]==target["award"] && receipt["source"]==target["source"]
        && receipt["work"]==target["award_work"] && receipt["workConsumed"]==true
        && receipt["reservation"]==target["reservation"] && permit["reservation"]==target["reservation"]
        && permit["claim"]==target["claim"] && permit["liabilityUntilDaa"]==report["selectedEconomics"]["liabilityUntilDaa"]
        && source.is_object() && source["transactionId"]==funding["transactionId"] && source["index"]==funding["index"]
        && source["sompi"]==funding["outputSompi"] && report["selectedEconomics"]["sourceDaa"]==funding["sourceDaa"]
        && current["deferredAward"]["gc2Confirmation"]["selectedPoint"]==json!(head)
}

fn recovery_decision(native:&Value, profile:Hash64, award:Hash64, certified:bool, matured:bool,
    terminal:bool, limit:bool) -> (Decision,&'static str) {
    if terminal {return (Decision::Stop,"original-contract-terminal");}
    if matured {return (Decision::Stop,"native-settlement-only");}
    if limit {return (Decision::Stop,"owner-limit-reached");}
    let gc2=&native["gc2Confirmation"];
    if !gc2.is_object() {return (Decision::Wait,"original-contract-or-versioned-migration-required");}
    if gc2["profileFault"]!=false {return (Decision::Wait,"resolve-profile-fault");}
    if !certified || gc2["ownCertificate"].is_null() {return (Decision::Wait,"await-original-certification");}
    if native["courtReady"]!=true {return (Decision::Wait,"resolve-court-and-material-obligations");}
    let scan=&native["confirmationSearch"];
    if native["economicPendingReason"]!="gc2-awaiting-selected-confirmation"
        || native["maturityCommitted"]!=false || native["custody"]!="locked"
        || scan["passFinished"]!=true || !scan["afterWork"].is_null() || scan["protocolProfile"]!=json!(profile) || scan["award"]!=json!(award) {
        return (Decision::Wait,"resume-bounded-selected-history-search");
    }
    (Decision::Admit,"recheck-independent-funding-and-service-capacity")
}

// Keep the raw grant digests outside the existing on-disk input binding.
// Reloaded quote/capacity readers must retain the series reservation too.
fn panel_pins(inputs: &MinerInputs) -> Result<Vec<Hash64>, CliError> {
    inputs.signers.iter().flatten().map(|signer| {
        signer.funding_pin().ok_or_else(|| error("missing series PANEL funding reservation"))
    }).collect()
}

fn reload_series(request: &Path, miner: &Path, signers: Option<&Path>, expected: &[Hash64]) -> Result<MinerInputs, CliError> {
    let mut inputs = MinerInputs::load(request, miner, signers)?;
    for signer in inputs.signers.iter_mut().flatten() {
        signer.reserve_funding()?;
    }
    if panel_pins(&inputs)? != expected {
        return Err(error("series PANEL funding changed during preflight"));
    }
    Ok(inputs)
}

pub(super) struct JobGuard {
    target:Arc<Target>,
    index:usize,
    base:PathBuf,
    directory:PathBuf,
    role:RoleInputs,
    initial:Value,
    request:PathBuf,
    mine_request:PathBuf,
    panel_signers:Option<PathBuf>,
    pins:Vec<Hash64>,
    series_funding:Option<Arc<SeriesFunding>>,
    series_capacity:Option<Arc<SeriesCapacity>>,
    missing:std::sync::Mutex<guard::MissingRecords>,
}

impl JobGuard {
    pub(super) fn new(target:Arc<Target>,index:usize,base:&Path,directory:&Path,role:RoleInputs,
        request:&Path,mine_request:&Path,panel_signers:Option<&Path>,inputs:&MinerInputs)->Result<Self,CliError> {
        role.validate()?;
        let initial=input_binding(inputs)?;
        Ok(Self{target,index,base:base.into(),directory:directory.into(),role,initial,pins:panel_pins(inputs)?,
            request:request.into(),mine_request:mine_request.into(),panel_signers:panel_signers.map(Path::to_owned),series_funding:None,series_capacity:None,missing:Default::default()})
    }

    pub(super) fn records_arrived(&self)->Result<bool,CliError> {
        self.missing.lock().map_err(|_|error("follow-on record watch unavailable"))?.arrived(std::time::Instant::now())
    }

    pub(super) fn reserve_c1_input(&self,journal:&Path,pin:&mut Value,replay:bool)->Result<Option<TransactionOutpoint>,CliError>{
        let mut c1=None;
        for (purpose,path) in self.role.records(&self.base) {
            let raw=optional_record(&path)?.ok_or_else(||error("follow-on role record disappeared before reservation"))?;
            let retained=signing_journal::read::<Value>(&self.directory.join(format!(".follow-on-{purpose}.json")),8192)?;
            if retained!=Some(json!({"purpose":purpose,"path":path,"sha256":sha(&raw)})) {
                return Err(error("follow-on role or fee authority changed after preflight"));
            }
            if purpose=="ordinaryC1Funding" {
                c1=Some(serde_json::from_slice::<Funding>(&raw).map_err(error)?.point);
            }
        }
        let point=c1.ok_or_else(||error("follow-on lacks an ordinary C1 fee authority"))?;
        guard::bind_c1(journal,pin,replay,self.target.goal.claim,self.index,point)
    }

    pub(super) fn bind_series_funding(&mut self, funding: Arc<SeriesFunding>) {
        self.series_funding=Some(funding);
    }

    pub(super) fn bind_series_capacity(&mut self, capacity: Arc<SeriesCapacity>) {
        self.series_capacity=Some(capacity);
    }

    pub(super) fn record_assignment(&self,state:&PalwChainStateV2,assignment:Hash64)->CliResult {
        let Some(authority)=state.tb1_cohort_authority(assignment).map_err(error)? else{return Ok(())};
        signing_journal::retain(&self.directory.join(".follow-on-assignment.json"),
            &AssignmentPin{genesis:self.target.genesis,assignment,authority},2048)
    }

    pub(super) fn recorded_assignment(directory:&Path,genesis:Hash64)->Result<Option<AssignmentPin>,CliError> {
        let row=signing_journal::read::<AssignmentPin>(&directory.join(".follow-on-assignment.json"),2048)?;
        if row.as_ref().is_some_and(|r|r.genesis!=genesis || r.authority==Hash64::default()) {
            return Err(error("prior series job has an invalid retained assignment authority"));
        }
        Ok(row)
    }

    /// A paused model cannot request a signature. Continue the target watch
    /// without requiring a fresh PLAN, opening or payment for that model.
    pub(super) async fn stop_while_paused(&self, node: &wallet::NodeView, view: &PalwStateCarriageVerifiedV1, tip: Hash64)
        -> Result<bool, CliError> {
        Ok(self.target.observe(node, view, Some(tip)).await?.decision == Decision::Stop)
    }

    pub(super) async fn at_parent(&self,node:&wallet::NodeView,view:&PalwStateCarriageVerifiedV1,head:&kaspa_rpc_core::RpcHeader,
        assignment:Option<Hash64>,persist:bool)->Result<Decision,CliError> {
        let target=self.target.observe(node,view,persist.then_some(head.hash)).await?;
        if target.decision!=Decision::Admit {
            println!("{}",json!({"outcome":"follow_on_target_gate","job":self.index,"target":target.report,
                "newSignatureAllowed":false,"alreadySignedDuties":"normal-resume"}));
            return Ok(target.decision);
        }
        let funding=self.series_funding.as_ref().ok_or_else(||error("missing follow-on funding inventory"))?;
        let pipeline = funding.pipeline(self.index, &self.target, node, &view.state).await?;
        if let Some((claim,reason)) = pipeline.wait {
            println!("{}",json!({"outcome":"follow_on_in_flight","job":self.index,"pendingClaim":claim,
                "selectedParent":view.parent,"newSignatureAllowed":false,"resumeCondition":reason}));
            return Ok(Decision::Wait);
        }
        // A committing header exposes its parent's state. If the current
        // native tip has already matured/terminated this target, wait for its
        // next committed witness instead of signing one unnecessary new job.
        let current=node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest{
            view:"moe3-award".into(),key:self.target.goal.claim.to_string()}).await.map_err(error)?;
        if !current.available || !current.found || current.view_json.len()>64<<10 {return Ok(Decision::Wait);}
        let current:Value=serde_json::from_str(&current.view_json).map_err(error)?;
        if current["kind"]!="palwMoe3Award" || current["claim"]!=json!(self.target.goal.claim)
            || current["selectedBlock"]!=json!(head.hash) || super::worker_sink(node).await?!=head.hash {
            return Ok(Decision::Wait);
        }
        if !same_target_receipt(&current,&target.report,head.hash)
            || current["deferredAward"]["custody"]!="locked"
            || current["deferredAward"]["maturityCommitted"]!=false
            || current["deferredAward"]["courtReady"]!=true
            || current["deferredAward"]["gc2Confirmation"]["profileFault"]!=false
            || current["deferredAward"]["gc2Confirmation"]["ownCertificate"]!=target.report["ownCertificate"]
            || current["deferredAward"]["confirmationSearch"]!=target.report["confirmation"]["confirmationSearch"] {
            println!("{}",json!({"outcome":"follow_on_wait_for_committed_target","job":self.index,
                "selectedTip":head.hash,"target":target.report,"nativeTipMaturity":current["deferredAward"],"newSignatures":0}));
            return Ok(Decision::Wait);
        }
        // The sweep and prior signed Originals are projections on this same
        // committed parent. They may suppress spending, never settle custody.
        let estimate=view.state.moe3_follow_on_estimate(self.target.goal.claim,&pipeline.pending).map_err(error)?;
        if estimate.as_ref().is_none_or(|projection|projection.wait_for_work()) {
            println!("{}",json!({"outcome":"follow_on_wait_for_confirmation","job":self.index,
                "selectedParent":view.parent,"target":target.report,"pendingOriginals":pipeline.pending,
                "purchaseEstimate":estimate,"newSignatureAllowed":false,
                "resumeCondition":if estimate.is_some() {"selected-certification-or-original-terminal"}
                    else {"reconcile-selected-confirmation-search"}}));
            return Ok(Decision::Wait);
        }
        let (ready,prerequisites)=self.prerequisites(node,view,head,assignment,false).await?;
        println!("{}",json!({"outcome":"follow_on_preflight","job":self.index,"target":target.report,
            "purchaseEstimate":estimate,
            "prerequisites":prerequisites,"pipelineVersion":self.target.goal.pipeline_version,
            "pendingOriginals":pipeline.pending,"newSignatureAllowed":target.decision==Decision::Admit && ready,
            "capacityAuthority":"actual-native-registration-quote","signatureCount":0,"privateKeyReads":0}));
        Ok(if target.decision!=Decision::Admit {target.decision}else if ready {Decision::Admit}else{Decision::Wait})
    }

    /// Call again immediately before the first registration signature. It never
    /// runs on an already signed journal's ordinary resume path.
    pub(super) async fn before_sign(&self,node:&wallet::NodeView,view:&PalwStateCarriageVerifiedV1,
        head:&kaspa_rpc_core::RpcHeader,assignment:Hash64,quote:&Value)->Result<SignReview,CliError> {
        let inputs=reload_series(&self.request,&self.mine_request,self.panel_signers.as_deref(),&self.pins)?;
        if input_binding(&inputs)?!=self.initial {return Err(error("finite job authorization files or public job opening changed"));}
        let candidate=quote["candidateDaa"].as_u64().ok_or_else(||error("missing unsigned follow-on candidate DAA"))?;
        if candidate>=self.target.goal.until_daa || candidate>=inputs.intent.deadline() {
            println!("{}",json!({"outcome":"follow_on_spending_closed","job":self.index,"candidateDaa":candidate,
                "untilDaa":self.target.goal.until_daa,"registrationDeadlineExclusiveDaa":inputs.intent.deadline(),
                "newSignatures":0,"alreadySignedDuties":"normal-resume"}));
            return Ok(SignReview::Stop);
        }
        // Legacy exact assignments can lack a successor authority. A pin,
        // once present, must always agree with the selected branch.
        let pin=Self::recorded_assignment(&self.directory,self.target.genesis)?;
        if pin.as_ref().is_some_and(|pin|pin.assignment!=assignment)
            || view.state.tb1_cohort_authority(assignment).map_err(error)?!=pin.map(|pin|pin.authority) {
            return Ok(SignReview::Wait);
        }
        let decision=self.at_parent(node,view,head,Some(assignment),true).await?;
        match decision {
            Decision::Admit => {}
            Decision::Wait => return Ok(SignReview::Wait),
            Decision::Stop => return Ok(SignReview::Stop),
        }
        let capacity=self.series_capacity.as_ref().ok_or_else(||error("finite job lacks its whole-manifest capacity inventory"))?
            .evaluate(node,view,head,Some((self.index,quote,self.target.goal.pipeline_version))).await?;
        println!("{}",json!({"outcome":"follow_on_capacity_preflight","job":self.index,
            "capacity":capacity.report,"currentNativeQuoteRequired":true,"newSignatures":0}));
        if !capacity.no_known_overcommit { return Ok(SignReview::Wait); }
        let opening_path=inputs.intent.opening_path().ok_or_else(||error("missing P2 opening path"))?;
        let opening:misaka_cli::paid_registration::p2_opening::SignedOpening=serde_json::from_slice(
            &read(opening_path,misaka_cli::paid_registration::p2_opening::MAX_OPENING_BYTES).map_err(error)?).map_err(error)?;
        if quote["p2OpeningDigest"]!=json!(opening_digest(&opening)?) {
            return Err(error("P2 opening changed after its native unsigned registration quote"));
        }
        let (context,_,_)=opening.parts().map_err(error)?;
        let row=ExecRegistration::inspect_context(&context).map_err(|_|error("invalid signed follow-on registration"))?;
        guard::check_quote(quote,view.parent,(head.hash,head.blue_score,head.daa_score),node.virtual_daa,
            inputs.intent.slot(),Hash64::from_bytes(row.key),&inputs.intent.fee_authorizations())?;
        // PLAN/DEAL are already paid. C1 and supplier responses must still
        // be independently spendable when the close is signed.
        let mut fees: Vec<_> = public_fees(&inputs)?.into_iter().map(|(_, fee)| fee).collect();
        let Some(c1)=public_fee(&self.base.join(&self.role.ordinary_c1_funding))? else {return Ok(SignReview::Wait)};
        fees.push(c1.clone());
        misaka_cli::paid_hex64::check_fee_inputs(&view.state,&fees).map_err(error)?;
        let mut unpaid:Vec<_>=fees.iter().map(|fee|fee.point).collect();
        unpaid.extend(supplier_response_inputs(&inputs)?);
        if super::admission::has_reservation(&view.state, &unpaid).map_err(error)? {
            println!("{}",json!({"outcome":"follow_on_reserved_input","job":self.index,"selectedParent":view.parent,
                "newSignatures":0,"resumeCondition":"existing native reservation released on the selected branch"}));
            return Ok(SignReview::Wait);
        }
        if let Some(point)=response_hold(node,&view.state,&inputs.miner).await? {
            println!("{}",json!({"outcome":"follow_on_supplier_funding_pending","job":self.index,"point":point,
                "selectedParent":view.parent,"newSignatures":0,"resumeCondition":"selected supplier bond and both response inputs spendable"}));
            return Ok(SignReview::Wait);
        }
        if let Some((point, reason)) = super::fee_inputs_hold(node, &fees).await? {
            println!("{}",json!({"outcome":"follow_on_funding_pending","job":self.index,
                "point":point,"selectedParent":view.parent,"reason":reason,"newSignatures":0,
                "resumeCondition":"same approved input selectable on the synchronized parent"}));
            return Ok(SignReview::Wait);
        }
        let extra=panel_fee_quotes(node,view,inputs.signers.as_deref())?;
        check_quote_group_mass(&node.params,quote,&extra)?;
        let (ready,details)=self.prerequisites(node,view,head,Some(assignment),true).await?;
        if !ready {
            println!("{}",json!({"outcome":"follow_on_candidate_prerequisites_pending","job":self.index,
                "selectedParent":view.parent,"candidateDaa":candidate,"prerequisites":details,"newSignatures":0}));
            return Ok(SignReview::Wait);
        }
        if details["registrationSlot"]!=quote["fundingConsent"] || details["openingDigest"]!=quote["p2OpeningDigest"]
            || !details["fees"].as_array().is_some_and(|rows|rows.contains(&fee_description("ordinary-c1",&c1))) {
            return Err(error("follow-on opening or C1 fee changed during its wallet and authority review"));
        }
        self.series_funding.as_ref().ok_or_else(||error("missing follow-on funding inventory"))?
            .independent(&view.state,self.target.goal.claim)?;
        signing_journal::retain(&self.directory.join(".follow-on-inputs.json"),&self.initial,64<<10)?;
        if super::worker_sink(node).await?!=head.hash {return Ok(SignReview::Wait);}
        capacity.peers.check()?;
        Ok(SignReview::Admit(capacity.peers))
    }

    pub(super) async fn prerequisites(&self,node:&wallet::NodeView,view:&PalwStateCarriageVerifiedV1,
        head:&kaspa_rpc_core::RpcHeader,assignment:Option<Hash64>,persist:bool)->Result<(bool,Value),CliError> {
        let inputs=reload_series(&self.request,&self.mine_request,self.panel_signers.as_deref(),&self.pins)?;
        if input_binding(&inputs)?!=self.initial {return Err(error("follow-on public request inputs changed"));}
        let mut files=Vec::new(); let mut complete=true;
        let mut missing=Vec::new();
        for (purpose,path) in self.role.records(&self.base) {
            let bytes=optional_record(&path)?;
            complete &= bytes.is_some();
            if bytes.is_none() {missing.push(path.clone());}
            let binding=json!({"purpose":purpose,"path":path,"sha256":bytes.as_ref().map(|b|sha(b))});
            if persist && bytes.is_some() {
                signing_journal::retain(&self.directory.join(format!(".follow-on-{}.json",purpose)),&binding,8192)?;
            }
            files.push(binding);
        }
        let mut fees=public_fees(&inputs)?;
        for (name,path) in [("plan",&self.role.plan_funding),("deal",&self.role.deal_funding),("ordinary-c1",&self.role.ordinary_c1_funding)] {
            if let Some(fee)=public_fee(&self.base.join(path))? {fees.push((name.into(),fee));}
        }
        let service=self.role.service_funding.iter().map(|p|public_fee(&self.base.join(p))).collect::<Result<Vec<_>,_>>()?;
        let mut spent=HashSet::new(); check_unique_fees(fees.iter().map(|(_,f)|f),&mut spent)?;
        for fee in service.iter().flatten() {
            if !spent.insert(fee.point) {return Err(error("GC2 service principal overlaps a job or another service fee input"));}
        }
        let responses=supplier_response_inputs(&inputs)?;
        for point in &responses {
            if !spent.insert(*point) {return Err(error("supplier response input overlaps another follow-on fee authority"));}
        }
        if self.role.dealer_bonds.iter().any(|b|spent.contains(b)) {return Err(error("dealer collateral cannot be a follow-on fee input"));}
        let policy=optional_record(&self.base.join(&self.role.policy))?
            .map(|raw|borsh::from_slice::<FundingPolicy>(&raw).map_err(error)).transpose()?;
        let service_required=policy.as_ref().map(FundingPolicy::original_service_quote).transpose().map_err(error)?;
        let service_total=service.iter().flatten().try_fold(0u64,|s,f|s.checked_add(f.output.value).ok_or_else(||error("service funding overflows")))?;
        let limit = self.target.goal.funding_limits_sompi.as_ref()
            .map(|limits| limits.get(self.index).copied().ok_or_else(||error("missing follow-on funding slot")))
            .transpose()?;
        let cost = limits::measure(fees.iter().map(|(_,f)| (f.output.value, f.approved_fee_cap())),
            service_total, inputs.miner.public_funding().map_err(error)?.reply_ceiling, limit).map_err(error)?;
        let held_by_court = spent.iter().any(|point| view.state.qf1_supplier_input_reserved(*point));
        let funding_ready = complete && cost.shortage == 0 && !held_by_court;
        let mut funding = json!({"job":self.index,"limitSompi":limit,"carrierMaximumSompi":cost.fees,
            "serviceInputsSompi":cost.service,"supplierResponseMaximumSompi":cost.supplier,
            "knownMaximumSompi":cost.bound.to_string(),"shortageSompi":cost.shortage.to_string(),
            "hasCourtReservation":held_by_court,"allRoleRecordsPresent":complete,
            "resumeCondition":if cost.shortage!=0 {"authorized-inputs-within-original-job-limit"}
                else if held_by_court {"native-court-reservation-release"}
                else if !complete {"remaining-owner-and-service-records"}
                else {"selected-role-and-capacity-checks"}});
        complete = funding_ready;
        let opening_path=inputs.intent.opening_path().ok_or_else(||error("follow-on job requires an explicit normal P2 opening output path"))?;
        let opening=optional_record(opening_path)?.map(|raw|serde_json::from_slice::<misaka_cli::paid_registration::p2_opening::SignedOpening>(&raw).map_err(error)).transpose()?;
        complete &= opening.is_some();
        if opening.is_none() {missing.push(opening_path.to_owned());}
        self.missing.lock().map_err(|_|error("follow-on record watch unavailable"))?.replace(missing);
        let opening_id=opening.as_ref().map(opening_digest).transpose()?;
        let evaluated_daa=if persist {node.virtual_daa} else {head.daa_score};
        complete &= evaluated_daa < self.target.goal.until_daa && evaluated_daa < inputs.intent.deadline();
        let mut native=Value::Null; let mut preparation=None; let mut slot=None;
        if let Some(opening)=opening {
            opening.check_source(&node.client,&node.params).await.map_err(error)?;
            let (context,_,_)=opening.parts().map_err(error)?;
            let row=ExecRegistration::inspect_context(&context).map_err(|e|error(format!("invalid retained P2 context: {e:?}")))?;
            if opening.review.source.slot!=inputs.intent.slot() {return Err(error("P2 opening changes authorized job slot"));}
            if let Some(bytes)=optional_record(&self.base.join(&self.role.owner_grant))? {
                let grant:misaka_cli::paid_registration::p2_opening::OpenGrant=serde_json::from_slice(&bytes).map_err(error)?;
                let source=opening.review.source;
                if (grant.opening_header,grant.profile,grant.slot())!=(source.header,source.profile,source.slot) {
                    return Err(error("follow-on owner grant differs from the signed opening source, profile or slot"));
                }
            }
            complete &= evaluated_daa < row.deadline_exclusive_daa;
            let selected=view.state.tb1_common_preparation_assignment(row.preparation);
            if selected!=assignment || selected.is_none() {complete=false;}
            preparation=Some(row.preparation);
            let key=Hash64::from_bytes(Moe2ExecSlot::consent_ref(row.key,inputs.intent.slot()));slot=Some(key);
            if policy.is_some() && service.iter().all(Option::is_some)
                && optional_record(&self.base.join(&self.role.plan_draft))?.is_some() {
                let (plan,profile,selected)=super::gc2_plan::conditional_draft(&self.base.join(&self.role.plan_draft), &node.params)?;
                let selected=selected.filter(|s|s.version==EVENT_VERSION).ok_or_else(||error("finite follow-on requires ordinary event-based PLAN6"))?;
                if plan.funding.grant.round.slot!=key || profile!=opening.review.source.profile
                    || plan.terms.bonds.map(|b|b.0)!=self.role.dealer_bonds
                    || policy.as_ref().is_none_or(|p|p!=&plan.funding.policy)
                    || service.iter().flatten().map(|f|f.point).collect::<Vec<_>>()!=plan.funding.fee_inputs {
                    return Err(error("PLAN6 differs from the exact owner slot, policy, dealer collateral or service input authority"));
                }
                // Only a numerical shortfall is local. A different source,
                // slot, policy or bond above remains a hard failure.
                let independent = self.series_capacity.as_ref().is_some_and(|capacity|
                    capacity.independent_pipeline(self.target.goal.pipeline_version));
                let shortage = limits::service_shortfall(service_required.map(|q|q.0), service_total, independent).map_err(error)?;
                if shortage > 0 {
                    complete = false;
                    funding["serviceShortageSompi"] = json!(shortage.to_string());
                    funding["resumeCondition"] = json!("original-authorized-service-inputs-cover-PLAN6");
                }
                native=conditional_status(&view.state,view.parent,plan.terms.reservation,head.blue_score,head.daa_score).map_err(error)?.unwrap_or(Value::Null);
                if native.is_null() || native["status"]=="unactivatedTerminal" {complete=false;} else {
                    if native["slot"]!=json!(key) || native["profile"]!=json!(profile)
                        || native["signedOrigin"]!=json!(plan.terms.parent) || native["commitment"]!=json!(selected.commitment) {
                        return Err(error("selected PLAN6 contract differs from the finite job's signed original plan"));
                    }
                    let funded=view.state.gc2_dealer_freeze_authorization(plan.terms.reservation).map_err(error)?;
                    if let Some(funded)=funded {
                        if (funded.protocol_profile,funded.reservation,funded.grant)!=(profile,plan.terms.reservation,plan.terms.grant) {
                            return Err(error("selected DEAL2 changes the authorized PLAN6 contract"));
                        }
                    }
                    let live=view.state.gc2_selected_service_status(plan.terms.reservation).map_err(error)?==Some(true);
                    complete &= funded.is_some() && live && guard::usable_service(&native,plan.funding.grant.round.deadline_exclusive_daa,evaluated_daa);
                    // A DEAL2 is signed at its funding parent, distinct from
                    // PLAN6's preparation parent. Compare the retained terms
                    // at the native activation without changing either anchor.
                    let mut sources=plan.funding.fee_inputs.clone();
                    if native["activated"]==true {
                        let ctx=view.state.gc2_publication_context(&node.params,view.parent,key).map_err(error)?;
                        if let Some(ctx)=ctx {
                            let mut expected=plan.terms.clone();
                            expected.parent=ctx.terms().parent;
                            if ctx.grant()!=&plan.funding.grant || ctx.policy()!=&plan.funding.policy
                                || ctx.terms()!=&expected || ctx.original_fee_inputs()!=plan.funding.fee_inputs.as_slice()
                                || Some(*ctx.authorization())!=funded
                                || ctx.plan_authorization().is_none_or(|a|json!(a.transaction)!=native["acceptedPlan"]) {
                                return Err(error("selected service changes the original PLAN6 or DEAL2 authorization"));
                            }
                            if persist && complete {
                                sources=view.state.gc2_stage_wallet_sources(&ctx).map_err(error)?;
                            }
                        } else {complete=false;}
                    } else {
                        // Never infer activation after the last possible
                        // exchange edge. Only a new selected view can help.
                        complete &= head.blue_score < plan.funding.grant.exchange_from_blue
                            && evaluated_daa < plan.funding.grant.round.release_from_daa;
                    }
                    if persist && complete {
                        let backed=guard::service_backed(node,view,head.hash,&plan.sponsor,&service,&sources).await?;
                        native["selectedServiceSources"]=json!(sources);
                        native["servicePrincipalBacked"]=json!(backed);
                        complete &= backed;
                    }
                    native["liveAtSelectedParent"]=json!(live);
                    native["followOnEvaluatedDaa"]=json!(evaluated_daa);
                    if let (Some(plan_fee),Some(deal_fee),Some(funded))=(
                        public_fee(&self.base.join(&self.role.plan_funding))?,
                        public_fee(&self.base.join(&self.role.deal_funding))?,funded) {
                        let plan_tx:Hash64=serde_json::from_value(native["acceptedPlan"].clone()).map_err(error)?;
                        let paid_plan=accepted_payment(node,view,head,&self.base.join(&self.role.plan_packet),&plan_fee,
                            plan_tx,b"GC2PLAN6",plan.funding.policy.minimum_admission_fee).await?;
                        let paid_deal=accepted_payment(node,view,head,&self.base.join(&self.role.deal_packet),&deal_fee,
                            funded.transaction,b"GC2DEAL2",plan.funding.policy.minimum_admission_fee).await?;
                        complete &= paid_plan.is_some() && paid_deal.is_some();
                        native["planCarrier"]=json!(paid_plan);native["dealCarrier"]=json!(paid_deal);
                    } else {complete=false;}
                }
            } else {complete=false;}
        }
        let (unassigned,assigned)=view.state.winner_work_material_totals(view.parent_daa).map_err(error)?;
        // Do not mix a digest from one revision with amounts from another.
        for ((_, path), binding) in self.role.records(&self.base).into_iter().zip(&files) {
            // A previously missing record arriving during the read wakes the
            // next preflight. This incomplete read never authorizes signing.
            if !binding["sha256"].is_null() && json!(optional_record(&path)?.as_ref().map(|b|sha(b))) != binding["sha256"] {
                return Err(error("follow-on public role record changed during preflight"));
            }
        }
        if persist && complete {
            signing_journal::retain(&self.directory.join(".follow-on-funding-bound.json"), &funding, 4096)?;
            for point in &spent {
                let owner=json!({"genesis":self.target.genesis,"job":self.index,"authorization":self.initial,"point":point});
                signing_journal::retain(&self.target.root.join(format!(".follow-on-fee-{}-{}.json",point.transaction_id,point.index)),&owner,64<<10)?;
            }
        }
        Ok((complete,json!({"fundingEnvelope":funding,"files":files,"openingOutput":opening_path,"openingDigest":opening_id,"preparation":preparation,"registrationSlot":slot,
            "fees":fees.iter().map(|(p,f)|fee_description(p,f)).collect::<Vec<_>>(),
            "serviceInputs":service.iter().flatten().map(|f|fee_description("gc2-service-budget",f)).collect::<Vec<_>>(),
            "serviceBudgetRequiredSompi":service_required.map(|q|q.0),"serviceInputsSompi":service_total,
            "retainedDealerBytes":service_required.map(|q|q.1),"dealerBonds":self.role.dealer_bonds,
            "principalPerDealerSompi":policy.as_ref().map(|p|p.dealer_principal),"nativePlan":native,
            "supplierResponseInputs":responses,
            "courtMaterial":{"stateParent":view.parent,"stateParentDaa":view.parent_daa,
                "unassignedBytes":unassigned.to_string(),"assignedBytes":assigned.to_string(),
                "limitBytes":node.params.palw_winner_material_stock_at(view.parent_daa)},
            "ordinaryCommands":{
                "owner":{"command":"palw gc2-panel prepare-original","grant":self.base.join(&self.role.owner_grant),"preparation":preparation,"out":opening_path,"requires":"original owner key and existing journal"},
                "panel":{"command":"palw gc2-panel inspect/sign/fund","specs":self.role.panel_specs.iter().map(|p|self.base.join(p)).collect::<Vec<_>>(),"requires":"independent owner/worker approvals and their exact fee grants"},
                "plan":{"command":"palw gc2-plan inspect/sign; palw gc2-deal fund-plan","draft":self.base.join(&self.role.plan_draft),"funding":self.base.join(&self.role.plan_funding),"out":self.base.join(&self.role.plan_packet),"requires":"four selected dealers and sponsor approvals"},
                "deal":{"command":"palw gc2-deal quote/sign/fund","draft":self.base.join(&self.role.plan_draft),"funding":self.base.join(&self.role.deal_funding),"out":self.base.join(&self.role.deal_packet),"requires":"four dealers and four Bond owners, accepted PLAN6"},
                "services":{"owner":"existing native holder Follow and independent enrolled Panel workers","ordinaryC1Funding":self.base.join(&self.role.ordinary_c1_funding),"requires":"selected paid grants, retained service journals and real replay material"}},
            "readyForCloseQuote":complete,"signatures":0,"privateKeyReads":0,"policyChanged":false})))
    }
}

fn opening_digest(opening:&misaka_cli::paid_registration::p2_opening::SignedOpening)->Result<String,CliError> {
    Ok(blake2b_simd::blake2b(&serde_json::to_vec(opening).map_err(error)?).to_hex().to_string())
}

/// Reauthenticate a normal retained fee payment. The bounded selected path
/// supplies its accepting group; the source body is checked separately against
/// its header. A native funded reservation alone cannot satisfy this check.
async fn accepted_payment(node:&wallet::NodeView,view:&PalwStateCarriageVerifiedV1,head:&kaspa_rpc_core::RpcHeader,path:&Path,
    fee:&Funding,expected:Hash64,tag:&[u8],minimum:u64)->Result<Option<Value>,CliError> {
    let Some(raw)=optional_record(path)? else{return Ok(None)};
    let stage:SignedStage=serde_json::from_slice(&raw).map_err(error)?;
    let [wire]=stage.transactions.as_slice() else{return Err(error("normal PLAN/DEAL stage must contain one carrier"))};
    let tx=Transaction::try_from(wire.clone()).map_err(error)?;
    let [input]=tx.inputs.as_slice() else{return Err(error("normal PLAN/DEAL carrier changes its one authorized fee input"))};
    let [change]=tx.outputs.as_slice() else{return Err(error("normal PLAN/DEAL carrier changes its one authorized change output"))};
    let paid=fee.output.value.checked_sub(change.value).ok_or_else(||error("normal PLAN/DEAL fee value overflows"))?;
    if stage.genesis!=node.params.genesis.hash || tx.id()!=expected || input.previous_outpoint!=fee.point
        || change.script_public_key!=fee.output.script_public_key || paid>fee.approved_fee_cap() || paid<minimum
        || !tx.payload.starts_with(tag) || tx.subnetwork_id!=kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE {
        return Err(error("accepted PLAN/DEAL differs from its retained exact fee authority"));
    }
    // The accepted transaction's ordinary script also authenticates the named
    // input's value and locking script. Neither a saved JSON amount nor its
    // transaction ID alone can establish the actual fee.
    let entry=kaspa_consensus_core::tx::UtxoEntry::new(fee.output.value,fee.output.script_public_key.clone(),fee.accepting_daa,false);
    let populated=kaspa_consensus_core::tx::PopulatedTransaction::new(&tx,vec![entry.clone()]);
    if kaspa_txscript::get_sig_op_count(&populated,0).map_err(error)?!=input.sig_op_count {
        return Err(error("retained PLAN/DEAL input does not verify against its named public funding value and script"));
    }
    let quote=kaspa_pq_validator_core::palw_carrier::quote_holder_carrier(
        &kaspa_consensus_core::config::Config::new(node.params.clone()),fee.point,&entry,&tx.payload,fee.approved_fee_cap(),minimum).map_err(error)?;
    if quote.fee_sompi!=paid || quote.storage_mass!=tx.mass() {
        return Err(error("retained PLAN/DEAL fee or native contextual Mass differs from its exact public-input quote"));
    }
    let source_parent=view.state.gc2_admission_source_parent(&tx.payload).map_err(error)?
        .ok_or_else(||error("PLAN6/DEAL2 lacks its native original source binding"))?;
    let profile=node.params.isolated_gc2_profile_at(view.parent_daa).ok_or_else(||error("missing original GC2 history bound"))?;
    let limits=&profile.manifest().history;
    let bound=u64::from(limits.max_parent_edges);
    let source_tip=node.client.get_block(stage.pinned_block,false).await.map_err(error)?;
    let checked=kaspa_consensus_core::header::Header::try_from(&source_tip.header).map_err(error)?;
    if kaspa_consensus_core::hashing::header::hash(&checked)!=stage.pinned_block
        || source_tip.header.hash!=stage.pinned_block || source_tip.header.palw_state_root==Hash64::default() {
        return Err(error("retained PLAN/DEAL source tip header is invalid"));
    }
    let Some(verbose)=source_tip.verbose_data else{return Err(error("source tip omits its selected parent"))};
    if !verbose.is_chain_block {return Ok(None);}
    if verbose.selected_parent_hash!=stage.source_parent {return Err(error("retained payment changed its reviewed carriage parent"));}
    // This RPC's last argument is minimum confirmations, NOT a search limit.
    // Bound the selected interval by its authenticated BLUE difference before
    // requesting IDs, and refuse a moving head on both sides of the read.
    if head.blue_score.checked_sub(source_tip.header.blue_score).is_none_or(|edges|edges>bound)
        || super::worker_sink(node).await?!=head.hash {return Ok(None);}
    let chain=node.client.get_virtual_chain_from_block(stage.pinned_block,true,None).await.map_err(error)?;
    if super::worker_sink(node).await?!=head.hash {return Ok(None);}
    if !chain.removed_chain_block_hashes.is_empty() {return Ok(None);}
    if chain.added_chain_block_hashes.len()>bound as usize || chain.accepted_transaction_ids.len()>bound as usize
        || chain.accepted_transaction_ids.iter().any(|g|g.accepted_transaction_ids.len()>limits.max_accepted_transactions as usize) {
        return Err(error("PLAN/DEAL acceptance view exceeds the original native history bound"));
    }
    let mut groups=chain.accepted_transaction_ids.into_iter().filter(|g|g.accepted_transaction_ids.contains(&expected));
    let Some(group)=groups.next() else{return Ok(None)};
    if groups.next().is_some() || !chain.added_chain_block_hashes.contains(&group.accepting_block_hash) {
        return Err(error("PLAN/DEAL transaction has conflicting selected accepting groups"));
    }
    let accepting=node.client.get_block(group.accepting_block_hash,false).await.map_err(error)?;
    let header=kaspa_consensus_core::header::Header::try_from(&accepting.header).map_err(error)?;
    if accepting.header.hash!=group.accepting_block_hash || kaspa_consensus_core::hashing::header::hash(&header)!=group.accepting_block_hash {
        return Err(error("invalid PLAN/DEAL accepting header hash"));
    }
    let verbose=accepting.verbose_data.ok_or_else(||error("accepting header omits selected context"))?;
    if !verbose.is_chain_block || verbose.hash!=group.accepting_block_hash {return Ok(None);}
    let mut sources=verbose.merge_set_blues_hashes;
    sources.extend(verbose.merge_set_reds_hashes);sources.push(verbose.selected_parent_hash);
    sources.sort();sources.dedup();
    if sources.len()>limits.max_merge_groups.min(limits.max_parent_reads) as usize {return Err(error("PLAN/DEAL source set exceeds native merge/read bound"));}
    let mut found=None;
    for source in sources {
        let body=super::qf1_source_body(node,&view.state,source).await?;
        if body.transactions.iter().any(|seen|seen.id()==expected) {
            if !super::contains_signed_group(&body.transactions,std::slice::from_ref(&tx)) {
                return Err(error("selected source carries different signed PLAN/DEAL bytes"));
            }
            let actual=body.transactions.iter().find(|seen|seen.id()==expected).expect("matched transaction");
            if borsh::to_vec(actual).map_err(error)?!=borsh::to_vec(&tx).map_err(error)? || found.replace(source).is_some() {
                return Err(error("selected PLAN/DEAL body or source differs from the retained transaction"));
            }
        }
    }
    let Some(source)=found else{return Ok(None)};
    let proof=kaspa_consensus_core::palw_native_spend_v35::prove_native_accepted_spend_v35(
        group.accepting_block_hash,verbose.selected_parent_hash,group.accepted_transaction_ids,tx).map_err(error)?;
    Ok(Some(json!({"retainedStage":path,"retainedSha256":sha(&raw),"sourceBlock":source,
        "acceptingBlock":group.accepting_block_hash,"nativeOriginalSourceParent":source_parent,
        "transactionId":expected,"fundingOutpoint":fee.point,"feeSompi":paid,"maximumFeeSompi":fee.approved_fee_cap(),
        "nativeAcceptedSpend":proof,"inputValueAndScriptVerified":true,"historyBound":bound})))
}

pub(super) fn panel_fee_quotes(node:&wallet::NodeView,view:&PalwStateCarriageVerifiedV1,signers:Option<&[super::panel_directions::Signer]>)->Result<Vec<Value>,CliError> {
    use kaspa_consensus_core::{config::Config,palw_state_v2::PalwBondKeyV2,palw_tb1::panel_payee,tx::UtxoEntry};
    use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature,MLDSA87VerificationKey};
    let Some(signers)=signers else{return Ok(Vec::new())};
    // Dummy fixed-width signatures are used only by native unsigned Mass quoting.
    let key=MLDSA87VerificationKey::new([0;2592]);let signature=MLDSA87Signature::new([0;4627]);
    let config=Config::new(node.params.clone());
    let mut quotes=Vec::new();
    for signer in signers {
        let bond=PalwBondKeyV2(signer.bond);
        let payout=view.state.bond(&bond).ok_or_else(||error("Panel direction Bond is absent"))?.payout_payload;
        let (fee, _)=signer.read_funding()?;
        let payload=panel_payee::payload(&key,bond,payout,&signature,&signature);
        let entry=UtxoEntry::new(fee.output.value,fee.output.script_public_key.clone(),fee.accepting_daa,false);
        let q=kaspa_pq_validator_core::palw_carrier::quote_holder_carrier(&config,fee.point,&entry,&payload,fee.approved_fee_cap(),0).map_err(error)?;
        quotes.push(json!({"purpose":"panel-direction","fundingOutpoint":fee.point,"feeSompi":q.fee_sompi,
            "feeCapSompi":fee.approved_fee_cap(),"changeSompi":q.change_sompi,"payloadBytes":payload.len(),
            "computeMass":q.compute_mass,"transientMass":q.transient_mass,"storageMass":q.storage_mass}));
    }
    Ok(quotes)
}

pub(super) fn check_quote_group_mass(params:&kaspa_consensus_core::config::params::Params,quote:&Value,extra:&[Value])->CliResult {
    let fees=quote["feeQuotes"].as_array().ok_or_else(||error("native registration quote has no fee rows"))?;
    for axis in ["computeMass","transientMass","storageMass"] {
        let sum=fees.iter().chain(extra).try_fold(0u64,|sum,row|sum.checked_add(row[axis].as_u64()?))
            .ok_or_else(||error("native paid group Mass is missing or overflows"))?;
        if sum>params.max_block_mass {return Err(error(format!("unsigned paid group {axis} {sum} exceeds native block limit {}",params.max_block_mass)));}
    }
    Ok(())
}

/// Quote only the actual next native close candidate, never a projected DAA.
pub(super) async fn registration_quote(node:&wallet::NodeView,view:&PalwStateCarriageVerifiedV1,
    head:&kaspa_rpc_core::RpcHeader,assignment:Option<Hash64>,inputs:&MinerInputs)->Result<Value,CliError> {
    let paused = |daa| inputs.intent.paused_model(&node.params, &view.state, daa).map(|model| json!({
        "status":"model-intake-paused","model":model,"stateParent":view.parent,"evaluatedDaa":daa,
        "signatures":0,"privateKeyReads":0,"freshSignatureAllowed":false,
        "resumeCondition":"same selected model authorized before the original close and deadline",
    }));
    if let Some(wait) = paused(head.daa_score) { return Ok(wait); }
    let Some(assignment)=assignment else{return Ok(json!({"status":"awaiting-selected-assignment"}))};
    let Some(ready)=view.state.tb1_common_joint_ready(assignment).map_err(error)? else{return Ok(json!({"status":"awaiting-selected-PREPARED"}))};
    if view.state.tb1_common_preparation_assignment(ready.block)!=Some(assignment) {return Err(error("PREPARED assignment differs"));}
    let rounds=view.state.tb1_prepared_mining_pair(ready.block,view.parent).map_err(error)?
        .ok_or_else(||error("missing native qualified mining pair"))?;
    // A quote for another manifest slot is not a reason to abort the
    // current job on every new candidate. A lost view invalidates the whole
    // admission pass, whereas a closed window has no fresh close to quote.
    if head.daa_score >= inputs.intent.deadline()
        || !misaka_cli::paid_registration::edge::registration_open(&view.state,ready.block,&rounds,head.blue_score,head.daa_score).map_err(error)?
    {
        return Ok(json!({"status":"registration-window-closed","stateParent":view.parent,
            "deadlineExclusiveDaa":inputs.intent.deadline(),"freshSignatureAllowed":false}));
    }
    let changed = || json!({"status":"registration-template-changed","stateParent":view.parent,
        "freshSignatureAllowed":false,"signatures":0,"privateKeyReads":0});
    let observed = super::worker_view(node).await?;
    let Some(candidate) = super::exec_candidate(node,head,inputs.intent.close_fee(),&observed).await? else {
        return Ok(changed());
    };
    let (blue,daa) = candidate.clock;
    if daa >= inputs.intent.deadline() {
        return Ok(json!({"status":"candidate-outside-registration-window","candidateBlue":blue,"candidateDaa":daa,
            "deadlineExclusiveDaa":inputs.intent.deadline(),"freshSignatureAllowed":false}));
    }
    let Some(admission) = misaka_cli::paid_registration::edge::review(&node.client, &node.params, &view.state,
        ready.block, &rounds, head, blue, daa).await.map_err(error)? else {
        return Ok(json!({"status":"awaiting-actual-close-candidate","candidateBlue":blue,"candidateDaa":daa,
            "closeBlue":rounds.exec().close_blue_score,"releaseDaa":rounds.exec().release_from_daa,"projectedDaa":null}));
    };
    if let Some(wait) = paused(daa) { return Ok(wait); }
    let p2 = node.params.isolated_gc2_profile_at(daa).is_some_and(|profile| profile.manifest().version == 2);
    inputs.intent.check_quote_authority(p2).map_err(error)?;
    let path = inputs.intent.opening_path();
    if p2 {
        let Some(path) = path else {return Ok(json!({"status":"missing-owner-opening-output-path"}))};
        if !path.try_exists().map_err(error)? {return Ok(json!({"status":"awaiting-original-owner-opening","path":path}));}
    }
    let opening = misaka_cli::paid_registration::p2_opening::selected(&node.client,&node.params,&rounds,path).await.map_err(error)?;
    let (snapshot,prep)=super::selected_carriage(node,ready.block).await?;
    if snapshot.parent!=ready.parent {return Err(error("PREPARED parent differs from its native receipt"));}
    if let Some(model) = inputs.intent.paused_model(&node.params, &snapshot.state, prep.daa_score) {
        return Ok(json!({"status":"model-paused-at-preparation","model":model,"preparation":ready.block,
            "stateParent":snapshot.parent,"evaluatedDaa":prep.daa_score,"signatures":0,"privateKeyReads":0,
            "freshSignatureAllowed":false,"resumeCondition":"eligible selected preparation under the same authority and original deadline"}));
    }
    let intent=misaka_cli::paid_registration::RegistrationIntent::from_bytes(&inputs.registration_bytes).map_err(error)?;
    match intent.quote_preloaded(admission,&node.params,&view.state,ready.block,&rounds,head.hash,blue,daa,(snapshot.state,prep.daa_score),opening.as_ref(),None) {
        Ok(mut quote)=>{
            if let Some(contract) = quote.get_mut("executionContract") {
                contract["stateRoot"] = json!(view.state_root);
            }
            let extra=panel_fee_quotes(node,view,inputs.signers.as_deref())?;check_quote_group_mass(&node.params,&quote,&extra)?;
            // Shared close Mass is checked by its producer. Its candidate
            // can still disappear while opening the model and pricing fees.
            let Some((_, block)) = super::exec_template(node, head, inputs.intent.close_fee(), &observed).await?
                .filter(|(current, _)| *current == candidate) else { return Ok(changed()); };
            if !inputs.route.shared() {
                if let Err(why) = misaka_cli::paid_registration::template_mass::registration(&node.params, &block, &quote, &extra) {
                    if !why.is::<misaka_cli::paid_registration::template_mass::Occupied>() { return Err(error(why)); }
                    return Ok(json!({"status":"awaiting-exec-template-room","reason":why.to_string(),
                        "candidateBlue":blue,"candidateDaa":daa,"stateParent":view.parent,"freezeParent":head.hash,
                        "privateKeyReads":0,"signatures":0,"fundsCommitted":false,"freshSignatureAllowed":false}));
                }
            }
            quote["candidateObservation"] = candidate.observation(&observed);
            quote["panelDirectionFeeQuotes"]=json!(extra);quote["status"]=json!("native-unsigned-admission-quote");Ok(quote)
        }
        Err(e) if e.is::<misaka_cli::paid_registration::AllocationPending>() =>
            Ok(json!({"status":"awaiting-selected-allocation","reason":e.to_string(),"stateParent":view.parent,
                "candidateBlue":blue,"candidateDaa":daa,"signatures":0,"privateKeyReads":0})),
        Err(e) if e.is::<misaka_cli::paid_hex64::ModelFetchPending>() =>
            Ok(json!({"status":"awaiting-selected-model","reason":e.to_string(),"signatures":0,"privateKeyReads":0})),
        Err(e)=>match e.downcast_ref::<misaka_cli::paid_registration::CourtCapacityRefusal>() {
            Some(capacity)=>Ok(json!({"status":"court-capacity-refused","reason":capacity.reason(),"nativeCapacity":capacity.details(),
                "stateParent":view.parent,"candidateBlue":blue,"candidateDaa":daa,"signatures":0,"privateKeyReads":0,
                "nextAction":"retain the original authorizations; wait for native capacity release or obtain a separately authorized feasible job"})),
            None=>Err(error(e)),
        }
    }
}

fn input_binding(inputs:&MinerInputs)->Result<Value,CliError> {
    Ok(json!({"registrationSha256":sha(&inputs.registration_bytes),"minerSha256":sha(&inputs.miner_bytes),
        "panelSignersSha256":inputs.signer_bytes.as_ref().map(|b|sha(b)),
        "job":super::checked_miner_job(&inputs.intent,&inputs.miner)?,
        "fees":public_fees(inputs)?.iter().map(|(p,f)|fee_description(p,f)).collect::<Vec<_>>()}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn released_target_stops_fresh_jobs_without_claiming_settlement() {
        let reservation = Hash64::from_u64_word(9);
        let observed = Observation::released(json!({"complete":false,"signatures":0}), reservation, 20, 100);
        assert_eq!(observed.decision, Decision::Stop);
        assert!(observed.terminal && !observed.complete);
        assert_eq!(observed.report, json!({"status":"target-unawarded-reservation-released", "complete":false,
            "signatures":0, "terminal":true, "reservation":reservation, "expiresAt":20, "releasedSompi":100}));
    }

    #[test]
    fn resumed_model_accounts_for_later_signed_work_only_in_the_independent_pipeline() {
        let peers = |version| (0..4).filter(|i| check_pipeline_peer(1, *i, version)).collect::<Vec<_>>();
        assert_eq!(peers(None), [0]);
        assert_eq!(peers(Some(1)), [0,2,3]);
        assert_eq!(peers(Some(2)), [0]);
    }

    #[test]
    fn pipeline_needs_selected_booked_work_and_never_reuses_a_claim_or_slot() {
        let h = Hash64::from_u64_word;
        let job = |id| Moe2AwardReference {
            claim:h(id), attempt:[0;32], close:h(77), slot:id, reservation:h(id+100),
        };
        use PriorIntake::*;
        for (version, intake, booked) in [
            (None,Selected,Some(1)),(Some(1),Missing,Some(1)),(Some(1),Selected,None),(Some(1),Selected,Some(0)),
            (None,ClosedEmpty,None),
        ] {
            let mut p=Pipeline::default();
            assert!(p.hold(&job(1),version,false,intake,booked).unwrap().is_some());
            assert!(p.pending.is_empty());
        }
        let mut p=Pipeline::default();
        for i in 1..=6 {
            assert!(p.hold(&job(i),Some(1),false,Selected,Some(1)).unwrap().is_none());
        }
        assert_eq!(p.pending.len(),6);
        assert!(p.hold(&job(9),None,true,Selected,None).unwrap().is_none());
        assert!(p.hold(&job(10),Some(1),false,ClosedEmpty,None).unwrap().is_none());
        assert!(p.hold(&job(10),Some(1),false,Selected,Some(1)).is_err());
        assert_eq!(p.pending.len(),6);
        assert!(p.hold(&job(1),Some(1),false,Selected,Some(1)).is_err());
        let same_slot=Moe2AwardReference{slot:job(1).slot,..job(8)};
        assert!(p.hold(&same_slot,Some(1),true,Selected,None).is_err());
        let next_close=Moe2AwardReference{close:h(99),..same_slot};
        assert!(p.hold(&next_close,Some(1),true,Selected,None).unwrap().is_none());
        let alias = Moe2AwardReference { reservation:job(1).reservation, ..job(11) };
        assert!(p.hold(&alias,Some(1),false,Selected,Some(1)).is_err());
    }

    #[test]
    fn detached_target_waits_for_original_branch_without_rebinding() {
        let h=Hash64::from_u64_word;
        let pin=TargetPin{claim:h(1), original:h(2), award:h(3), source:h(4),
            reservation:h(5), award_work:h(6), work:h(7), profile:h(8)};
        let replacement=TargetPin{award:h(9),source:h(10),..pin.clone()};
        assert!(!pinned_target(&pin,&replacement).unwrap());
        assert!(pinned_target(&pin,&TargetPin{claim:h(11),..replacement}).is_err());
        assert!(pinned_target(&pin,&pin).unwrap());
    }

    #[test]
    fn follow_on_observation_cannot_substitute_a_neighbouring_claim_or_ticket() {
        let h=Hash64::from_u64_word;
        let report=json!({"target":{"claim":h(1),"award":h(2),"source":h(3),"award_work":h(4),"reservation":h(5)},
            "selectedEconomics":{"liabilityUntilDaa":"600","fundingOutput":{"transactionId":h(6),"index":1,"sompi":"25"},"sourceDaa":"15"}});
        let current=json!({"receipt":{"block":h(2),"source":h(3),"work":h(4),"workConsumed":true,"reservation":h(5),
            "consumedExecSlot":{"reservation":h(5),"claim":h(1),"liabilityUntilDaa":"600"}},
            "fundingOutput":{"transactionId":h(6),"index":1,"outputSompi":"25","sourceDaa":"15"},
            "deferredCustody":{"phase":"locked","claim":h(1),"awardBlock":h(2),"sourceBlock":h(3),
                "originalFunding":report["selectedEconomics"]["fundingOutput"]},
            "currentCustodyOutput":report["selectedEconomics"]["fundingOutput"],
            "deferredAward":{"gc2Confirmation":{"selectedPoint":h(7)}}});
        assert!(same_target_receipt(&current,&report,h(7)));
        for path in ["/receipt/work","/receipt/reservation","/receipt/consumedExecSlot/claim",
            "/receipt/consumedExecSlot/liabilityUntilDaa","/fundingOutput/index","/fundingOutput/transactionId",
            "/deferredAward/gc2Confirmation/selectedPoint","/currentCustodyOutput/index","/deferredCustody/claim"] {
            let mut changed=current.clone();
            *changed.pointer_mut(path).unwrap()=json!(h(9));
            assert!(!same_target_receipt(&changed,&report,h(7)),"{path}");
        }
    }

    #[test]
    fn certificate_and_job_count_cannot_manufacture_maturity() {
        let profile=Hash64::from_u64_word(1);
        let award=Hash64::from_u64_word(2);
        let status=json!({"gc2Confirmation":{"ownCertificate":award,"profileFault":false},
            "courtReady":true,"confirmationSearch":{"passFinished":true,"afterWork":null,"protocolProfile":profile,"award":award},
            "economicPendingReason":"gc2-awaiting-selected-confirmation","custody":"locked","maturityCommitted":false});
        let decision=|s:&Value,c,m,t,l|recovery_decision(s,profile,award,c,m,t,l).0;
        assert_eq!(decision(&status,false,false,false,false),Decision::Wait);
        assert_eq!(decision(&status,true,false,false,false),Decision::Admit);
        assert_eq!(decision(&status,true,true,false,false),Decision::Stop);
        assert_eq!(decision(&status,true,false,true,false),Decision::Stop);
        assert_eq!(decision(&status,true,false,false,true),Decision::Stop);
        for (key,value) in [("/confirmationSearch/passFinished",json!(false)),("/confirmationSearch/afterWork",json!(profile)),
            ("/confirmationSearch/award",json!(profile)),
            ("/confirmationSearch/protocolProfile",json!(award)),("/gc2Confirmation/profileFault",json!(true)),
            ("/gc2Confirmation",Value::Null),("/courtReady",json!(false)),("/confirmationSearch",Value::Null)] {
            let mut changed=status.clone();
            *changed.pointer_mut(key).unwrap()=value;
            assert_eq!(decision(&changed,true,false,false,false),Decision::Wait);
        }
    }
    #[test]
    fn public_fee_authority_never_opens_the_named_seed_and_rejects_cross_job_reuse() {
        let dir=tempfile::tempdir().unwrap();
        let path=dir.path().join("public-fee.json");
        let point=TransactionOutpoint::new(Hash64::from_u64_word(1),2);
        std::fs::write(&path,serde_json::to_vec(&json!({"point":point,"output":{"value":1000,"scriptPublicKey":"000051"},
            "accepting_daa":3,"payer_seed":dir.path().join("DO-NOT-OPEN"),"fee_cap":100})).unwrap()).unwrap();
        let fee=public_fee(&path).unwrap().unwrap();
        let mut seen=HashSet::new();
        check_unique_fees([&fee],&mut seen).unwrap();
        assert!(check_unique_fees([&fee],&mut seen).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(),1);
    }

    #[test]
    fn job_mass_includes_pending_panel_directions_on_every_axis() {
        let params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        let limit = params.max_block_mass;
        let row = |mass: u64| json!({"computeMass":mass,"transientMass":mass,"storageMass":mass});
        let quote = json!({"feeQuotes":[row(limit - 1)]});
        check_quote_group_mass(&params, &quote, &[row(1)]).unwrap();
        for axis in ["computeMass","transientMass","storageMass"] {
            for invalid in [json!(2), json!(u64::MAX), Value::Null] {
                let mut extra = row(1);
                extra[axis] = invalid;
                assert!(check_quote_group_mass(&params, &quote, &[extra]).is_err());
            }
        }
    }

    #[test]
    fn unsigned_input_inventory_includes_both_directions_of_cross_job_reuse() {
        let point = |i| TransactionOutpoint::new(Hash64::from_u64_word(i), 0);
        let funding = |i| serde_json::from_value::<Funding>(json!({
            "point":point(i), "output":{"value":1000,"scriptPublicKey":"000051"},
            "accepting_daa":3, "payer_seed":"DO-NOT-OPEN", "fee_cap":100
        })).unwrap();
        let mut first = HashSet::new();
        reserve_public_inputs([&funding(1)], [point(2), point(3)], &mut first).unwrap();
        for (fee, reply) in [(1,5), (2,5), (4,1), (4,3), (4,4), (4,6)] {
            let before = first.clone();
            assert!(reserve_public_inputs([&funding(fee)], [point(reply),point(6)], &mut first).is_err());
            assert_eq!(first, before);
        }
        reserve_public_inputs([&funding(4)], [point(5),point(6)], &mut first).unwrap();
        assert_eq!(first.len(),6);
    }

    #[test]
    fn whole_series_rechecks_late_role_funding_without_reading_private_keys() {
        let dir=tempfile::tempdir().unwrap();
        let plan=dir.path().join("job0-plan.json");
        let service=dir.path().join("job1-service.json");
        let fixed=TransactionOutpoint::new(Hash64::from_u64_word(21),0);
        let role=TransactionOutpoint::new(Hash64::from_u64_word(22),0);
        let other=TransactionOutpoint::new(Hash64::from_u64_word(23),0);
        let inventory=SeriesFunding::new(HashSet::from([fixed]),vec![(0,plan.clone()),(1,service.clone())],HashSet::from([TransactionOutpoint::new(Hash64::from_u64_word(24),0)]),vec![]);
        let write=|path:&Path,point:TransactionOutpoint| {
            std::fs::write(path,serde_json::to_vec(&json!({"point":point,
                "output":{"value":1000,"scriptPublicKey":"000051"},"accepting_daa":3,
                "payer_seed":dir.path().join("DO-NOT-OPEN"),"fee_cap":100})).unwrap()).unwrap();
        };
        // A quote may name future outputs without manufacturing their inputs.
        inventory.check().unwrap();
        write(&plan,role);
        inventory.check().unwrap();
        // A file appearing later cannot reuse another job's role budget.
        write(&service,role);
        assert!(inventory.check().is_err());
        // Nor can it consume an earlier fixed registration/miner/supplier input.
        write(&service,fixed);
        assert!(inventory.check().is_err());
        write(&service,TransactionOutpoint::new(Hash64::from_u64_word(24),0));
        assert!(inventory.check().is_err());
        write(&service,other);
        inventory.check().unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(),2);
    }

    #[test]
    fn immutable_target_refuses_changed_branch_award_and_assignment() {
        let dir=tempfile::tempdir().unwrap();let h=Hash64::from_u64_word;
        let mut target=TargetPin{claim:h(1),original:h(2),award:h(3),source:h(4),reservation:h(5),award_work:h(6),work:h(7),profile:h(8)};
        let path=dir.path().join("target"); signing_journal::retain(&path,&target,4096).unwrap();
        target.award=h(99); assert!(signing_journal::retain(&path,&target,4096).is_err());
        let path=dir.path().join(".follow-on-assignment.json");
        signing_journal::retain(&path,&AssignmentPin{genesis:h(1),assignment:h(2),authority:h(3)},2048).unwrap();
        let saved=JobGuard::recorded_assignment(dir.path(),h(1)).unwrap();
        assert_eq!(saved.as_ref().unwrap().assignment,h(2));
        assert_eq!(super::super::miner_series::SeriesAssignment::Prior{successor_of_job:0}
            .resolve(1,&[saved]).unwrap(),super::super::assignment::Assignment::Successor{successor_of:h(3)});
        assert!(JobGuard::recorded_assignment(dir.path(),h(4)).is_err());
    }
}
