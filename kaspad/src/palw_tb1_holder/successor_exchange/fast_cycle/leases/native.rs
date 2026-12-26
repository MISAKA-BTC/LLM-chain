use super::*;
use kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch;

pub(super) struct Context {
    pub daa: u64,
    pub owners: [[u8;2592];4],
    pub workers: [[u8;2592];4],
}
pub(super) fn verify_seat(proof:&Consent,context:&Context)->io::Result<()> {
    let seat=usize::from(proof.attempt.seat);
    if seat>=4 {return Err(bad("lease consent seat is out of range"));}
    let message=proof.attempt.lease.message();
    for(key,domain,signature)in[(context.owners[seat],proof.attempt.lease.owner_domain(),proof.owner_signature),
        (context.workers[seat],proof.attempt.lease.worker_domain(),proof.worker_signature)] {
        ml_dsa_87::portable::verify(&MLDSA87VerificationKey::new(key),&message,domain,&MLDSA87Signature::new(signature))
            .map_err(|_|bad("lease consent is not from the native owner and operational key"))?;
    }Ok(())
}
impl LeaseSource {
    /// All peers derive from the actual role authorization receipt. A moving
    /// local tip cannot cause another set of owner signatures for this generation.
    pub(super) fn draft_native(&self,native:&dyn ConsensusApi,params:&Params,tip:Hash64,import:u64)
        ->io::Result<Option<(Attempt,Context)>> {
        view::current(native,tip,import)?;
        let mut selected=None;
        let mut called=false;
        native.palw_tb1_read_schedule_state(tip,tip,&mut|state|{
            if called{return Err(bad("lease native callback repeated"));}called=true;
            let point=state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
            if point.block!=tip{return Err(io::ErrorKind::WouldBlock.into());}
            let Some(epoch)=CommonVssEpoch::from_state(state)? else{return Ok(())};
            let Some(generation)=successor_generation(state,self.terms.initial_assignment,self.terms.initial_authority,
                epoch.assignment,self.terms.maximum_successor_generations)? else{return Ok(())};
            if epoch.authority_id.is_none(){return Err(bad("lease source requires native key certification"));}
            let source=if generation==0 {self.terms.initial_source_anchor}else{epoch.activated_at};
            let Some(seat)=epoch.keys.iter().position(|key|key_id(key)==self.terms.worker) else{return Ok(())};
            selected=Some((point.daa_score,source,epoch.assignment,epoch.epoch_number,seat));Ok(())
        })?;
        if !called{return Err(io::ErrorKind::WouldBlock.into());}
        let Some((daa,source,assignment,generation,seat))=selected else{return Ok(None)};
        let mut result=None;called=false;
        native.palw_tb1_read_schedule_state(tip,source,&mut|state|{
            if called{return Err(bad("lease source callback repeated"));}called=true;
            let view::lease_source::NativeLeaseSource { epoch, owners, profile, facts, .. } =
                view::lease_source::read(native, params, state, source)?;
            if epoch.assignment!=assignment||epoch.epoch_number!=generation||key_id(&epoch.keys[seat])!=self.terms.worker {
                return Err(bad("lease source role or original key differs"));
            }
            if key_id(&owners[seat])!=self.terms.owner{return Err(bad("lease policy cannot use another owner's Bond"));}
            let Some(lease)=self.terms.from_source(&profile,&facts)? else{return Ok(())};
            let attempt=Attempt{lease,seat:seat as u8};self.terms.check_attempt(&attempt)?;
            result=Some((attempt,Context{daa,owners,workers:epoch.keys}));Ok(())
        })?;
        view::current(native,tip,import)?;
        if !called{return Err(io::ErrorKind::WouldBlock.into());}Ok(result)
    }
    pub(super) fn check_native(&self,native:&dyn ConsensusApi,params:&Params,tip:Hash64,epoch:u64,attempt:&Attempt)->io::Result<Context> {
        let (actual,context)=self.draft_native(native,params,tip,epoch)?.ok_or(io::ErrorKind::WouldBlock)?;
        if actual!=*attempt{return Err(bad("lease consent changes its native receipt, seat or finite policy"));}
        Ok(context)
    }
    pub(super) fn live_context(&self,native:&dyn ConsensusApi,params:&Params,tip:Hash64,epoch:u64,attempt:&Attempt)->io::Result<Option<Context>> {
        let mut accepted=false;
        native.palw_tb1_read_schedule_state(tip,tip,&mut|state|{accepted=state.fast_cycle_lease(attempt.lease.id())?.is_some();Ok(())})?;
        view::current(native,tip,epoch)?;
        if accepted{return Ok(None);}
        let Some((actual,context))=self.draft_native(native,params,tip,epoch)? else{return Ok(None)};
        if actual.lease.role_assignment!=attempt.lease.role_assignment{return Ok(None);}
        if actual!=*attempt{return Err(bad("retained lease changed on the selected native lineage"));}
        self.terms.time(context.daa,false)?;Ok(Some(context))
    }
    pub(super) fn has_current_lease(&self,native:&dyn ConsensusApi,tip:Hash64,epoch:u64,assignment:Hash64)->io::Result<bool> {
        let mut found=None;
        native.palw_tb1_read_schedule_state(tip,tip,&mut|state|{
            found=Some(state.fast_cycle_leases()?.iter().any(|l|l.lease.role_assignment==assignment));Ok(())})?;
        view::current(native,tip,epoch)?;found.ok_or_else(||io::ErrorKind::WouldBlock.into())
    }
}
