//! New native EXEC owner. The selected signed Job authorizes a deterministic
//! context after actual Ready; no legacy signature or RoundRef is synthesized.
use super::*;
use crate::{
    block::Block, palw_fast_final600::{CycleTermsV1, registration},
    palw_gc2::runtime::Runtime,
    palw_tb1::{exec_registration::ExecRegistration, moe2_exec_close::BALLOT_PROGRAM_TAG},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction,
};
use crate::palw_state_v2::fast_vss::{CycleVssStateV1, FastCertificateReceiptV1, VerifiedFastFreezeV1};
mod accepted_transactions;
pub const TAG: &[u8;8] = b"FFEXE002";
const CLOSE: &[u8] = b"FastJob/v1/exec-close-v2/";
const CYCLE_CLOSE: &[u8] = b"FastJob/v1/exec-cycle-v2/";
const MAX_CONTEXT: usize = registration::MAX_INNER_BYTES + registration::WRAPPER_OVERHEAD;
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ExecRowV2 { pub offer: Hash64, pub context: Vec<u8> }
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ExecCloseV2 {
    pub version: u16, pub parent: Hash64, pub cycle: Hash64, pub round: Hash64,
    pub rows: Vec<ExecRowV2>,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct AcceptedExecCloseV2 {
    pub close: ExecCloseV2, pub accepted: PalwBlockContextV2, pub lease: Hash64,
    pub ready: Hash64, pub freeze: Hash64, pub clock_ms: u64,
}
/// Read-only production request. Programs are ordinary existing disclosure
/// transactions; all supplied bytes must match their retained BFT openings.
#[derive(Clone, Debug)]
pub struct PreparedExecCloseV2 { pub payload: Vec<u8>, pub program_payloads: Vec<Vec<u8>> }
#[derive(Clone)]
pub struct VerifiedExecCloseV2 {
    receipt: AcceptedExecCloseV2, freeze: VerifiedFastFreezeV1, private_from: u64,
}
impl ExecCloseV2 {
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let mut bytes = TAG.to_vec(); bytes.extend(borsh::to_vec(self)?); Ok(bytes)
    }
    pub fn decode(payload: &[u8], max_jobs: u64, max_bytes: u64) -> io::Result<Self> {
        if payload.len() as u64 > max_bytes { return Err(invalid("native EXEC exceeds signed byte cap")); }
        let bytes = payload.strip_prefix(TAG).ok_or_else(||invalid("unknown native EXEC tag"))?;
        // Fixed header then an explicitly bounded count before allocating.
        if bytes.len() < 198 { return Err(invalid("truncated native EXEC")); }
        let count = u32::from_le_bytes(bytes[194..198].try_into().expect("fixed count")) as u64;
        if count == 0 || count > max_jobs { return Err(invalid("native EXEC exceeds original slot cap")); }
        let mut at = 198usize;
        for _ in 0..count {
            at = at.checked_add(64).ok_or_else(||invalid("EXEC row extent"))?;
            let end = at.checked_add(4).ok_or_else(||invalid("EXEC context extent"))?;
            let n = u32::from_le_bytes(bytes.get(at..end).ok_or_else(||invalid("truncated EXEC row"))?
                .try_into().expect("fixed length")) as usize;
            if n == 0 || n > MAX_CONTEXT { return Err(invalid("EXEC context exceeds finite extent")); }
            at = end.checked_add(n).filter(|n|*n<=bytes.len()).ok_or_else(||invalid("truncated EXEC context"))?;
        }
        if at != bytes.len() { return Err(invalid("trailing EXEC bytes")); }
        let row: Self = borsh::from_slice(bytes)?;
        if row.version != 2 || [row.parent,row.cycle,row.round].contains(&Hash64::default())
            || row.rows.windows(2).any(|p|p[0].offer>=p[1].offer) {
            return Err(invalid("noncanonical native EXEC frame"));
        }
        Ok(row)
    }
    pub fn consumer_root(&self) -> Hash64 {
        digest_close(b"MISAKA/PALW/MinimalGC2/exec-consumers/v2",&self.rows)
    }
}
fn digest_close(domain: &[u8], value: &impl BorshSerialize) -> Hash64 {
    use sha3::{Digest,Sha3_512};
    Hash64::from_bytes(Sha3_512::new().chain_update(domain)
        .chain_update(borsh::to_vec(value).expect("bounded native EXEC")).finalize().into())
}
fn terms(state: &PalwChainStateV2, cycle: &CycleVssStateV1, offer: &JobOfferV1) -> io::Result<CycleTermsV1> {
    let lease = state.fast_cycle_lease(offer.lease)?.ok_or_else(||invalid("EXEC lost native lease"))?;
    let queue = state.fast_cycle_queue(offer.lease,offer.cycle_sequence)?.ok_or_else(||invalid("EXEC lost frozen queue"))?;
    let rounds = cycle.round_refs(state)?;
    let t = CycleTermsV1 { version:1, profile:offer.profile, network:offer.network,
        origin_ms:cycle.profile.origin_ms, cycle_sequence:offer.cycle_sequence,
        cycle_start_ms:cycle.profile.cycle_start(offer.cycle_sequence).map_err(invalid)?,
        role_assignment:lease.lease.role_assignment, role_epoch:lease.lease.role_epoch,
        exec_round:rounds[0].id(),panel_round:rounds[1].id(),source_anchor:cycle.plan.source_anchor,
        registration_set:queue.registration_set,funding_reservation:offer.reward_reservation(),
        resource_envelope:offer.job.gc2.resource_envelope,job_class:offer.job.class_id,
        max_payload_bytes:cycle.profile.max_payload_bytes,court_policy:cycle.profile.court.id() };
    t.check_profile(&cycle.profile,cycle.ready().ok_or_else(||invalid("EXEC has no actual Ready"))?.accepted.daa_score)
        .map_err(invalid)?;
    Ok(t)
}
/// Use the original EXEC point on both admission and replay. A later tip
/// can legitimately be well past the signed review deadline.
pub(in crate::palw_state_v2) fn check_independent_review(
    state: &PalwChainStateV2, offer: &JobOfferV1, lease_id: Hash64, close_daa: u64,
) -> io::Result<()> {
    let lease = state.fast_cycle_lease(lease_id)?.ok_or_else(||invalid("EXEC lost signed lease"))?;
    if offer.lease != lease_id || !lease.lease.independent() || !lease.review_window_possible(offer, close_daa)? {
        return Err(invalid("independent EXEC lease or signed review deadline differs"));
    }
    Ok(())
}

