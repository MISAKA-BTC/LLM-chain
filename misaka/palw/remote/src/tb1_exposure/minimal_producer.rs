//! Finite, explicitly three-key-authorized Original production from native v2 Jobs.
use super::{common_keys::read_operator_seed,minimal_review_vote::{optional_file,lock},
    successor_dealer::common::retain_once,stable_import_epoch};
use kaspa_consensus_core::{Hash64,api::ConsensusApi,config::params::Params,
    palw_fast_worker_v1::producer::ProducerWorkV1,
    palw_tb1::{exec_registration::ExecRegistration,material_supplier::{SupplierTerms,SupplierFunding}},
    tx::TransactionOutpoint};
use libcrux_ml_dsa::ml_dsa_87;
use std::{io,path::{Path,PathBuf}};
mod execution;
mod recovered;
mod preparation;
pub use preparation::{prepared_model, prepared_offer};
pub mod template;
use execution::Numerical;
pub const DOMAIN:&[u8]=b"MISAKA/autonomous-minimal-original-production/v2";
#[derive(Clone,serde::Serialize,serde::Deserialize,borsh::BorshSerialize,borsh::BorshDeserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct Supplier{
    pub bond:TransactionOutpoint,pub lot:u64,pub principal:u64,pub maximum_total_fee:u64,pub max_until_exclusive:u64,
    pub response_inputs:[TransactionOutpoint;2],pub response_fees:[u64;2],pub reuse_response_change:bool,
}
#[derive(Clone,serde::Serialize,serde::Deserialize,borsh::BorshSerialize,borsh::BorshDeserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct Job{pub offer:Hash64,pub prompt:Vec<u32>,pub supplier:Supplier}
#[derive(serde::Serialize,serde::Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct Settings{pub version:u16,pub genesis:Hash64,pub profile:Hash64,pub model:PathBuf,
    pub owner_seed:PathBuf,pub producer_seed:PathBuf,pub supplier_seed:PathBuf,pub jobs:Vec<Job>}
