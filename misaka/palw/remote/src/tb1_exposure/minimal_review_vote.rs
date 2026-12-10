//! Full G14 and GateC replay with observed CCU and original-role journals.
use super::{common_keys::read_operator_seed, stable_import_epoch,
    gc2_panel_vote::worker_configuration_id, successor_dealer::common::retain_once,
    exec_input::registered_audit::replay_selected_minimal_facts};
use kaspa_consensus_core::{Hash64, api::ConsensusApi, config::params::Params,
    palw_canonical_ccu_v1::CanonicalExecutionFactsV1,
    palw_minimal_review_v1::{self as review, MinimalCandidateV1, MinimalAllocationV1,
        SelectedMinimalWorkV1, MinimalReplayApprovalV1, ReviewRoleV1, ReplayVerdictV1}};
use libcrux_ml_dsa::ml_dsa_87;
use serde::{Deserialize, Serialize};
use sha3::{Digest, Sha3_512};
use std::{fs::{File, OpenOptions}, io::{self, Read},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt}, path::{Path, PathBuf}};
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MinimalReviewSettingsV2 {
    pub version: u16, pub genesis: Hash64, pub profile: Hash64, pub operator: Hash64,
    pub worker_seed: PathBuf, pub model: PathBuf,
}
#[derive(Clone, Debug)]
pub struct SignedMinimalApprovalV1 {
    pub claim: Hash64, pub role: ReviewRoleV1, pub allocation: Hash64, pub payload: Vec<u8>,
}
#[derive(Clone, Debug)]
pub struct MinimalWorkerScopeV1 {
    pub worker_configuration: Hash64, pub duty: Hash64, pub binding: Hash64,
    pub worker_key: [u8;2592], pub admitted_daa: u64, pub tip: Hash64,
    pub import_epoch: u64, pub signed_bytes: u64,
}
#[derive(Clone, PartialEq, Eq)]
struct Scope {
    source: SelectedMinimalWorkV1, allocation: MinimalAllocationV1, candidate: MinimalCandidateV1,
}
fn invalid(s: &'static str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData,s) }
fn digest(raw: &[u8]) -> Hash64 { Hash64::from_bytes(Sha3_512::digest(raw).into()) }
pub(super) fn optional_file(path: &Path,max: usize) -> io::Result<Option<Vec<u8>>> {
    let f = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK).open(path) {
        Ok(f)=>f,Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(None),Err(e)=>return Err(e),
    };
    if !f.metadata()?.is_file() || f.metadata()?.len()>max as u64 { return Err(invalid("invalid bounded minimal-worker record")); }
    let mut bytes=Vec::new(); f.take(max as u64+1).read_to_end(&mut bytes)?;
    if bytes.len()>max { return Err(invalid("minimal worker record grew during read")); }
    Ok(Some(bytes))
}
pub(super) fn lock(directory:&Path,name:&str)->io::Result<File>{
    let f=OpenOptions::new().read(true).write(true).create(true).mode(0o600)
        .custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK).open(directory.join(format!("{name}.lock")))?;
    if !f.metadata()?.is_file(){return Err(invalid("minimal journal lock is not regular"));}
    if unsafe{libc::flock(f.as_raw_fd(),libc::LOCK_EX|libc::LOCK_NB)}!=0{return Err(io::Error::last_os_error());}
    Ok(f)
}
fn read_scope(native:&dyn ConsensusApi,tip:Hash64,epoch:u64,claim:Hash64,role:ReviewRoleV1,cfg:&MinimalReviewSettingsV2)->io::Result<Option<Scope>>{
    kaspa_consensus_core::palw_fast_worker_v1::current(native,tip,epoch)?;
    let mut called=false;let mut result=None;
    native.palw_tb1_read_schedule_state(tip,tip,&mut |state|{
        if called{return Err(invalid("minimal duty callback repeated"));}called=true;
        let Some(set)=state.minimal_review_candidate_set(claim)? else{return Ok(())};
        let Some(allocation)=state.minimal_review_allocation(claim,role)? else{return Ok(())};
        if state.minimal_review_signed_approval(claim,role)?.is_some()||set.source.profile!=cfg.profile{return Ok(())}
        if kaspa_consensus_core::palw_fast_worker_v1::minimal_review::replay_locator(state,claim,role,allocation.id())?.is_none(){return Ok(())}
        let selected=allocation.selected().ok_or_else(||invalid("minimal allocation has no selected candidate"))?;
        let candidate=set.candidates.iter().find(|c|c.panel_id==selected).ok_or_else(||invalid("minimal allocation lost candidate"))?;
        if candidate.operator_id!=cfg.operator{return Ok(())}
        result=Some(Scope{source:set.source,allocation,candidate:candidate.clone()});Ok(())
    })?;
    kaspa_consensus_core::palw_fast_worker_v1::current(native,tip,epoch)?;
    if !called{return Err(io::ErrorKind::WouldBlock.into())}Ok(result)
}
fn approval(s:&Scope)->MinimalReplayApprovalV1{
    let a=s.source;
    MinimalReplayApprovalV1{version:review::VERSION,network:a.network,registration_id:a.registration_id,model:a.model,
        work:a.work,profile:a.profile,original_admission:a.original_admission,claim:a.claim,original_block:a.original_block,
        work_key:a.work_key,execution_contract:a.execution_contract,four_roots:a.four_roots,result_commitment:a.result_commitment,
        role:s.allocation.role,allocation:s.allocation.id(),panel_id:s.candidate.panel_id,operator_id:s.candidate.operator_id,
        selected_position:s.allocation.position,verdict:ReplayVerdictV1::Matches}
}
fn journal_name(genesis:Hash64,s:&Scope)->String{
    // Fork-specific Original, draw and candidate-freeze points cannot create a second signing slot.
    let bytes=borsh::to_vec(&(b"MISAKA/MinimalGC2/local-replay-duty/v2".as_slice(),genesis,s.source.profile,
        s.source.registration_id,s.allocation.role,s.candidate.signing_key)).expect("fixed duty");
    format!("minimal-replay-{}",digest(&bytes))
}
fn check_accounting(native:&dyn ConsensusApi,tip:Hash64,epoch:u64,s:&Scope,facts:&CanonicalExecutionFactsV1)->io::Result<()>{
    kaspa_consensus_core::palw_fast_worker_v1::current(native,tip,epoch)?;
    let mut called=false;
    native.palw_tb1_read_schedule_state(tip,tip,&mut |state|{
        if called{return Err(invalid("minimal accounting callback repeated"));}called=true;
        let verified=state.verify_retained_canonical_job_work(s.source.claim,facts)?;
        if verified.binding()!=s.source.work||*verified.source()!=s.source.accounting_source(){
            return Err(invalid("independent replay CCU or facts differ from Original producer statement"));
        }Ok(())
    })?;
    if !called{return Err(io::ErrorKind::WouldBlock.into())}
    kaspa_consensus_core::palw_fast_worker_v1::current(native,tip,epoch)
}