fn build(
    params: &Params, state: &PalwChainStateV2, parent: Hash64, cycle_id: Hash64, close_daa: u64,
) -> io::Result<(ExecCloseV2,Vec<Vec<u8>>)> {
    let cycle = state.fast_vss_cycle(cycle_id)?.ok_or_else(||invalid("unknown EXEC cycle"))?;
    let ready = cycle.ready().ok_or_else(||invalid("EXEC requires prior joint Ready"))?;
    if !cycle.plan.is_execution() || cycle.reclaimed_at.is_some() || cycle.profile.review.is_none()
        || state.last_point().is_none_or(|p|p.block!=parent)
        || params.palw_fast_final600_at(close_daa)!=Some(cycle.profile) {
        return Err(invalid("new EXEC scope or active profile differs"));
    }
    let queue = state.fast_cycle_queue(cycle.plan.lease,cycle.plan.cycle_sequence)?
        .ok_or_else(||invalid("EXEC requires a frozen native Job collection"))?;
    let mut rows=Vec::new(); let mut programs=std::collections::BTreeMap::new();
    for id in queue.inner_offer_ids {
        let accepted = state.fast_cycle_offer(id)?.ok_or_else(||invalid("EXEC job missing"))?;
        if !matches!(accepted.phase,JobPhaseV1::Queued) || (if cycle.plan.version == 1 {
            accepted.accepted.blue_score >= ready.accepted.blue_score
        } else { accepted.accepted.blue_score <= ready.accepted.blue_score }) {
            return Err(invalid("EXEC Job order conflicts with its Ready contract"));
        }
        let offer=&accepted.offer;
        if cycle.plan.version == crate::palw_fast_final600::cycle::CyclePlanV1::INDEPENDENT {
            check_independent_review(state, offer, cycle.plan.lease, close_daa)?;
        }
        state.verify_retained_fast_job_economics(&offer.job,offer.source_anchor,accepted.accepted,&cycle.profile)?;
        let (_,opening)=state.retained_model_work(offer.job.class_id,offer.job.accepted_model,&cycle.profile)?;
        if !state.model_mining_authorized_at_cut(offer.job.class_id,close_daa,params.palw_current_protocol_cut())
            || !state.effective_paid_model_is(offer.job.class_id,offer.job.accepted_model,offer.job.descriptor,
                close_daa,params.palw_current_protocol_cut()) {
            return Err(invalid("EXEC model no longer has the exact effective authorization"));
        }
        let context=registration::from_frozen_offer(params,offer,terms(state,&cycle,offer)?,&ready,close_daa)?;
        let mut disclosure=BALLOT_PROGRAM_TAG.to_vec();
        disclosure.extend_from_slice(offer.job.descriptor.as_byte_slice());
        disclosure.extend_from_slice(opening.disclosure());
        if programs.insert(offer.job.descriptor,disclosure.clone()).is_some_and(|old|old!=disclosure) {
            return Err(invalid("conflicting EXEC program disclosures"));
        }
        rows.push(ExecRowV2{offer:id,context});
    }
    let close=ExecCloseV2{version:2,parent,cycle:cycle_id,round:cycle.round_refs(state)?[0].id(),rows};
    Ok((close,programs.into_values().collect()))
}
pub fn prepare(params:&Params,state:&PalwChainStateV2,cycle:Hash64,close_daa:u64)->io::Result<PreparedExecCloseV2>{
    let parent=state.last_point().ok_or_else(||invalid("missing EXEC parent"))?.block;
    let (close,program_payloads)=build(params,state,parent,cycle,close_daa)?;
    Ok(PreparedExecCloseV2{payload:close.encode()?,program_payloads})
}