impl Settings {
    /// The three-owner policy commits to the exact settings bytes. V2 keeps
    /// its fixed inventory and optional extension. V3 has no preselected offer:
    /// every execution must match a signed ordinal and a selected native Job.
    pub fn valid_job_inventory(&self) -> bool {
        match self.version {
            2 => (1..=512).contains(&self.jobs.len()),
            3 => self.jobs.is_empty() && [&self.model, &self.owner_seed, &self.producer_seed, &self.supplier_seed]
                .iter().all(|path| !path.as_os_str().is_empty()),
            _ => false,
        }
    }
}
#[derive(serde::Serialize,serde::Deserialize,borsh::BorshSerialize,borsh::BorshDeserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct Terms{
    pub version:u16,pub genesis:Hash64,pub profile:Hash64,pub params:kaspa_hashes::Hash,pub schedule:kaspa_hashes::Hash,pub configuration:Hash64,
    pub owner:Hash64,pub producer:Hash64,pub supplier:Hash64,
    pub not_before_daa:u64,pub expires_exclusive_daa:u64,pub maximum_jobs:u32,
    pub maximum_signed_bytes:u64,pub maximum_retained_bytes:u64,
}
#[derive(serde::Serialize,serde::Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct Authority{pub terms:Terms,pub owner_signature:String,pub producer_signature:String,pub supplier_signature:String}
#[derive(Clone,borsh::BorshSerialize,borsh::BorshDeserialize)]
struct Duty{offer:Hash64,binding:Hash64,signed_bytes:u64,retained_bytes:u64}
#[derive(Clone,borsh::BorshSerialize,borsh::BorshDeserialize)]
pub struct PreparedOriginalV2{
    pub offer:Hash64,pub lease:Hash64,pub claim:Hash64,pub registration:Hash64,
    pub deadline_exclusive:u64,pub payloads:Vec<Vec<u8>>,pub original_fee_input:TransactionOutpoint,
    pub original_fee_maximum:u64,pub original_fee_payer:[u8;2592],pub response_inputs:[TransactionOutpoint;2],
}
#[derive(Clone,borsh::BorshSerialize,borsh::BorshDeserialize)]
struct Outcome{binding:Hash64,ticket:[u8;32],packet:Option<PreparedOriginalV2>}
fn invalid(s:impl std::fmt::Display)->io::Error{io::Error::new(io::ErrorKind::InvalidData,s.to_string())}
fn hash(b:&[u8])->Hash64{Hash64::from_bytes(*blake2b_simd::blake2b(b).as_array())}
fn decode_sig(text:&str)->io::Result<ml_dsa_87::MLDSA87Signature>{
    let mut raw=[0u8;4627];if text.len()!=raw.len()*2{return Err(invalid("invalid production policy signature length"))}
    faster_hex::hex_decode(text.as_bytes(),&mut raw).map_err(invalid)?;Ok(ml_dsa_87::MLDSA87Signature::new(raw))
}
fn verify_policy(root:&Path,params:&Params,cfg:&Settings,raw:&[u8],daa:u64)
    ->io::Result<(Authority,[ml_dsa_87::MLDSA87KeyPair;3],Hash64)>{
    let bytes=optional_file(&root.join("autonomous-minimal-original-policy-v2.json"),65536)?
        .ok_or_else(||invalid("explicit three-owner Original production authority is missing"))?;
    let auth:Authority=serde_json::from_slice(&bytes)?;let t=&auth.terms;
    if !cfg.valid_job_inventory()||cfg.genesis!=params.genesis.hash||params.palw_fast_final600.is_none_or(|p|p.id()!=cfg.profile)
        ||cfg.jobs.iter().enumerate().any(|(i,j)|j.offer==Hash64::default()
            ||j.prompt.len()>1<<20||cfg.jobs[..i].iter().any(|x|x.offer==j.offer))
        ||t.version!=2||t.genesis!=cfg.genesis||t.profile!=cfg.profile||t.params!=params.consensus_params_id()
        ||t.schedule!=params.consensus_schedule_id()||t.configuration!=hash(raw)||t.maximum_jobs==0||t.maximum_jobs>512
        ||cfg.jobs.len()>t.maximum_jobs as usize||t.maximum_signed_bytes==0
        ||t.maximum_retained_bytes==0||t.maximum_retained_bytes>1u64<<50
        ||t.not_before_daa>=t.expires_exclusive_daa||!(t.not_before_daa..t.expires_exclusive_daa).contains(&daa){
        return Err(invalid("Original production policy differs from exact finite jobs, schedule or budgets"))
    }
    let keys=[&cfg.owner_seed,&cfg.producer_seed,&cfg.supplier_seed].map(|p|read_operator_seed(&root.join(p)).map(ml_dsa_87::generate_key_pair));
    let [a,b,c]=keys;let keys=[a?,b?,c?];
    let message=[DOMAIN,&borsh::to_vec(t)?].concat();
    for ((key,id),signature) in keys.iter().zip([t.owner,t.producer,t.supplier])
        .zip([&auth.owner_signature,&auth.producer_signature,&auth.supplier_signature]){
        if kaspa_hashes::blake2b_512_address_payload(key.verification_key.as_slice())!=id
            ||kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify(&key.verification_key,&message,DOMAIN,&decode_sig(signature)?).is_err(){
            return Err(invalid("Original production authority signer or purpose differs"))
        }
    }
    let id=hash(&message);Ok((auth,keys,id))
}
fn reserve(root:&Path,id:Hash64,terms:&Terms,duty:&Duty)->io::Result<()>{
    check_duty(root, id, terms, duty, true)
}