type ReplayResult=io::Result<Option<CanonicalExecutionFactsV1>>;
#[derive(Default)]
struct ReplayWorker{
    running:Option<(Hash64,std::thread::JoinHandle<ReplayResult>)>,
    finished:std::collections::VecDeque<(Hash64,ReplayResult)>,
}
impl ReplayWorker{
    fn poll(&mut self,native:&dyn ConsensusApi,tip:Hash64,s:&Scope,model:PathBuf)->ReplayResult{
        if self.running.as_ref().is_some_and(|(_,h)|h.is_finished()){
            let(id,h)=self.running.take().expect("completed replay");
            if self.finished.len()==32{self.finished.pop_front();}
            self.finished.push_back((id,h.join().unwrap_or_else(|_|Err(io::Error::other("minimal replay worker stopped")))));
        }
        let id=approval(s).id();
        if let Some(i)=self.finished.iter().position(|(k,_)|*k==id){
            if let Ok(facts)=&self.finished[i].1{return Ok(facts.clone())}
            return self.finished.remove(i).expect("finished replay").1;
        }
        if self.running.is_some(){return Ok(None)}
        let Some(work)=native.palw_minimal_review_replay_work_v1(tip,s.source.claim,s.allocation.role,s.allocation.id())?
            else{return Ok(None)};
        let observation=super::runtime_events::review(native,tip,&work);
        let h=std::thread::Builder::new().name("palw-minimal-replay".into())
            .spawn(move||{
                let(start,end)=match work.role{
                    ReviewRoleV1::G14=>("g14_started","g14_finished"),
                    ReviewRoleV1::GateC=>("gate_c_started","gate_c_finished"),
                };
                let phase=observation.begin(start,end,
                    concat!(file!(),"::ReplayWorker::poll::worker"));
                let result=replay_selected_minimal_facts(&model,&work);
                let outcome=match &result{Ok(Some(_))=>"ok",Ok(None)=>"mismatch",Err(_)=>"error"};
                phase.finish(outcome,Some(work.claim),result.as_ref().err().map(|e|e.kind()));
                result
            })?;
        self.running=Some((id,h));Ok(None)
    }
}
fn replay(native:&dyn ConsensusApi,tip:Hash64,s:&Scope,model:PathBuf)->ReplayResult{
    static WORKER:std::sync::OnceLock<std::sync::Mutex<ReplayWorker>>=std::sync::OnceLock::new();
    WORKER.get_or_init(Default::default).lock().map_err(|_|io::Error::other("minimal replay worker unavailable"))?
        .poll(native,tip,s,model)
}
/// Both roles require an actual full replay, exact original CCU and finite authority.
pub fn poll_local_approval(
    native:&dyn ConsensusApi,params:&Params,tip:Hash64,claim:Hash64,role:ReviewRoleV1,
    root:&Path,authorize:&mut dyn FnMut(&MinimalWorkerScopeV1)->io::Result<()>,
)->io::Result<Option<SignedMinimalApprovalV1>>{
    let Some(profile)=params.palw_fast_final600 else{return Ok(None)};
    let Some(raw)=optional_file(&root.join("minimal-review-worker.json"),8192)? else{return Ok(None)};
    let cfg:MinimalReviewSettingsV2=serde_json::from_slice(&raw)?;
    if cfg.version!=3||cfg.genesis!=params.genesis.hash||cfg.profile!=profile.id()||cfg.operator==Hash64::default(){
        return Err(invalid("minimal worker settings differ from adopted profile or operator"));
    }
    let epoch=stable_import_epoch(native).map_err(io::Error::other)?;
    let Some(scope)=read_scope(native,tip,epoch,claim,role,&cfg)? else{return Ok(None)};
    let row=approval(&scope);let message=review::approval_message(&row);
    let seed_path=root.join(&cfg.worker_seed);
    let directory=seed_path.parent().ok_or_else(||invalid("minimal seed lacks original journal directory"))?;
    let name=journal_name(cfg.genesis,&scope);
    let policy=MinimalWorkerScopeV1{worker_configuration:worker_configuration_id(&raw),
        duty:digest(name.as_bytes()),binding:digest(&message),worker_key:scope.candidate.signing_key,
        admitted_daa:native.get_header(tip).map_err(io::Error::other)?.daa_score.max(native.get_virtual_daa_score()),
        tip,import_epoch:epoch,signed_bytes:(message.len()+review::APPROVAL_SIGNATURE_BYTES)as u64};
    authorize(&policy)?;
    let _lock=lock(directory,&name)?;
    let intent=optional_file(&directory.join(format!("{name}.intent")),review::MAX_APPROVAL_BYTES)?;
    if intent.as_deref().is_some_and(|old|old!=message){
        return Err(invalid("SigningStateUncertain: original role already locked another replay"));
    }
    let max_facts=profile.meter.ok_or_else(||io::Error::new(io::ErrorKind::Unsupported,"canonical meter unavailable"))?.max_facts_bytes as usize;
    let recheck=||->io::Result<()>{
        if read_scope(native,tip,epoch,claim,role,&cfg)?.as_ref()!=Some(&scope){return Err(io::ErrorKind::WouldBlock.into())}Ok(())
    };
    if let Some(payload)=optional_file(&directory.join(format!("{name}.approval")),review::MAX_APPROVAL_BYTES)?{
        if intent.is_none()||review::verify_approval(&payload,&scope.candidate.signing_key)?!=row{
            return Err(invalid("minimal approval lost its exact original journal intent"));
        }
        let facts=optional_file(&directory.join(format!("{name}.facts")),max_facts)?
            .ok_or_else(||invalid("minimal approval lost locally replayed facts"))?;
        check_accounting(native,tip,epoch,&scope,&borsh::from_slice(&facts)?)?;
        recheck()?;authorize(&policy)?;
        return Ok(Some(SignedMinimalApprovalV1{claim,role,allocation:row.allocation,payload}));
    }
    let Some(facts)=replay(native,tip,&scope,root.join(&cfg.model))? else{return Ok(None)};
    recheck()?;check_accounting(native,tip,epoch,&scope,&facts)?;authorize(&policy)?;
    let signer=ml_dsa_87::generate_key_pair(read_operator_seed(&seed_path)?);
    if signer.verification_key.as_slice()!=scope.candidate.signing_key{return Err(invalid("minimal seed differs from assigned operator"));}
    retain_once(directory,&format!("{name}.facts"),&borsh::to_vec(&facts)?)?;
    retain_once(directory,&format!("{name}.intent"),&message)?;
    recheck()?;
    let sig=ml_dsa_87::sign(&signer.signing_key,&message,role.domain(),[0;32])
        .map_err(|_|invalid("minimal replay signing failed"))?;
    let payload=[message.as_slice(),sig.as_slice()].concat();
    if review::verify_approval(&payload,&scope.candidate.signing_key)?!=row{return Err(invalid("minimal signature changed statement"));}
    retain_once(directory,&format!("{name}.approval"),&payload)?;
    recheck()?;
    Ok(Some(SignedMinimalApprovalV1{claim,role,allocation:row.allocation,payload}))
}