pub fn verify(
    params:&Params,native:&dyn ConsensusApi,state:&PalwChainStateV2,point:PalwBlockContextV2,block:&Block,
)->io::Result<VerifiedExecCloseV2>{
    let profile=params.palw_fast_final600_at(point.daa_score).ok_or_else(||invalid("native EXEC profile unavailable"))?;
    let txs:Vec<_>=block.transactions.iter().filter(|t|t.subnetwork_id==SUBNETWORK_ID_PALW_LIFECYCLE).collect();
    let mut carriers=txs.iter().filter(|t|t.payload.starts_with(TAG));
    let wire=carriers.next().ok_or_else(||invalid("missing native EXEC carrier"))?;
    if carriers.next().is_some() || point.block!=block.hash()
        || (point.blue_score,point.daa_score)!=(block.header.blue_score,block.header.daa_score) {
        return Err(invalid("native EXEC differs from accepting block"));
    }
    let close=ExecCloseV2::decode(&wire.payload,profile.max_jobs_per_cycle,profile.max_payload_bytes)?;
    let (expected,programs)=build(params,state,close.parent,close.cycle,point.daa_score)?;
    if close!=expected || txs.len()!=programs.len()+1 {
        return Err(invalid("native EXEC differs from exact frozen Jobs"));
    }
    for payload in programs {
        if txs.iter().filter(|t|t.payload==payload).count()!=1 {
            return Err(invalid("EXEC program differs from retained native BFT opening"));
        }
    }
    let cycle=state.fast_vss_cycle(close.cycle)?.ok_or_else(||invalid("EXEC cycle disappeared"))?;
    let ready=cycle.ready().ok_or_else(||invalid("EXEC lost Ready"))?;
    let freeze=super::super::fast_vss::verify_freeze_scope(params,native,state,point,close.round,
        close.consumer_root(),profile.id())?;
    if freeze.receipt().purpose!=0 || freeze.receipt().preparation!=ready.accepted.block {
        return Err(invalid("EXEC must consume its independent EXEC round"));
    }
    let native_profile=params.isolated_gc2_profile_at(point.daa_score).ok_or_else(||invalid("missing GC2 header profile"))?;
    for (slot,entry) in close.rows.iter().enumerate() {
        let row=ExecRegistration::inspect_context(&entry.context).map_err(|_|invalid("invalid native EXEC context"))?;
        row.gc2_terms.ok_or_else(||invalid("missing prospective GC2 terms"))?
            .check_new_registration(native_profile,&row,point.daa_score).map_err(|_|invalid("new EXEC runtime profile mismatch"))?;
        let (_,base,frame)=crate::palw_qf1::hex64_input::certified_hex64_program(block,
            row.gc2_terms.expect("checked").model_descriptor).map_err(invalid)?;
        let (layout,_,_)=crate::palw_qf1::hex64_input::certified_hex64_program(block,
            row.gc2_terms.expect("checked").model_descriptor).map_err(invalid)?;
        let record=state.tir_class_v1(&row.class_id).ok_or_else(||invalid("EXEC lost original numerical class"))?;
        let owner=crate::palw_gc2::runtime::reserve_input_workspace(record.program.as_ref(),layout,row.job_tokens)
            .map_err(|why|io::Error::new(io::ErrorKind::WouldBlock,format!("EXEC workspace unavailable: {why:?}")))?;
        let class=crate::palw_tir_class_v1::PalwTirClassV1 {
            version:crate::palw_tir_class_v1::PALW_TIR_CLASS_VERSION_V1,
            program:record.program.as_ref().clone(),layout:borsh::from_slice(layout)?,tokenizer_id:record.tokenizer_id,
        };
        if let Some(owner)=&owner {owner.materialized_v1();}
        if class.layout_digest()!=record.layout_digest {return Err(invalid("EXEC numerical layout differs"));}
        let runtime=Runtime::from_verified_registration(native_profile,&row,&class,base,frame)
            .map_err(|_|invalid("native EXEC changes numerical/decoder rules"))?;
        // One retained original and the bounded actual replay consumers. The
        // adopted per-work share covers both; no all-P2-population allocation.
        let material=profile.court.reserved_bytes(runtime.maximum_work_material_bytes()
            .map_err(|_|invalid("invalid EXEC material geometry"))?).map_err(invalid)?;
        if !state.fast_court_native_demand_fits(&row.fast_final.expect("new derived wrapper"),material,profile.court.per_turn)?
            || crate::palw_tb1::winner_clock::source_body_size(block)
                .is_none_or(|n|n>profile.court.source_body_bytes) {
            return Err(invalid("native EXEC exceeds its existing material/service reservation"));
        }
        let accepted=state.fast_cycle_offer(entry.offer)?.ok_or_else(||invalid("EXEC lost accepted Job"))?;
        // Keep pre-boundary Jobs on their original terms, even when the native
        // close is later. New public Jobs must still own their acceptance row.
        state.fast_job_public_contract(entry.offer)?;
        let resolved=Moe2ExecSlot{registration:row.key,slot:slot as u64,close:point.block,close_daa:point.daa_score,
            quote:row.quote.ok_or_else(||invalid("EXEC has no signed reward quote"))?};
        if accepted.reserved_reward_sompi!=resolved.quote.limits.max_reward
            || state.bond_budget().and_then(|b|b.claim_row(&accepted.reward_reservation))
                .is_none_or(|r|!r.open||!r.live||r.reserved.reward_sompi!=accepted.reserved_reward_sompi) {
            return Err(invalid("native EXEC lost its real unconsumed reward reservation"));
        }
    }
    let policy=crate::palw_tb1::moe2_exec_close::Moe2ExecCloseRules::from_params(params)
        .ok_or_else(||invalid("native EXEC has no adopted reward budget policy"))?;
    Ok(VerifiedExecCloseV2{receipt:AcceptedExecCloseV2{
        close,accepted:point,lease:cycle.plan.lease,ready:ready.accepted.block,
        freeze:freeze.receipt().freeze,clock_ms:freeze.receipt().close.clock_ms},
        freeze,private_from:policy.private_from})
}
pub(in crate::palw_state_v2) fn bind(b:&mut TransitionBuilder<'_>,point:&PalwBlockContextV2,proof:&VerifiedExecCloseV2)
    ->Result<(),PalwStateV2Error>{
    let r=&proof.receipt;
    if &r.accepted!=point || b.state.last_point().map(|p|p.block)!=Some(r.close.parent)
        || b.state.fast_exec_close(point.block).map_err(|_|INVALID)?.is_some()
        || b.state.fast_exec_close_for_cycle(r.close.cycle).map_err(|_|INVALID)?.is_some() {return Err(INVALID);}
    super::super::fast_vss::bind_round_freeze(b,point,&proof.freeze)?;
    for (slot,entry) in r.close.rows.iter().enumerate() {
        let row=ExecRegistration::inspect_context(&entry.context).map_err(|_|INVALID)?;
        super::bind_exec(b,point,entry.offer,&Moe2ExecSlot{registration:row.key,slot:slot as u64,
            close:point.block,close_daa:point.daa_score,quote:row.quote.ok_or(INVALID)?},proof.private_from)?;
    }
    for slot in 0..r.close.rows.len() {
        let source=source_row(r,slot).map_err(|_|INVALID)?;
        if borsh::object_length(&source).map_err(|_|INVALID)?>SOURCE_READ_MAX{return Err(INVALID)}
        super::write(b,r.lease,source_read_key(source.registration),Some(&source))?;
    }
    super::write(b,r.lease,key(CLOSE,point.block),Some(r))?;
    super::write(b,r.lease,key(CYCLE_CLOSE,r.close.cycle),Some(&point.block))
}
pub(super) fn owns_key(k:&[u8])->bool{k.starts_with(CLOSE)||k.starts_with(CYCLE_CLOSE)||k.starts_with(SOURCE)}
fn route_close(route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1,close:Hash64)->io::Result<Option<AcceptedExecCloseV2>>{
    let Some(raw)=route.aux.get(&(TABLE,key(CLOSE,close))) else{return Ok(None)};
    decode_receipt(raw,close).map(Some)
}
fn decode_receipt(raw:&[u8],close:Hash64)->io::Result<AcceptedExecCloseV2>{
    // Scan extents before any retained Vec is materialized on restore.
    let mut wire=NativeWireReaderV1::new(raw,raw.len() as u64);
    AcceptedExecCloseV2::scan_native_wire_v1(&mut wire)?;
    if wire.remaining()!=0{return Err(invalid("trailing native EXEC receipt bytes"));}
    let row:AcceptedExecCloseV2=borsh::from_slice(raw)?;
    if row.accepted.block!=close||row.close.version!=2||row.close.rows.is_empty()
        || row.close.rows.windows(2).any(|p|p[0].offer>=p[1].offer)
        || [row.lease,row.ready,row.freeze,row.close.parent,row.close.round].contains(&Hash64::default())
        || row.close.rows.iter().any(|r|r.context.is_empty()||r.context.len()>MAX_CONTEXT) {
        return Err(invalid("invalid native EXEC receipt"));
    }
    Ok(row)
}
impl PalwChainStateV2 {
    pub fn fast_exec_close(&self,close:Hash64)->io::Result<Option<AcceptedExecCloseV2>>{
        self.kernel_route.as_ref().map(|r|route_close(r,close)).transpose().map(Option::flatten)
    }
    pub fn fast_exec_close_for_cycle(&self,cycle:Hash64)->io::Result<Option<AcceptedExecCloseV2>>{
        let Some(raw)=self.kernel_route.as_ref().and_then(|r|r.aux.get(&(TABLE,key(CYCLE_CLOSE,cycle)))) else{return Ok(None)};
        let block:Hash64=borsh::from_slice(raw)?;
        let row=self.fast_exec_close(block)?.ok_or_else(||invalid("EXEC cycle index lost its close"))?;
        if row.close.cycle!=cycle {return Err(invalid("EXEC cycle index changes scope"));}
        Ok(Some(row))
    }
    pub fn fast_exec_certificate(&self,close:Hash64)->io::Result<Option<FastCertificateReceiptV1>>{
        let Some(r)=self.fast_exec_close(close)? else{return Ok(None)};
        let Some(c)=self.fast_vss_certificate(r.close.round)? else{return Ok(None)};
        if c.close!=close||c.cycle!=r.close.cycle||c.round!=r.close.round||c.freeze!=r.freeze
            || c.purpose!=0||c.accepted.blue_score<=r.accepted.blue_score {
            return Err(invalid("new EXEC certificate differs from native close"));
        }
        Ok(Some(c))
    }
    pub fn execution_certificate_block(&self,close:Hash64)->io::Result<Option<Hash64>>{
        if self.fast_exec_close(close)?.is_some(){return Ok(self.fast_exec_certificate(close)?.map(|c|c.accepted.block));}
        let Some(cert)=self.tb1_exec_certificate(close) else{return Ok(None)};
        let receipt=self.tb1_exec_close_receipt(close).ok_or_else(||invalid("legacy certificate lost close"))?;
        if cert.freeze_id!=receipt.freeze_id{return Err(invalid("legacy EXEC certificate changes freeze"))}
        Ok(Some(cert.certificate()))
    }
    pub fn execution_close_role_assignment(&self,close:Hash64)->io::Result<Option<Hash64>>{
        if let Some(row)=self.fast_exec_close(close)? {
            let lease=self.fast_cycle_lease(row.lease)?.ok_or_else(||invalid("EXEC lost original ROLE lease"))?;
            return Ok(Some(lease.lease.role_assignment));
        }
        Ok(self.tb1_winner_close_assignment(close))
    }
    pub fn execution_close_known(&self,close:Hash64)->io::Result<bool>{
        Ok(self.fast_exec_close(close)?.is_some()||self.tb1_exec_close_receipt(close).is_some())
    }
    /// The caller supplies the authenticated source body. A missing native
    /// receipt must never fall through to a legacy registration for a Fast Job.
    pub(super) fn fast_exec_context<'b>(&self, block: &'b Block, slot: u64) -> io::Result<Option<&'b [u8]>> {
        let Some(receipt) = self.fast_exec_close(block.hash())? else { return Ok(None) };
        let mut carriers = block.transactions.iter()
            .filter(|t| t.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && t.payload.starts_with(TAG));
        let tx = carriers.next().ok_or_else(|| invalid("native EXEC carrier body unavailable"))?;
        if carriers.next().is_some() || tx.payload != receipt.close.encode()? {
            return Err(invalid("native EXEC body differs"));
        }
        context_at(&tx.payload, slot).map(Some)
    }
    pub fn execution_registration<'b>(&self,block:&'b Block,slot:u64)
        ->io::Result<(&'b [u8],ExecRegistration<'b>,[u8;64])>{
        if let Some(context)=self.fast_exec_context(block,slot)?{
            let row=ExecRegistration::inspect_context(context).map_err(|_|invalid("invalid native EXEC registration"))?;
            let funding=Moe2ExecSlot::consent_ref(row.key,slot);
            return Ok((context,row,funding));
        }
        let receipt=self.tb1_exec_close_receipt(block.hash()).ok_or_else(||invalid("missing accepted EXEC close"))?;
        crate::palw_tb1::exec_close_carrier::ExecCloseCarrier::read_accepted_registration(block,&receipt,slot)
            .map_err(|_|invalid("invalid accepted legacy EXEC context"))
    }
}
fn context_at(payload:&[u8],wanted:u64)->io::Result<&[u8]>{
    let bytes=payload.strip_prefix(TAG).ok_or_else(||invalid("wrong EXEC carrier"))?;
    let count=u32::from_le_bytes(bytes.get(194..198).ok_or_else(||invalid("truncated EXEC"))?.try_into().expect("fixed"));
    if wanted>=u64::from(count){return Err(invalid("unknown EXEC slot"));}
    let mut at=198usize;
    for slot in 0..u64::from(count){
        at=at.checked_add(64).ok_or_else(||invalid("EXEC extent"))?;
        let end=at.checked_add(4).ok_or_else(||invalid("EXEC extent"))?;
        let n=u32::from_le_bytes(bytes.get(at..end).ok_or_else(||invalid("EXEC extent"))?.try_into().expect("fixed"))as usize;
        if n==0||n>MAX_CONTEXT{return Err(invalid("EXEC context extent"));}
        let next=end.checked_add(n).ok_or_else(||invalid("EXEC extent"))?;
        let context=bytes.get(end..next).ok_or_else(||invalid("EXEC extent"))?;
        if slot==wanted{return Ok(context)} at=next;
    }
    Err(invalid("unknown EXEC slot"))
}