// A started or completed job must already have its immutable reservation.
// Recovery cannot recreate a missing reservation from a result file.
fn check_duty(root:&Path,id:Hash64,terms:&Terms,duty:&Duty,allow_new:bool)->io::Result<()>{
    let mut missing=false;let mut count=0;let mut signed=0u64;let mut retained=0u64;let mut found=false;
    for i in 0..terms.maximum_jobs{
        match optional_file(&root.join(format!("minimal-production-{id}-duty-{i}")),1024)?{
            Some(raw)=>{
                if missing{return Err(invalid("SigningStateUncertain: production duty journal has a gap"))}
                let old:Duty=borsh::from_slice(&raw)?;
                if old.offer==duty.offer{
                    if borsh::to_vec(&old)?!=borsh::to_vec(duty)?||found{return Err(invalid("SigningStateUncertain: Job attempted a second production scope"))}
                    found=true;
                }
                signed=signed.checked_add(old.signed_bytes).ok_or_else(||invalid("production signed bytes overflow"))?;
                retained=retained.checked_add(old.retained_bytes).ok_or_else(||invalid("production retained bytes overflow"))?;count+=1;
            },None=>missing=true,
        }
    }
    if signed>terms.maximum_signed_bytes||retained>terms.maximum_retained_bytes{return Err(invalid("production saved budget exceeds authority"))}
    if found{return Ok(())}
    if !allow_new{return Err(invalid("SigningStateUncertain: missing production duty"))}
    if count>=terms.maximum_jobs||signed.checked_add(duty.signed_bytes).is_none_or(|n|n>terms.maximum_signed_bytes)
        ||retained.checked_add(duty.retained_bytes).is_none_or(|n|n>terms.maximum_retained_bytes){return Err(invalid("production finite authority exhausted"))}
    retain_once(root,&format!("minimal-production-{id}-duty-{count}"),&borsh::to_vec(duty)?)
}
fn supplier(native:&dyn ConsensusApi,params:&Params,tip:Hash64,candidate:u64,w:&ProducerWorkV1,j:&Job,key:&ml_dsa_87::MLDSA87KeyPair)
    ->io::Result<(SupplierTerms,SupplierFunding,Hash64)>{
    let attribution=params.palw_qf1_supplier_attribution.filter(|p|w.close_daa>=p.from_daa)
        .ok_or_else(||invalid("v2 Original requires adopted funded material supplier policy"))?;
    let cfg=&j.supplier;
    let terms=SupplierTerms{bond:kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(cfg.bond),lot:cfg.lot,principal:cfg.principal,
        maximum_total_fee:cfg.maximum_total_fee,max_until_exclusive:cfg.max_until_exclusive};
    let funding=SupplierFunding{attribution,inputs:cfg.response_inputs,fees:cfg.response_fees,reuse_response_change:cfg.reuse_response_change};
    if funding.inputs.contains(&w.offer.offer.original_fee.input){return Err(invalid("supplier response stock overlaps Original fee"))}
    let mut actor=None;
    native.palw_tb1_read_schedule_state(tip,tip,&mut|state|{
        if actor.is_some() { return Err(invalid("repeated producer post-state read")); }
        let point=state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        if point.block!=tip { return Err(io::ErrorKind::WouldBlock.into()); }
        let row=ExecRegistration::inspect_context(&w.context).map_err(|_|invalid("producer context changed"))?;
        let daa=candidate.max(point.daa_score);
        preparation::check_selected(native,params,state,tip,w,j,&row,daa)?;
        let bond=state.bond(&terms.bond).ok_or(io::ErrorKind::WouldBlock)?;
        let clocks=row.court_policy.ok_or_else(||invalid("supplier lost Court policy"))?
            .deadlines(daa,row.deadline_exclusive_daa,row.quote.ok_or_else(||invalid("supplier lost quote"))?.deadline)
            .ok_or_else(||invalid("supplier cannot cover original horizons"))?;
        if bond.pubkey.as_slice()!=key.verification_key.as_slice()||!terms.covers_liability(clocks.liability_until) {
            return Err(invalid("supplier authority or liability window differs"))
        }
        if !state.minimal_supplier_pair_free(params, funding.inputs).map_err(|_| io::Error::from(io::ErrorKind::WouldBlock))? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let [a,b]=funding.inputs.map(|point|preparation::spendable(native,point));
        let entries=[a?,b?];
        if funding.inputs.iter().any(|p|state.qf1_supplier_input_reserved(*p)) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if !funding.covers_registration(params,state,terms,w.offer.offer.job.local,|point|
            funding.inputs.iter().position(|p|p==point).map(|i|entries[i].clone())) {
            return Err(invalid("supplier response UTXO stock differs"))
        }
        actor=Some(bond.operator_id);Ok(())
    })?;
    Ok((terms,funding,actor.ok_or(io::ErrorKind::WouldBlock)?))
}
#[derive(Default)]
struct Running {
    job: Option<std::thread::JoinHandle<io::Result<()>>>,
}
impl Running {
    // A result belongs to its own root and duty. A poll for another offer
    // may reap the worker, but must never receive its in-memory result.
    fn idle(&mut self) -> io::Result<bool> {
        if let Some(handle) = &self.job {
            if !handle.is_finished() {
                return Ok(false);
            }
            let result = self.job.take().unwrap().join().map_err(|_| io::Error::other("numerical producer stopped"))?;
            // The owning duty keeps its start record and can reopen on its
            // next pass. A different duty must not inherit a transient miss.
            match result {
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::NotFound) => (),
                other => other?,
            }
        }
        Ok(true)
    }

    fn start(&mut self, scope: Hash64, work: ProducerWorkV1, model: PathBuf, root: PathBuf, cap: u64,
             writer: std::fs::File, poll_started: std::time::Instant, resuming: bool, ready: preparation::Prepared) -> io::Result<()> {
        let observation = super::runtime_events::producer(&work);
        observation.event("original_worker_admitted", None,
            serde_json::json!({"resuming":resuming,"local_admission_ns":poll_started.elapsed().as_nanos().to_string()}),
            concat!(file!(), "::Running::start"));
        self.job = Some(std::thread::Builder::new().name("palw-natural-original".into()).spawn(move || {
            // Keep exclusive ownership of this root through durable numerical publication.
            let _writer = writer;
            let job = observation.begin("job_started", "job_finished", concat!(file!(), "::Running::start::worker"));
            let result = execution::run(&root, scope, &model, &work, cap, &observation, ready);
            job.finish(if result.is_ok() { "ok" } else { "error" },
                result.as_ref().ok().map(|n| n.claim), result.as_ref().err().map(|e| e.kind()));
            result.map(|_| ())
        })?);
        Ok(())
    }
}

