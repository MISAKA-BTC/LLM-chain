//! Authenticated minimal replay collector. Receipt previews grant no signing authority.
use super::{funding::{bounded_packet,action_journal},handover_votes,retain_once};
use kaspa_consensus_core::{Hash64,api::ConsensusApi,config::params::Params,
    palw_minimal_review_v1::{self as review,ReplayVerdictV1}};
use std::{io::{self,Read},path::{Path,PathBuf}};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Disposition{Waiting,Ready,Complete,Obsolete}
pub(super) const TAG:&[u8;4]=b"MNR3";
pub(super) const MINER_TAG:&[u8;4]=b"MNM3";
#[derive(serde::Deserialize,borsh::BorshSerialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct Settings{version:u16,genesis:Hash64,profile:Hash64,maximum_packets:u32,maximum_bytes:u64}
#[derive(Clone,borsh::BorshDeserialize,borsh::BorshSerialize)]
pub(super) struct Pending{pub action:Hash64,pub payload:Vec<u8>}
impl Pending{pub(super) fn is_miner(&self)->bool{self.payload.starts_with(review::miner::MINER_ADMISSION_TAG)}}
pub(super) struct Worker{root:PathBuf,id:Hash64,settings:Settings,max_facts:u32,rows:Vec<Pending>,credits:Vec<Vec<u8>>,bytes:u64,cursor:usize,credit_cursor:usize}
fn invalid(s:&str)->io::Error{io::Error::new(io::ErrorKind::InvalidData,s)}
fn hash(b:&[u8])->Hash64{Hash64::from_bytes(*blake2b_simd::blake2b(b).as_array())}
impl Worker{
    pub(super) fn open(root:&Path,params:&Params)->io::Result<Option<Self>>{
        let Some(raw)=bounded_packet(&root.join("minimal-review-collector-v2.json"),4096)? else{return Ok(None)};
        let cfg:Settings=serde_json::from_slice(&raw)?;
        if cfg.version!=2||cfg.genesis!=params.genesis.hash||params.palw_fast_final600.is_none_or(|p|p.id()!=cfg.profile)
            ||cfg.maximum_packets==0||cfg.maximum_packets>4096||cfg.maximum_bytes<review::MAX_APPROVAL_BYTES as u64||cfg.maximum_bytes>64<<20 {
            return Err(invalid("minimal collector needs an adopted profile and finite storage limits"));
        }
        // The payer must name this exact new purpose/configuration ID in its signed fee plan.
        let id=hash(&borsh::to_vec(&(b"MISAKA/minimal-review-collector/v2".as_slice(),params.consensus_params_id(),params.consensus_schedule_id(),&cfg))?);
        let max_facts=params.palw_fast_final600.and_then(|p|p.meter).ok_or_else(||invalid("minimal collector canonical meter unavailable"))?.max_facts_bytes;
        let mut me=Self{root:root.into(),id,settings:cfg,max_facts,rows:Vec::new(),credits:Vec::new(),bytes:0,cursor:0,credit_cursor:0};
        for kind in ["approval","credit"]{
            let mut missing=false;
            for i in 0..me.settings.maximum_packets{
                let limit=if kind=="approval"{me.max_facts as usize+review::MAX_APPROVAL_BYTES+12}else{16<<20};
                let name=format!("minimal-collected-{id}-{kind}-{i}");
                match bounded_packet(&root.join(name),limit)?{
                    Some(raw)=>{
                        if missing{return Err(invalid("SigningStateUncertain: minimal collector journal has a gap"));}
                        me.charge(raw.len())?;
                        if kind=="approval"{
                            let(action,_)=me.identity(&raw)?;
                            if me.rows.iter().any(|p|p.action==action){return Err(invalid("duplicate minimal statement journal"));}
                            me.rows.push(Pending{action,payload:raw});
                        }else{
                            if me.credits.contains(&raw){return Err(invalid("duplicate minimal credit journal"));}
                            me.credits.push(raw);
                        }
                    },None=>missing=true,
                }
            }
        }
        Ok(Some(me))
    }
    fn charge(&mut self,n:usize)->io::Result<()>{
        self.bytes=self.bytes.checked_add(n as u64).filter(|n|*n<=self.settings.maximum_bytes)
            .ok_or_else(||invalid("minimal collector original byte authority exhausted"))?;Ok(())
    }
    pub(super) fn id(&self)->Hash64{self.id}
    fn identity(&self,payload:&[u8])->io::Result<(Hash64,Hash64)>{
        if payload.starts_with(review::miner::MINER_ADMISSION_TAG){
            let body=review::miner::MinimalMinerAdmissionV1::decode(payload,self.max_facts)?;let row=body.unverified_statement()?;
            Ok((row.id(),row.claim))
        }else{let(row,_)=review::decode_approval(payload)?;Ok((row.id(),row.claim))}
    }
    fn miner_disposition(&self,native:&dyn ConsensusApi,tip:Hash64,epoch:u64,payload:&[u8])->io::Result<Disposition>{
        let body=review::miner::MinimalMinerAdmissionV1::decode(payload,self.max_facts)?;
        let row=body.unverified_statement()?;let mut result=None;
        native.palw_tb1_read_schedule_state(tip,tip,&mut|state|{
            if let Some(old)=state.minimal_review_miner_statement(row.claim)?{
                result=Some(if old==body.signed_statement{Disposition::Complete}else{Disposition::Obsolete});return Ok(());
            }
            let Some(scope)=kaspa_consensus_core::palw_fast_worker_v1::minimal_review::owner_scope(state,row.claim)? else{
                result=Some(Disposition::Waiting);return Ok(())};
            if scope.profile!=self.settings.profile||row.miner_operator!=scope.miner_operator||row.result_commitment!=scope.claim
                ||review::miner::verify_miner_work(&body.signed_statement,&scope.owner)?!=row{
                return Err(invalid("owner accounting changes exact Original signing key or result"));
            }
            row.check_node_work(&state.verify_retained_canonical_job_work(row.claim,&body.facts)?)?;
            result=Some(Disposition::Ready);Ok(())
        })?;
        handover_votes::current(native,tip,epoch)?;result.ok_or(io::ErrorKind::WouldBlock.into())
    }
    pub(super) fn disposition(&self,native:&dyn ConsensusApi,tip:Hash64,epoch:u64,payload:&[u8])->io::Result<Disposition>{
        handover_votes::current(native,tip,epoch)?;
        if payload.starts_with(review::miner::MINER_ADMISSION_TAG){return self.miner_disposition(native,tip,epoch,payload)}
        let(row,_)=review::decode_approval(payload)?;
        let mut result=None;
        native.palw_tb1_read_schedule_state(tip,tip,&mut|state|{
            if let Some(old)=state.minimal_review_signed_approval(row.claim,row.role)?{
                result=Some(if old==payload{Disposition::Complete}else{Disposition::Obsolete});return Ok(());
            }
            let Some(set)=state.minimal_review_candidate_set(row.claim)? else{result=Some(Disposition::Waiting);return Ok(())};
            let Some(allocation)=state.minimal_review_allocation(row.claim,row.role)? else{result=Some(Disposition::Waiting);return Ok(())};
            if set.source.profile!=self.settings.profile||!row.matches_source(&set.source)||row.verdict!=ReplayVerdictV1::Matches
                ||allocation.id()!=row.allocation||allocation.position!=row.selected_position||allocation.selected()!=Some(row.panel_id){
                return Err(invalid("minimal approval changes its actual source or assigned role"));
            }
            let candidate=set.candidates.iter().find(|c|c.panel_id==row.panel_id).ok_or_else(||invalid("minimal candidate missing"))?;
            if candidate.operator_id!=row.operator_id||review::verify_approval(payload,&candidate.signing_key)?!=row{
                return Err(invalid("minimal approval changes its selected signer"));
            }
            result=Some(if kaspa_consensus_core::palw_fast_worker_v1::minimal_review::replay_locator(state,row.claim,row.role,row.allocation)?.is_some(){
                Disposition::Ready
            }else{Disposition::Obsolete});Ok(())
        })?;
        handover_votes::current(native,tip,epoch)?;result.ok_or(io::ErrorKind::WouldBlock.into())
    }
    pub(super) fn receive(&mut self,native:&dyn ConsensusApi,tip:Hash64,epoch:u64,header:&[u8;4],stream:&mut impl Read)->io::Result<()>{
        let mut n=[0;4];stream.read_exact(&mut n)?;let n=u32::from_le_bytes(n)as usize;
        let maximum=if header==MINER_TAG{self.max_facts as usize+review::MAX_APPROVAL_BYTES+12}else{review::MAX_APPROVAL_BYTES};
        if n==0||n>maximum{return Err(invalid("oversized minimal statement transport"));}
        let mut payload=vec![0;n];stream.read_exact(&mut payload)?;
        if (header==MINER_TAG)!=payload.starts_with(review::miner::MINER_ADMISSION_TAG){return Err(invalid("minimal transport signing purpose differs"));}
        if self.disposition(native,tip,epoch,&payload)?!=Disposition::Ready{return Ok(());}
        let(action,_)=self.identity(&payload)?;
        if let Some(old)=self.rows.iter().find(|p|p.action==action){
            return if old.payload==payload{Ok(())}else{Err(invalid("minimal approval action changed original bytes"))};
        }
        if self.rows.len()>=self.settings.maximum_packets as usize{return Err(invalid("minimal collector packet authority exhausted"));}
        let new_bytes=self.bytes.checked_add(n as u64).filter(|n|*n<=self.settings.maximum_bytes).ok_or_else(||invalid("minimal collector bytes exhausted"))?;
        retain_once(&self.root,&format!("minimal-collected-{}-approval-{}",self.id,self.rows.len()),&payload)?;
        self.rows.push(Pending{action,payload});self.bytes=new_bytes;Ok(())
    }
    pub(super) fn fundable_packet(&mut self,native:&dyn ConsensusApi,tip:Hash64,epoch:u64)->io::Result<Option<Pending>>{
        if self.rows.is_empty(){return Ok(None)}
        self.cursor%=self.rows.len();let row=self.rows[self.cursor].clone();self.cursor=(self.cursor+1)%self.rows.len();
        Ok((self.disposition(native,tip,epoch,&row.payload)?==Disposition::Ready).then_some(row))
    }
    pub(super) fn poll_credit(&mut self,native:&dyn ConsensusApi,tip:Hash64,epoch:u64)->io::Result<()>{
        if self.rows.is_empty(){return Ok(())}
        self.credit_cursor%=self.rows.len();let(_,claim)=self.identity(&self.rows[self.credit_cursor].payload)?;
        self.credit_cursor=(self.credit_cursor+1)%self.rows.len();
        let mut credit=None;
        native.palw_tb1_read_schedule_state(tip,tip,&mut|state|{
            if let Some(proof)=state.minimal_confirmed_credit(claim)?{credit=Some((proof.original_block(),proof.frame_bytes()?));}Ok(())
        })?;
        let Some((original,frame))=credit else{return Ok(())};
        handover_votes::current(native,tip,epoch)?;
        if !self.credits.contains(&frame){
            if self.credits.len()>=self.settings.maximum_packets as usize{return Err(invalid("minimal credit relay budget exhausted"));}
            let new_bytes=self.bytes.checked_add(frame.len()as u64).filter(|n|*n<=self.settings.maximum_bytes).ok_or_else(||invalid("minimal credit byte budget exhausted"))?;
            retain_once(&self.root,&format!("minimal-collected-{}-credit-{}",self.id,self.credits.len()),&frame)?;
            self.credits.push(frame.clone());self.bytes=new_bytes;
        }
        if action_journal::reserve_worker_send(&self.root,&frame,kaspa_core::time::unix_now())?==action_journal::SendPermit::Ready{
            native.gc2_submit_certificate_v1(original,&frame)?;
        }
        Ok(())
    }
}