const SOURCE: &[u8]=b"FastJob/v1/exec-source-v2/";
pub(crate) const SOURCE_READ_MAX:usize=2048;
#[derive(Clone,Copy,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
struct ExecSourceV2 {
    close:Hash64,lease:Hash64,offer:Hash64,slot:u64,open:u64,deadline:u64,
    gc2:crate::palw_gc2::registration::RegistrationTerms,
    cycle:CycleTermsV1,ready:Hash64,ready_id:Hash64,registration:Hash64,
    reservation:Hash64,model_artifact:Hash64,target:[u8;33],
}
fn source_row(r:&AcceptedExecCloseV2,slot:usize)->io::Result<ExecSourceV2>{
    let entry=r.close.rows.get(slot).ok_or_else(||invalid("unknown native source slot"))?;
    let row=ExecRegistration::inspect_context(&entry.context).map_err(|_|invalid("invalid retained native context"))?;
    Ok(ExecSourceV2{close:r.accepted.block,lease:r.lease,offer:entry.offer,slot:slot as u64,
        open:row.open_daa,deadline:row.deadline_exclusive_daa,gc2:row.gc2_terms.ok_or_else(||invalid("missing native GC2 terms"))?,
        cycle:row.fast_final.ok_or_else(||invalid("missing native cycle terms"))?,ready:r.ready,
        ready_id:row.qualified_rounds,registration:Hash64::from_bytes(row.key),
        reservation:Moe2ExecSlot{registration:row.key,slot:slot as u64,close:r.accepted.block,
            close_daa:r.accepted.daa_score,quote:row.quote.ok_or_else(||invalid("native source lost reward quote"))?}.reservation_key(),
        model_artifact:row.model_root,target:row.target})
}
pub(crate) fn source_read_key(registration:Hash64)->Vec<u8>{key(SOURCE,registration)}
pub(crate) fn has_sources(route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1)->bool{
    route.aux.range((TABLE,SOURCE.to_vec())..).next().is_some_and(|((t,k),_)|*t==TABLE&&k.starts_with(SOURCE))
}
pub(crate) fn check_source(route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    source:&crate::palw_state_v2::gc2_original_receipt::OriginalSource)->io::Result<()>{
    let raw=route.aux.get(&(TABLE,source_read_key(source.work.registration_id)))
        .ok_or_else(||invalid("minimal Original lost immutable EXEC source"))?;
    if raw.len()>SOURCE_READ_MAX{return Err(invalid("native EXEC source extent"));}
    let row:ExecSourceV2=borsh::from_slice(raw)?;
    let work=&source.work;
    if row.gc2.version!=crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION
        || row.close!=work.execution_anchor||row.slot!=work.exec_slot||row.open!=source.open_daa
        || row.deadline!=source.deadline||row.registration!=work.registration_id||row.ready!=work.exec_round
        || row.ready_id!=work.exec_entropy_commitment||row.gc2.protocol_profile!=work.protocol_profile
        || row.gc2.original_contract!=work.original_contract||row.gc2.resource_envelope!=work.resource_envelope
        || row.gc2.expiry_policy!=work.expiry_policy||row.gc2.rule!=work.rule
        || row.gc2.model_descriptor!=work.model_descriptor||row.gc2.decoder!=work.decoder
        || row.gc2.runtime_semantics!=work.runtime_semantics||row.gc2.prompt!=work.prompt
        || row.gc2.input_generator!=work.input_generator||row.model_artifact!=work.model_artifact
        || row.target!=work.ticket_target||row.reservation!=source.reservation
        || source.funding_ref!=Hash64::from_bytes(Moe2ExecSlot::consent_ref(row.registration.as_bytes(),row.slot))
        || work.registration_slot_key!=source.funding_ref {
        return Err(invalid("minimal Original changes its native completed EXEC source"));
    }
    let cert=super::super::fast_vss::certificate_from_route(route,row.cycle.exec_round)?
        .ok_or_else(||invalid("minimal Original lost its actual EXEC certificate"))?;
    if cert.close!=row.close||cert.round!=row.cycle.exec_round||cert.purpose!=0
        || source.authenticated_exec!=digest_close(b"MISAKA/PALW/MinimalGC2/authenticated-exec-entropy/v2",
            &(row.cycle.exec_round,row.ready_id,cert.freeze,cert.seed)) {
        return Err(invalid("minimal Original changes authenticated full-width entropy"));
    }
    Ok(())
}
/// Read the retained Original's authenticated compact EXEC source and Job.
/// Payload release cannot erase these owners. This grants no new authority.
pub(in crate::palw_state_v2) fn original_source_offer(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    source: &crate::palw_state_v2::gc2_original_receipt::OriginalSource,
) -> io::Result<AcceptedJobOfferV1> {
    check_source(route, source)?;
    let raw = route.aux.get(&(TABLE, source_read_key(source.work.registration_id)))
        .ok_or_else(|| invalid("minimal Original lost retained EXEC source"))?;
    let row: ExecSourceV2 = borsh::from_slice(raw)?;
    let offer = super::offer_from_route(route, row.offer)?
        .ok_or_else(|| invalid("minimal Original lost its accepted Job"))?;
    let mut original_gc2 = row.gc2;
    original_gc2.original_contract = Hash64::default();
    if offer.offer.version != 2 || offer.offer.review.is_none()
        || offer.offer.lease != row.lease || offer.offer.profile != row.cycle.profile
        || offer.offer.network != row.cycle.network || offer.offer.cycle_sequence != row.cycle.cycle_sequence
        || offer.reward_reservation != row.cycle.funding_reservation
        || offer.offer.job.gc2 != original_gc2
        || offer.offer.job.model_root != row.model_artifact || offer.offer.job.target != row.target
        || offer.offer.job.deadline_exclusive_daa != row.deadline
        || !(offer.offer.job.earliest_open_daa..=offer.offer.job.latest_open_daa).contains(&row.open)
        || offer.phase != (JobPhaseV1::ExecBound { close: source.work.execution_anchor,
            slot: source.work.exec_slot, reservation: source.reservation })
        || offer.accepted.daa_score > source.open_daa
    {
        return Err(invalid("minimal Original changes its accepted Job or bound EXEC reservation"));
    }
    let descriptor = super::super::gc2_protocol_profile::read_minimal_contract(route)?;
    let expected = match descriptor {
        Some(super::super::gc2_protocol_profile::MinimalContract::Public(v)) if offer.accepted.daa_score >= v.activation_daa => {
            if offer.offer.profile != v.profile.id() || offer.offer.job.gc2.protocol_profile != v.base_profile_id {
                return Err(invalid("public Original lost the Job's original cycle or P2"));
            }
            Some(v.id()?)
        }
        _ => None,
    };
    if route.aux.get(&(TABLE, key(super::PUBLIC_CONTRACT, row.offer)))
        .map(|raw| borsh::from_slice::<Hash64>(raw)).transpose()? != expected {
        return Err(invalid("Original differs from its Job's accepted public Minimal contract"));
    }
    Ok(offer)
}
fn validate_close(state:&PalwChainStateV2,r:&AcceptedExecCloseV2)->io::Result<()>{
    let cycle=state.fast_vss_cycle(r.close.cycle)?.ok_or_else(||invalid("EXEC receipt lost cycle"))?;
    let ready=cycle.ready().ok_or_else(||invalid("EXEC receipt lost actual Ready"))?;
    let freeze=state.fast_vss_freeze(r.close.round)?.ok_or_else(||invalid("EXEC receipt lost native freeze"))?;
    let queue=state.fast_cycle_queue(r.lease,cycle.plan.cycle_sequence)?.ok_or_else(||invalid("EXEC lost frozen collection"))?;
    let independent = cycle.plan.version == crate::palw_fast_final600::cycle::CyclePlanV1::INDEPENDENT;
    if independent && (freeze.close.daa_score != r.accepted.daa_score || freeze.close.blue_score != r.accepted.blue_score
        || freeze.close.clock_ms != r.clock_ms || freeze.preparation != r.ready || freeze.purpose != 0 || freeze.cycle != r.close.cycle) {
        return Err(invalid("retained independent EXEC differs from its original freeze"));
    }
    if !cycle.plan.is_execution()||cycle.plan.lease!=r.lease||ready.accepted.block!=r.ready
        || r.accepted.blue_score<=ready.accepted.blue_score||r.clock_ms<ready.accepted.clock_ms
        || freeze.close.block!=r.accepted.block||freeze.freeze!=r.freeze||freeze.consumer_root!=r.close.consumer_root()
        || freeze.policy_root!=cycle.profile.id()||freeze.selected_parent!=r.close.parent
        || r.close.rows.len() as u64>cycle.profile.max_jobs_per_cycle
        || borsh::object_length(&r.close)?.checked_add(TAG.len())
            .is_none_or(|n|n as u64>cycle.profile.max_payload_bytes)
        || r.close.rows.iter().map(|v|v.offer).collect::<Vec<_>>()!=queue.inner_offer_ids
        || state.fast_exec_close_for_cycle(r.close.cycle)?.as_ref()!=Some(r) {
        return Err(invalid("retained EXEC changed Ready, freeze or complete Job collection"));
    }
    for (slot,entry) in r.close.rows.iter().enumerate(){
        let accepted=state.fast_cycle_offer(entry.offer)?.ok_or_else(||invalid("retained EXEC lost original Job"))?;
        if independent {
            if accepted.accepted.blue_score <= ready.accepted.blue_score || accepted.accepted.blue_score >= r.accepted.blue_score {
                return Err(invalid("retained independent Job must follow Ready and precede EXEC"));
            }
            check_independent_review(state, &accepted.offer, r.lease, r.accepted.daa_score)?;
        }
        let parsed=ExecRegistration::inspect_context(&entry.context).map_err(|_|invalid("invalid retained EXEC context"))?;
        let mut projected=crate::palw_fast_final600::offer::StaticJobV1::from_registration(
            &parsed,accepted.offer.job.post_final,accepted.offer.job.earliest_open_daa,accepted.offer.job.latest_open_daa)?;
        projected.economics=accepted.offer.job.economics;
        let expected_terms=terms(state,&cycle,&accepted.offer)?;
        let reserved=Moe2ExecSlot{registration:parsed.key,slot:slot as u64,close:r.accepted.block,
            close_daa:r.accepted.daa_score,quote:parsed.quote.ok_or_else(||invalid("EXEC lost quote"))?}.reservation_key();
        if projected!=accepted.offer.job||parsed.fast_final!=Some(expected_terms)||parsed.open_daa!=ready.accepted.daa_score
            || parsed.preparation!=r.ready||parsed.qualified_rounds!=ready.id()||parsed.registration_anchor!=r.ready
            || parsed.candidate_set!=queue.registration_set
            || accepted.phase!=(JobPhaseV1::ExecBound{close:r.accepted.block,slot:slot as u64,reservation:reserved}) {
            return Err(invalid("retained EXEC changes original Job authority or reservation"));
        }
        let expected=source_row(r,slot)?;
        let raw=state.kernel_route.as_ref().and_then(|route|route.aux.get(&(TABLE,source_read_key(expected.registration))))
            .ok_or_else(||invalid("retained EXEC lost bounded source opening"))?;
        if raw.len()>SOURCE_READ_MAX||borsh::from_slice::<ExecSourceV2>(raw)?!=expected {
            return Err(invalid("retained EXEC source opening differs"));
        }
    }
    Ok(())
}
pub(super) fn validate_state(state:&PalwChainStateV2)->io::Result<()>{
    let Some(route)=&state.kernel_route else{return Ok(())};
    for ((t,k),raw) in route.aux.range((TABLE,PREFIX.to_vec())..){
        if *t!=TABLE||!k.starts_with(PREFIX){break}
        if let Some(suffix)=k.strip_prefix(CLOSE){
            let id=Hash64::from_bytes(suffix.try_into().map_err(|_|invalid("EXEC close key extent"))?);
            let row=route_close(route,id)?.ok_or_else(||invalid("EXEC row unavailable"))?; validate_close(state,&row)?;
        }else if let Some(suffix)=k.strip_prefix(CYCLE_CLOSE){
            let id=Hash64::from_bytes(suffix.try_into().map_err(|_|invalid("EXEC cycle key extent"))?);
            state.fast_exec_close_for_cycle(id)?.ok_or_else(||invalid("EXEC cycle index unavailable"))?;
        }else if let Some(suffix)=k.strip_prefix(SOURCE){
            let row:ExecSourceV2=borsh::from_slice(raw)?;
            if suffix!=row.registration.as_byte_slice(){return Err(invalid("EXEC source key changed"));}
            let close=route_close(route,row.close)?.ok_or_else(||invalid("EXEC source lost close"))?;
            if source_row(&close,row.slot as usize)?!=row{return Err(invalid("orphan native EXEC source"));}
        }
    }
    Ok(())
}
/// Snapshot reverse edge. validate_close checks every slot of each persisted
/// frame, but cannot find an ExecBound Job whose entire frame is missing.
pub(super) fn has_bound_close(
    route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1, lease:Hash64, sequence:u64, close:Hash64,
)->bool{
    let cycle=super::super::fast_vss::cycle_id(lease,sequence);
    route.aux.contains_key(&(TABLE,key(CLOSE,close)))
        && route.aux.get(&(TABLE,key(CYCLE_CLOSE,cycle))).is_some_and(|raw|raw.as_slice()==close.as_byte_slice())
}