pub fn poll_local_original(native:&dyn ConsensusApi,params:&Params,tip:Hash64,offer:Hash64,root:&Path,
    admit:impl FnOnce(u64)->io::Result<bool>)->io::Result<Option<PreparedOriginalV2>>{
    poll_selected_original(native, params, tip, root, |_, _| Ok(Some(offer)), admit)
}

/// Choose at most one offer after checking the original three-party authority.
/// The selector sees only the public owner and the authorized job entries.
/// Its choice is a hint, never an authorization or a numerical result.
pub fn poll_selected_original(
    native: &dyn ConsensusApi, params: &Params, tip: Hash64, root: &Path,
    select: impl FnOnce(&[u8], &[Job]) -> io::Result<Option<Hash64>>,
    admit: impl FnOnce(u64) -> io::Result<bool>,
) -> io::Result<Option<PreparedOriginalV2>> {
    poll_inner(native, params, tip, root, select, Some(admit), Mode::Publish)
}

/// Keep the existing publication lane free while preparing a different
/// authorized Job. Never create a signing intent or expose a prior packet.
/// Only a later full poll can reopen and sign the durable numerical result.
pub fn prepare_selected_original(
    native: &dyn ConsensusApi, params: &Params, tip: Hash64, root: &Path,
    select: impl FnOnce(&[u8], &[Job]) -> io::Result<Option<Hash64>>,
    admit: impl FnOnce(u64) -> io::Result<bool>,
) -> io::Result<Option<PreparedOriginalV2>> {
    poll_inner(native, params, tip, root, select, Some(admit), Mode::Prepare)
}

pub fn retained_local_original(native:&dyn ConsensusApi,params:&Params,tip:Hash64,offer:Hash64,root:&Path)->io::Result<Option<PreparedOriginalV2>>{
    poll_inner(native,params,tip,root,|_, _| Ok(Some(offer)),None::<fn(u64)->io::Result<bool>>,Mode::Retained)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Prepare,
    Publish,
    Retained,
}
// Separate numerical work (safe to resume) from the first irreversible
// signing call. The existing per-authority writer lock covers both files.
fn signing_status(root: &Path, scope: Hash64, binding: Hash64, completed: bool) -> io::Result<String> {
    let name = format!("minimal-original-{scope}.signing");
    if let Some(bytes) = optional_file(&root.join(&name), 64)? {
        if !completed || bytes.as_slice() != binding.as_byte_slice() {
            return Err(invalid("SigningStateUncertain: reconcile Original signing intent with the retained outcome"));
        }
    }
    // Complete pre-marker outcomes still use the original binding checks.
    Ok(name)
}

fn original_open(daa: u64, policy: &Terms, deadline: u64) -> io::Result<()> {
    if !(policy.not_before_daa..policy.expires_exclusive_daa.min(deadline)).contains(&daa) {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "Original deadline closed; retain duty and outcome"));
    }
    Ok(())
}