pub(super) fn check_delta(
    state:&PalwChainStateV2,delta:&PalwStateDeltaV2,revert:bool,
    moved:&std::collections::BTreeMap<u64,(Hash64,Hash64)>,
)->Result<(),PalwStateV2Error>{
    // Compare the forward write set even on undo. A later restored state
    // cannot recover which source openings were omitted by a partial delta.
    let mut writes=std::collections::BTreeMap::new();
    for entry in &delta.entries{
        let PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key:k,old,new}=entry else{continue};
        if !owns_key(k){continue}
        if old.is_some()||writes.insert(k.as_slice(),new.as_deref().ok_or(INVALID)?).is_some(){return Err(INVALID)}
    }
    if writes.is_empty() && moved.is_empty(){return Ok(())}
    let raw=writes.remove(key(CLOSE,delta.point.block).as_slice()).ok_or(INVALID)?;
    let row=decode_receipt(raw,delta.point.block).map_err(|_|INVALID)?;
    if row.accepted!=delta.point || row.close.rows.len()!=moved.len()
        || (!revert&&state.last_point().map(|p|p.block)!=Some(row.close.parent))
        || writes.remove(key(CYCLE_CLOSE,row.close.cycle).as_slice())!=Some(delta.point.block.as_byte_slice().as_slice())
    {return Err(INVALID)}
    for slot in 0..row.close.rows.len(){
        let expected=source_row(&row,slot).map_err(|_|INVALID)?;
        let raw=writes.remove(source_read_key(expected.registration).as_slice()).ok_or(INVALID)?;
        if moved.get(&expected.slot)!=Some(&(expected.offer,expected.reservation))
            || raw.len()>SOURCE_READ_MAX || borsh::from_slice::<ExecSourceV2>(raw).map_err(|_|INVALID)?!=expected
        {return Err(INVALID)}
    }
    if !writes.is_empty(){return Err(INVALID)}
    Ok(())
}
pub(super) fn retained_bytes(state:&PalwChainStateV2,lease:Hash64)->io::Result<u64>{
    let Some(route)=&state.kernel_route else{return Ok(0)};
    let mut total=0u64;
    for ((t,k),raw) in route.aux.range((TABLE,PREFIX.to_vec())..){
        if *t!=TABLE||!k.starts_with(PREFIX){break}
        let owner=if k.starts_with(CLOSE){borsh::from_slice::<AcceptedExecCloseV2>(raw)?.lease}
            else if k.starts_with(CYCLE_CLOSE){
                let id:Hash64=borsh::from_slice(raw)?;
                route_close(route,id)?.ok_or_else(||invalid("EXEC stock lost close"))?.lease
            }else if k.starts_with(SOURCE){borsh::from_slice::<ExecSourceV2>(raw)?.lease}else{continue};
        if owner==lease{total=total.checked_add((9+k.len()+raw.len())as u64).ok_or_else(||invalid("EXEC stock overflow"))?;}
    }
    Ok(total)
}
pub(super) fn scan_row<R:io::Read>(k:&[u8],r:&mut NativeWireReaderV1<R>)->io::Result<Option<NativeWireShapeV1>>{
    if k.strip_prefix(CLOSE).is_some_and(|s|s.len()==64){return AcceptedExecCloseV2::scan_native_wire_v1(r).map(Some)}
    if k.strip_prefix(CYCLE_CLOSE).is_some_and(|s|s.len()==64){return Hash64::scan_native_wire_v1(r).map(Some)}
    if k.strip_prefix(SOURCE).is_some_and(|s|s.len()==64){return ExecSourceV2::scan_native_wire_v1(r).map(Some)}
    if owns_key(k){return Err(invalid("invalid native EXEC row key"))} Ok(None)
}
crate::palw_native_resource_v1::native_struct!(ExecRowV2;offer,context);
crate::palw_native_resource_v1::native_struct!(ExecCloseV2;version,parent,cycle,round,rows);
crate::palw_native_resource_v1::native_struct!(AcceptedExecCloseV2;close,accepted,lease,ready,freeze,clock_ms);
crate::palw_native_resource_v1::native_struct!(VerifiedExecCloseV2;receipt,freeze,private_from);
crate::palw_native_resource_v1::native_struct!(ExecSourceV2;close,lease,offer,slot,open,deadline,gc2,cycle,ready,ready_id,registration,reservation,model_artifact,target);
crate::palw_native_resource_v1::wire::wire_struct!(ExecRowV2;Hash64,Vec<u8>);
crate::palw_native_resource_v1::wire::wire_struct!(ExecCloseV2;u16,Hash64,Hash64,Hash64,Vec<ExecRowV2>);
crate::palw_native_resource_v1::wire::wire_struct!(AcceptedExecCloseV2;ExecCloseV2,PalwBlockContextV2,Hash64,Hash64,Hash64,u64);
crate::palw_native_resource_v1::wire::wire_struct!(ExecSourceV2;Hash64,Hash64,Hash64,u64,u64,u64,crate::palw_gc2::registration::RegistrationTerms,CycleTermsV1,Hash64,Hash64,Hash64,Hash64,Hash64,[u8;33]);