fn poll_inner(native:&dyn ConsensusApi,params:&Params,tip:Hash64,root:&Path,
    select:impl FnOnce(&[u8], &[Job])->io::Result<Option<Hash64>>,
    admit:Option<impl FnOnce(u64)->io::Result<bool>>, mode:Mode)->io::Result<Option<PreparedOriginalV2>>{
    let poll_started = std::time::Instant::now();
    let Some(raw)=optional_file(&root.join("minimal-original-producer-v2.json"),8<<20)? else{return Ok(None)};
    let cfg:Settings=serde_json::from_slice(&raw)?;
    let epoch=stable_import_epoch(native).map_err(|why|io::Error::new(io::ErrorKind::WouldBlock,why.to_string()))?;
    let generation=native.palw_producer_read_generation_v1();
    let daa=native.get_virtual_daa_score().max(native.get_header(tip)
        .map_err(|e|io::Error::new(io::ErrorKind::WouldBlock,e.to_string()))?.daa_score);
    let(auth,keys,authority)=verify_policy(root,params,&cfg,&raw,daa)?;
    let Some(offer) = select(keys[0].verification_key.as_slice(), &cfg.jobs)? else { return Ok(None) };
    let scope=hash(&borsh::to_vec(&(b"MISAKA/minimal-original-duty/v2".as_slice(),cfg.genesis,cfg.profile,offer))?);
    // An occupied numerical slot must not charge a second decoder workspace
    // just to reject a new start. Any evidence of prior work, even a read
    // error, takes the full route so signing recovery stays independent.
    if mode != Mode::Retained && preparation::workers().ok().flatten().is_some_and(|workers| workers.computing())
        && ["numerical", "signing", "outcome"].iter().all(|ext| {
            std::fs::symlink_metadata(root.join(format!("minimal-original-{scope}.{ext}")))
                .is_err_and(|err| err.kind() == io::ErrorKind::NotFound)
        })
    {
        return Ok(None);
    }
    let fixed = cfg.jobs.iter().find(|j| j.offer == offer);
    let dynamic = if fixed.is_none() {
        template::selected(native,params,tip,epoch,offer,root,&cfg,&auth.terms,authority,&keys)?
    } else { None };
    let Some(job) = fixed.or_else(|| dynamic.as_ref().map(|selected| &selected.job)) else { return Ok(None) };
    let candidate_clock=native.palw_tb1_candidate_clock(tip)?;
    let candidate_daa=daa.max(candidate_clock.1);
    let current_view = || {
        kaspa_consensus_core::palw_fast_worker_v1::current(native,tip,epoch)?;
        if native.palw_tb1_candidate_clock(tip)? != candidate_clock || native.get_virtual_daa_score() > candidate_daa {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        preparation::same_generation(generation,native.palw_producer_read_generation_v1())
    };
    let read_work = || preparation::checked_read(&current_view, || {
        let Some(work)=native.palw_minimal_producer_work_v1(tip,offer,&job.prompt)? else{return Ok(None)};
        if keys[0].verification_key.as_slice()!=work.offer.offer.job.owner||keys[1].verification_key.as_slice()!=work.producer_key{
            return Err(invalid("production keys differ from original Job and producer Bond"))
        }
        let (terms,funding,supplier_actor)=supplier(native,params,tip,candidate_daa,&work,job,&keys[2])?;
        Ok(Some((work,terms,funding,supplier_actor)))
    });
    let Some((work,terms,funding,supplier_actor))=read_work()? else{return Ok(None)};
    let registration=ExecRegistration::inspect_context(&work.context).map_err(|_|invalid("invalid retained producer context"))?;
    let registration_id=Hash64::from_bytes(registration.key);
    let binding=hash(&borsh::to_vec(&(authority,&work.context,work.input.context_id(),work.input.canonical_attempt(),work.input.work_key(),
        work.producer,work.producer_lot,work.producer_principal,&terms,&funding,supplier_actor))?);
    // The committed four-tree material excludes the full numerical tile archive.
    // Reserve the latter explicitly before inference, using the signed position
    // tile ceiling and the existing public-material record bound. JSON encodes
    // readout bytes as hex and token IDs as decimal, so its separate framing and
    // expansion are included in the local retention authority as well.
    let material=work.runtime.maximum_work_material_bytes().map_err(|e|invalid(format!("producer material budget: {e:?}")))?;
    let input=work.input.tokens().len()as u128;let answers=u128::from(registration.decode_tokens);
    let positions=input.checked_add(answers).and_then(|n|n.checked_sub(1)).ok_or_else(||invalid("production positions overflow"))?;
    let tiles=positions.checked_mul(u128::from(work.offer.offer.job.court.max_position_tiles))
        .and_then(|n|n.checked_mul((2+kaspa_consensus_core::palw_tb1::panel_material::MAX_TRACE_RECORD_BYTES)as u128))
        .ok_or_else(||invalid("production numerical archive bound overflow"))?;
    let numerical_cap=u64::try_from(tiles+u128::from(material)*3+positions*1024+(input+answers)*11+(64<<10)).map_err(invalid)?;
    let packet_bound=(128u64<<10).checked_add(4u64.checked_mul(job.prompt.len()as u64).ok_or_else(||invalid("Original opening bound overflow"))?).ok_or_else(||invalid("Original packet bound overflow"))?;
    let duty=Duty{offer,binding,signed_bytes:packet_bound,retained_bytes:numerical_cap};
    let _lock=lock(root,&format!("minimal-production-{authority}"))?;
    kaspa_consensus_core::palw_fast_worker_v1::current(native,tip,epoch)?;
    let started = format!("minimal-original-{scope}.started");
    let resuming = match optional_file(&root.join(&started), 64)? {
        Some(saved) => {
            if saved.as_slice() != binding.as_byte_slice() {
                return Err(invalid("SigningStateUncertain: original start binding changed"));
            }
            check_duty(root, authority, &auth.terms, &duty, false)?;
            true
        }
        None => false,
    };
    let numeric_name = format!("minimal-original-{scope}.numerical");
    let output_name=format!("minimal-original-{scope}.outcome");
    let original_deadline = registration.deadline_exclusive_daa;
    let check_open = || {
        current_view()?;
        original_open(candidate_daa, &auth.terms, original_deadline)
    };
    if let Some(bytes)=optional_file(&root.join(&output_name),usize::try_from(packet_bound.checked_add(97).ok_or_else(||invalid("outcome envelope overflow"))?).map_err(invalid)?)?{
        let prior:Outcome=borsh::from_slice(&bytes)?;
        if !resuming || prior.binding!=binding{return Err(invalid("SigningStateUncertain: original production intent changed"))}
        signing_status(root, scope, binding, prior.packet.is_some())?;
        let result = optional_file(&root.join(&numeric_name), 4096)?
            .ok_or_else(|| invalid("SigningStateUncertain: retained outcome lacks numerical result"))?;
        let numeric: Numerical = borsh::from_slice(&result)?;
        let expected = recovered::check(&work, &registration, &numeric)?;
        recovered::outcome(&numeric, expected, &prior, &job.prompt, &keys[0])?;
        if let Some(packet) = &prior.packet {
            if packet.offer != offer || packet.registration != registration_id
                || packet.lease != work.offer.offer.lease || packet.deadline_exclusive != registration.deadline_exclusive_daa
                || packet.original_fee_input != work.offer.offer.original_fee.input
                || packet.original_fee_payer != work.offer.offer.original_fee.payer_key
                || packet.original_fee_maximum != work.offer.offer.original_fee.maximum_fee
                || packet.response_inputs != funding.inputs || packet.payloads.len() != 4
                || !registration.ticket_qualifies(&prior.ticket).map_err(invalid)? {
                return Err(invalid("SigningStateUncertain: retained Original no longer matches its duty"));
            }
            check_open()?;
        }
        return Ok(if mode == Mode::Prepare { None } else { prior.packet })
    }
    let signing = signing_status(root, scope, binding, false)?;
    check_open()?;
    if mode == Mode::Retained { return Ok(None) }
    let Some(admit) = admit else { return Ok(None) };
    let delivery = crate::delivery::DeliveryRun::selected_producer(root, &work)?;
    check_open()?;
    template::check_new_sources(root, authority, &cfg.jobs, job, dynamic.as_ref(),
        work.offer.offer.original_fee.input, work.offer.offer.review.as_ref().map(|r| r.fee_input))?;
    let numeric = if let Some(bytes) = optional_file(&root.join(&numeric_name), 4096)? {
        if !resuming {
            return Err(invalid("SigningStateUncertain: numerical result lacks original start"));
        }
        borsh::from_slice::<Numerical>(&bytes)?
    } else {
        let Some(mut workers)=preparation::workers()? else {return Ok(None)};
        let model=root.join(&cfg.model);
        let key=preparation::Key::new(root,model.clone(),epoch,binding,&work);
        let next=workers.next(&key)?;
        if matches!(&next,preparation::Next::Busy){return Ok(None)}
        let writer = match lock(root, "minimal-original-numerical-v2") {
            Ok(writer) => writer,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(e) => return Err(e),
        };
        if optional_file(&root.join(&numeric_name), 4096)?.is_some() {
            return Ok(None);
        }
        let ready=match next {
            preparation::Next::Busy=>return Ok(None),
            preparation::Next::Load=>{
                check_open()?;
                workers.load(key,work,writer,delivery)?;
                return Ok(None)
            }
            preparation::Next::Ready(ready)=>ready,
        };
        // A successful prior model open is not permission to run. This poll
        // has reloaded the signed authority and current native Job above.
        ready.check(&model,&work)?;
        // An already started duty retains its original budget. For a new one
        // refresh archive occupancy after the previous writer finished.
        if !resuming && !admit(numerical_cap)? {
            return Ok(None);
        }
        check_open()?;
        if !resuming {
            reserve(root, authority, &auth.terms, &duty)?;
            retain_once(root, &started, binding.as_byte_slice())?;
        }
        check_open()?;
        workers.executing.start(scope, work, model, root.to_path_buf(), numerical_cap, writer, poll_started, resuming, ready)?;
        workers.started(key, scope);
        return Ok(None);
    };
    if mode == Mode::Prepare {
        let _ = recovered::check(&work, &registration, &numeric)?;
        check_open()?;
        return Ok(None);
    }
    // Release the first view's native workspace before reopening the
    // exact selection. Never charge a second full decoder lease on resume.
    let identity=preparation::Key::new(root,root.join(&cfg.model),epoch,binding,&work);
    drop(work);
    let Some((work,terms,funding,supplier_actor))=read_work()? else{return Ok(None)};
    let again=hash(&borsh::to_vec(&(authority,&work.context,work.input.context_id(),work.input.canonical_attempt(),work.input.work_key(),
        work.producer,work.producer_lot,work.producer_principal,&terms,&funding,supplier_actor))?);
    if again!=binding || identity!=preparation::Key::new(root,root.join(&cfg.model),epoch,again,&work) {
        return Err(invalid("SigningStateUncertain: original source or liability changed during inference"))
    }
    let registration=ExecRegistration::inspect_context(&work.context).map_err(|_|invalid("invalid original context"))?;
    let Some(original_binding) = recovered::check(&work, &registration, &numeric)? else {
        check_open()?;
        retain_once(root,&output_name,&borsh::to_vec(&Outcome{binding,ticket:numeric.body.ticket,packet:None})?)?;
        return Ok(None)
    };
    let observation = super::runtime_events::producer(&work);
    check_open()?;
    if let Some(run)=crate::delivery::DeliveryRun::selected_producer(root, &work)? {
        run.subject(&kaspa_consensus_core::palw_gc2::CertificationSubject{
            attempt:numeric.attempt,work_key:numeric.work_key,original_id:numeric.claim,roots:numeric.body.roots,
            counts:numeric.body.counts,ticket:numeric.body.ticket,
        },true)?;
    }
    check_open()?;
    retain_once(root, &signing, binding.as_byte_slice())?;
    check_open()?;
    let phase = observation.begin("original_sign_started", "original_sign_finished", concat!(file!(), "::poll_inner"));
    let packet=execution::sign(&work,&numeric,original_binding,&job.prompt,&keys,terms,funding,supplier_actor)?;
    if packet.registration!=registration_id||borsh::to_vec(&packet)?.len()>duty.signed_bytes as usize{
        return Err(invalid("Original packet exceeds finite signing authority"))
    }
    // Preserve the exact signed result even if the view changed while signing.
    retain_once(root,&output_name,&borsh::to_vec(&Outcome{binding,ticket:numeric.body.ticket,packet:Some(packet.clone())})?)?;
    phase.finish("ok", Some(packet.claim), None);
    check_open()?;
    Ok(Some(packet))
}

pub fn has_started_original(params:&Params,offer:Hash64,root:&Path)->io::Result<bool>{
    let Some(profile)=params.palw_fast_final600 else{return Ok(false)};
    let scope=hash(&borsh::to_vec(&(b"MISAKA/minimal-original-duty/v2".as_slice(),params.genesis.hash,profile.id(),offer))?);
    Ok(optional_file(&root.join(format!("minimal-original-{scope}.started")),64)?.is_some())
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn busy_or_failed_numerical_worker_is_not_a_new_duty() {
        let (send, recv) = std::sync::mpsc::channel();
        let mut slot = Running { job: Some(std::thread::spawn(move || {
            recv.recv().unwrap();
            Err(io::Error::other("failed attempt"))
        })) };
        assert!(!slot.idle().unwrap());
        send.send(()).unwrap();
        while !slot.job.as_ref().unwrap().is_finished() {
            std::thread::yield_now();
        }
        assert!(slot.idle().is_err());
        assert!(slot.idle().unwrap());
    }
    #[test]
    fn finished_transient_read_does_not_hold_the_next_worker() {
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::NotFound] {
            let mut slot = Running { job: Some(std::thread::spawn(move || Err(kind.into()))) };
            while !slot.job.as_ref().unwrap().is_finished() {
                std::thread::yield_now();
            }
            assert!(slot.idle().unwrap());
            assert!(slot.job.is_none());
        }
    }
    #[test]
    fn original_expiry_and_interrupted_signing_keep_the_same_reservation() {
        let root = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let t = terms();
        let path = signing_status(root.path(), h(1), h(2), false).unwrap();
        original_open(49, &t, 50).unwrap();
        retain_once(root.path(), &path, h(2).as_byte_slice()).unwrap();
        assert!(signing_status(root.path(), h(1), h(2), false).is_err());
        assert!(signing_status(root.path(), h(1), h(3), true).is_err());
        for daa in [50, 51, 100] {
            assert_eq!(original_open(daa, &t, 50).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
        assert!(original_open(100, &t, 120).is_err());
        // Reorg may reopen the window but never a second signature.
        original_open(49, &t, 50).unwrap();
        assert!(signing_status(root.path(), h(1), h(2), false).is_err());
        assert_eq!(signing_status(root.path(), h(1), h(2), true).unwrap(), path);
        assert_eq!(std::fs::read(root.path().join(path)).unwrap(), h(2).as_byte_slice());
    }
    pub(super) fn terms()->Terms{
        let h=Hash64::from_u64_word;
        Terms{version:2,genesis:h(1),profile:h(2),params:Default::default(),schedule:Default::default(),configuration:h(3),
            owner:h(4),producer:h(5),supplier:h(6),not_before_daa:1,expires_exclusive_daa:100,maximum_jobs:2,
            maximum_signed_bytes:200,maximum_retained_bytes:2000}
    }
    #[test]
    fn recovery_retains_original_duty_and_never_retargets_or_releases_its_budget(){
        let root=tempfile::tempdir().unwrap();let t=terms();let id=Hash64::from_u64_word(9);
        let duty=Duty{offer:Hash64::from_u64_word(10),binding:Hash64::from_u64_word(11),signed_bytes:100,retained_bytes:1000};
        let writer = lock(root.path(), "minimal-original-numerical-v2").unwrap();
        assert_eq!(lock(root.path(), "minimal-original-numerical-v2").unwrap_err().kind(), io::ErrorKind::WouldBlock);
        drop(writer);
        let _writer = lock(root.path(), "minimal-original-numerical-v2").unwrap();
        assert!(check_duty(root.path(), id, &t, &duty, false).is_err());
        assert!(!root.path().join(format!("minimal-production-{id}-duty-0")).exists());
        reserve(root.path(),id,&t,&duty).unwrap();
        check_duty(root.path(), id, &t, &duty, false).unwrap();
        let path=root.path().join(format!("minimal-production-{id}-duty-0"));let saved=std::fs::read(&path).unwrap();
        reserve(root.path(),id,&t,&duty).unwrap();assert_eq!(std::fs::read(&path).unwrap(),saved);
        let mut fork=duty.clone();fork.binding=Hash64::from_u64_word(12);
        assert!(reserve(root.path(),id,&t,&fork).is_err());
        let mut next=duty.clone();next.offer=Hash64::from_u64_word(13);
        reserve(root.path(),id,&t,&next).unwrap();
        next.offer=Hash64::from_u64_word(14);assert!(reserve(root.path(),id,&t,&next).is_err());
        assert!(!root.path().join(format!("minimal-production-{id}-duty-2")).exists());
        std::fs::remove_file(path).unwrap();
        assert!(reserve(root.path(),id,&t,&duty).is_err());
    }
}