pub(crate) const EXTRA_SOURCE_READ_MAX:usize=SOURCE_READ_MAX+512;
pub(crate) fn source_read_extent(route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1,registration:Hash64)
    ->io::Result<usize>{
    let raw=route.aux.get(&(TABLE,source_read_key(registration))).ok_or_else(||invalid("missing native EXEC source"))?;
    if raw.len()>SOURCE_READ_MAX{return Err(invalid("native EXEC source read exceeds signed bound"))}
    let source:ExecSourceV2=borsh::from_slice(raw)?;
    let certificate=super::super::fast_vss::certificate_from_route(route,source.cycle.exec_round)?
        .ok_or_else(||invalid("missing original EXEC certificate"))?;
    let size=borsh::object_length(&certificate)? as usize;
    if size>512{return Err(invalid("EXEC certificate read extent"))}
    raw.len().checked_add(size).ok_or_else(||invalid("EXEC source read overflow"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame() -> ExecCloseV2 {
        ExecCloseV2{version:2,parent:Hash64::from_u64_word(1),
            cycle:Hash64::from_u64_word(2),round:Hash64::from_u64_word(3),
            rows:vec![ExecRowV2{offer:Hash64::from_u64_word(4),context:vec![1,2]},
                ExecRowV2{offer:Hash64::from_u64_word(5),context:vec![3,4,5]}]}
    }
    #[test]
    fn compact_source_and_certificate_fit_the_authorization_read_reservation() {
        // Fixed wire fields have a definite encoded extent independent of their
        // semantic validity. This catches a schema extension without its budget.
        let mut source=std::io::Cursor::new(vec![0;SOURCE_READ_MAX]);
        let row=ExecSourceV2::deserialize_reader(&mut source).unwrap();
        assert_eq!(borsh::object_length(&row).unwrap() as u64,source.position());
        assert!(source.position()<=SOURCE_READ_MAX as u64);
        let mut certificate=std::io::Cursor::new(vec![0;512]);
        let cert=FastCertificateReceiptV1::deserialize_reader(&mut certificate).unwrap();
        assert_eq!(borsh::object_length(&cert).unwrap() as u64,certificate.position());
        assert!(source.position()+certificate.position()<=EXTRA_SOURCE_READ_MAX as u64);
    }
    #[test]
    fn restored_original_parent_reads_the_exact_exec_slot_without_a_live_tip() {
        use super::super::funding::{QuoteScope, registration};
        use crate::palw_state_v2::fast_cycle::tests::lease_fixture;
        use crate::palw_fast_final600::cycle::CycleLeaseV1;
        struct History(Hash64, Hash64);
        impl ConsensusApi for History {
            fn palw_gc2_checked_ancestor_v1(&self, low: Hash64, high: Hash64) -> io::Result<bool> {
                Ok((low, high) == (self.0, self.1))
            }
        }
        // As for CloseHistory, there is no virtual-tip registration API.
        // This fixture exercises the byte reader before Job semantic checks.
        let h = Hash64::from_u64_word;
        let (_, mut state, lease, _) = lease_fixture(std::array::from_fn(|i| [71 + i as u8; 2592]), CycleLeaseV1::RESIDENT);
        let close = frame();
        let mut tx = Transaction::default();
        tx.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
        tx.payload = close.encode().unwrap();
        tx.finalize();
        let mut header = crate::header::Header::from_precomputed_hash(h(1), vec![close.parent]);
        header.hash_merkle_root = crate::merkle::calc_hash_merkle_root(std::iter::once(&tx));
        header.daa_score = 126;
        header.blue_score = 126;
        header.finalize();
        let block = Block::new(header, vec![tx]);
        assert!(crate::palw_tb1::verify_accepted_body(&block, block.hash()).is_ok());
        let at = h(130);
        state.set_last_point_for_tests(Some(PalwBlockContextV2 {block: at, daa_score: 130, blue_score: 130, subsidy: 0}));
        let history = History(block.hash(), at);
        let accepted = PalwBlockContextV2 {block: block.hash(), daa_score: 126, blue_score: 126, subsidy: 0};
        let mut receipt = AcceptedExecCloseV2 { close, accepted, lease, ready: h(6), freeze: h(7), clock_ms: 10 };
        let k = (TABLE, key(CLOSE, block.hash()));
        state.kernel_route.as_mut().unwrap().aux.insert(k.clone(), borsh::to_vec(&receipt).unwrap());
        let encoded = borsh::to_vec(&state.kernel_route.as_ref().unwrap().aux).unwrap();
        state.kernel_route.as_mut().unwrap().aux = borsh::from_slice(&encoded).unwrap();
        let read = |s: &PalwChainStateV2, history: &History, slot| registration(history, s, &block, slot, QuoteScope::SelectedParent);
        assert_eq!(read(&state, &history, 1).unwrap(), [3, 4, 5]);
        assert!(registration(&history, &state, &block, 1, QuoteScope::LiveTip).is_err());
        assert!(read(&state, &History(block.hash(), h(999)), 1).is_err());
        assert!(read(&state, &history, 2).is_err());
        receipt.close.rows[1].context[0] ^= 1;
        state.kernel_route.as_mut().unwrap().aux.insert(k.clone(), borsh::to_vec(&receipt).unwrap());
        assert!(read(&state, &history, 1).is_err());
        state.kernel_route.as_mut().unwrap().aux.remove(&k);
        assert_eq!(read(&state, &history, 1).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn fast_job_snapshot_needs_both_native_close_and_exact_cycle_pointer() {
        use crate::palw_state_v2::fast_cycle::tests::lease_fixture;
        use crate::palw_fast_final600::cycle::CycleLeaseV1;
        let h = Hash64::from_u64_word;
        let (_, mut state, lease, _) = lease_fixture(std::array::from_fn(|i| [71 + i as u8; 2592]), CycleLeaseV1::RESIDENT);
        let route = state.kernel_route.as_mut().unwrap();
        let cycle = crate::palw_state_v2::fast_vss::cycle_id(lease, 102);
        let pointer = (TABLE, key(CYCLE_CLOSE, cycle));
        let receipt = (TABLE, key(CLOSE, h(13)));
        route.aux.insert(pointer.clone(), borsh::to_vec(&h(13)).unwrap());
        assert!(!has_bound_close(route, lease, 102, h(13)));
        // Presence of the receipt is the reverse edge. Its complete body
        // and every offered slot are separately checked by validate_close.
        route.aux.insert(receipt, vec![1]);
        assert!(has_bound_close(route, lease, 102, h(13)));
        assert!(!has_bound_close(route, lease, 103, h(13)));
        route.aux.insert(pointer.clone(), borsh::to_vec(&h(14)).unwrap());
        assert!(!has_bound_close(route, lease, 102, h(13)));
        route.aux.remove(&pointer);
        assert!(!has_bound_close(route, lease, 102, h(13)));
    }

    #[test]
    fn bounded_exec_frame_preserves_exact_slot_bytes() {
        let wire=frame().encode().unwrap();
        assert_eq!(ExecCloseV2::decode(&wire,2,wire.len() as u64).unwrap(),frame());
        assert_eq!(context_at(&wire,0).unwrap(),[1,2]);
        assert_eq!(context_at(&wire,1).unwrap(),[3,4,5]);
        assert!(context_at(&wire,2).is_err());
        assert!(ExecCloseV2::decode(&wire,1,wire.len() as u64).is_err());
        assert!(ExecCloseV2::decode(&wire,2,wire.len() as u64-1).is_err());
    }
    #[test]
    fn malformed_exec_lengths_versions_and_duplicates_are_rejected() {
        let wire=frame().encode().unwrap();
        for n in 0..wire.len() { assert!(ExecCloseV2::decode(&wire[..n],2,wire.len() as u64).is_err()); }
        let mut over=wire.clone();
        over[8+194..8+198].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(ExecCloseV2::decode(&over,2,over.len() as u64).is_err());
        let mut over=wire.clone();
        over[8+198+64..8+198+68].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(ExecCloseV2::decode(&over,2,over.len() as u64).is_err());
        let mut old=frame(); old.version=1;
        assert!(ExecCloseV2::decode(&old.encode().unwrap(),2,u64::MAX).is_err());
        let mut duplicate=frame(); duplicate.rows[1].offer=duplicate.rows[0].offer;
        assert!(ExecCloseV2::decode(&duplicate.encode().unwrap(),2,u64::MAX).is_err());
        let mut tail=wire; tail.push(0);
        assert!(ExecCloseV2::decode(&tail,2,u64::MAX).is_err());
    }
    #[test]
    fn freeze_commits_complete_ordered_consumer_contexts() {
        let first=frame(); let mut changed=first.clone();
        changed.rows[1].context.push(9);
        assert_ne!(first.consumer_root(),changed.consumer_root());
        changed=first.clone(); changed.rows.swap(0,1);
        assert_ne!(first.consumer_root(),changed.consumer_root());
    }
}
