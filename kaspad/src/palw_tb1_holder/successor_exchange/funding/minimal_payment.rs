//! Separate payer-signed authority for earned minimal-review service payments.
//! Old one-output fee authority cannot authorize these two-output transfers.
use super::{bounded_packet,invalid};
use kaspa_consensus_core::{Hash64,config::params::Params,tx::TransactionOutpoint,
    palw_minimal_review_v1::fees::MinimalReviewFeeQuoteV1};
use libcrux_ml_dsa::ml_dsa_87;
use borsh::{BorshDeserialize,BorshSerialize};
use std::{collections::BTreeMap,io,path::Path};
const DOMAIN:&[u8]=b"MISAKA/autonomous-minimal-review-payment-policy/v2";
const MAX_ACTIONS:usize=4096;
#[derive(serde::Deserialize,serde::Serialize,BorshDeserialize,BorshSerialize)]
#[serde(deny_unknown_fields)]
struct Terms{
    version:u16,genesis:Hash64,network:Hash64,consensus_params:kaspa_hashes::Hash,consensus_schedule:kaspa_hashes::Hash,
    profile:Hash64,payer:Hash64,fee_plan:Hash64,leases:Vec<Hash64>,not_before_daa:u64,expires_daa:u64,drain_until_daa:u64,
    maximum_actions:u32,maximum_fee_per_action_sompi:u64,maximum_total_fees_sompi:u64,maximum_service_sompi:u64,
    maximum_reserved_input_sompi:u64,maximum_signed_bytes:u64,maximum_retry_bytes:u64,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Signed{terms:Terms,verification_key_hex:String,signature_hex:String}
#[derive(Clone,Debug,PartialEq,Eq,BorshDeserialize,BorshSerialize)]
struct Record{
    action:Hash64,binding:Hash64,offer:Hash64,lease:Hash64,allocation:Hash64,input:TransactionOutpoint,
    input_sompi:u64,service_sompi:u64,fee_sompi:u64,signed_bytes:u64,admitted_daa:u64,
}
pub(super) struct Policy{terms:Terms,id:Hash64,rows:BTreeMap<Hash64,Record>,fees:u64,service:u64,inputs:u64,bytes:u64,pub cursor:Option<Hash64>}
fn hash(b:&[u8])->Hash64{Hash64::from_bytes(*blake2b_simd::blake2b(b).as_array())}
fn hex<const N:usize>(s:&str)->io::Result<[u8;N]>{
    if s.len()!=2*N||!s.bytes().all(|b|b.is_ascii_hexdigit()){return Err(invalid("invalid minimal payment authority key/signature"));}
    let mut out=[0;N];for(i,p)in s.as_bytes().chunks_exact(2).enumerate(){
        let n=|b:u8|if b<=b'9'{b-b'0'}else{b.to_ascii_lowercase()-b'a'+10};out[i]=16*n(p[0])+n(p[1]);
    }Ok(out)
}
impl Terms{
    fn check(&self)->io::Result<()>{
        if self.version!=2||self.genesis==Hash64::default()||self.network==Hash64::default()||self.profile==Hash64::default()
            ||self.payer==Hash64::default()||self.fee_plan==Hash64::default()||self.leases.is_empty()||self.leases.len()>512
            ||self.leases.iter().enumerate().any(|(i,id)|*id==Hash64::default()||self.leases[..i].contains(id))
            ||self.not_before_daa>=self.expires_daa||self.expires_daa>self.drain_until_daa||self.drain_until_daa==u64::MAX
            ||self.maximum_actions==0||self.maximum_actions as usize>MAX_ACTIONS||self.maximum_fee_per_action_sompi==0
            ||self.maximum_fee_per_action_sompi>self.maximum_total_fees_sompi||self.maximum_service_sompi==0
            ||self.maximum_service_sompi.checked_add(self.maximum_total_fees_sompi).is_none_or(|n|n>=self.maximum_reserved_input_sompi)
            ||self.maximum_signed_bytes==0||self.maximum_signed_bytes.checked_mul(5).is_none_or(|n|n>self.maximum_retry_bytes){
            return Err(invalid("minimal payment authority lacks exact finite leases, money, clock or byte limits"));
        }Ok(())
    }
    fn params(&self,p:&Params)->io::Result<()>{
        self.check()?;
        let network=kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(p.net.to_string().as_bytes(),Some(p.genesis.hash));
        if self.genesis!=p.genesis.hash||self.network!=network||self.consensus_params!=p.consensus_params_id()
            ||self.consensus_schedule!=p.consensus_schedule_id()||p.palw_fast_final600.is_none_or(|f|f.id()!=self.profile){
            return Err(invalid("minimal payment authority changes adopted native profile"));
        }Ok(())
    }
}
impl Policy{
    pub(super) fn open(root:&Path,genesis:Hash64,fee_plan:Hash64,payer:&ml_dsa_87::MLDSA87VerificationKey)->io::Result<Option<Self>>{
        let Some(raw)=bounded_packet(&root.join("autonomous-minimal-review-payments-v2.json"),1<<20)? else{return Ok(None)};
        let signed:Signed=serde_json::from_slice(&raw)?;signed.terms.check()?;
        let key=ml_dsa_87::MLDSA87VerificationKey::new(hex::<2592>(&signed.verification_key_hex)?);
        if key.as_slice()!=payer.as_slice()||signed.terms.payer!=kaspa_hashes::blake2b_512_address_payload(payer.as_slice())
            ||signed.terms.genesis!=genesis||signed.terms.fee_plan!=fee_plan{return Err(invalid("minimal payment signer, genesis or exact fee plan differs"));}
        let signature=ml_dsa_87::MLDSA87Signature::new(hex::<4627>(&signed.signature_hex)?);
        let body=borsh::to_vec(&signed.terms)?;
        ml_dsa_87::portable::verify(&key,&body,DOMAIN,&signature).map_err(|_|invalid("invalid minimal payment policy signature"))?;
        let id=hash(&[DOMAIN,&body].concat());
        super::super::retain_once(root,&format!("minimal-payment-policy-{id}"),&[body.as_slice(),signature.as_slice()].concat())?;
        let mut me=Self{terms:signed.terms,id,rows:BTreeMap::new(),fees:0,service:0,inputs:0,bytes:0,cursor:None};
        let mut missing=false;
        for i in 0..me.terms.maximum_actions{
            match bounded_packet(&root.join(format!("minimal-payment-reservation-{id}-{i}")),2048)?{
                Some(raw)=>{if missing{return Err(invalid("SigningStateUncertain: minimal payment journal has a gap"));}
                    let row:Record=borsh::from_slice(&raw)?;me.check_new(&row)?;me.add(row);},None=>missing=true,
            }
        }
        Ok(Some(me))
    }
    pub(super) fn cap(&self)->u64{self.terms.maximum_fee_per_action_sompi}
    pub(super) fn check_params(&self,params:&Params)->io::Result<()>{self.terms.params(params)}
    pub(super) fn permits(&self,lease:Hash64)->bool{self.terms.leases.contains(&lease)}
    pub(super) fn source_busy(&self,action:Hash64,input:TransactionOutpoint)->bool{
        self.rows.values().any(|r|r.action!=action&&r.input==input)
    }
    pub(super) fn action(&self,offer:Hash64,allocation:Hash64)->Hash64{
        hash(&borsh::to_vec(&(DOMAIN,self.id,offer,allocation)).expect("fixed payment action"))
    }
    fn check_new(&self,r:&Record)->io::Result<()>{
        if r.action==Hash64::default()||r.binding==Hash64::default()||r.offer==Hash64::default()||r.allocation==Hash64::default()
            ||!self.permits(r.lease)||self.rows.contains_key(&r.action)||self.source_busy(r.action,r.input)
            ||!(self.terms.not_before_daa..self.terms.expires_daa).contains(&r.admitted_daa)
            ||self.rows.len()>=self.terms.maximum_actions as usize||r.fee_sompi==0||r.fee_sompi>self.cap()
            ||r.service_sompi==0||r.fee_sompi.checked_add(r.service_sompi).is_none_or(|n|n>=r.input_sompi)||r.signed_bytes==0
            ||self.fees.checked_add(r.fee_sompi).is_none_or(|n|n>self.terms.maximum_total_fees_sompi)
            ||self.service.checked_add(r.service_sompi).is_none_or(|n|n>self.terms.maximum_service_sompi)
            ||self.inputs.checked_add(r.input_sompi).is_none_or(|n|n>self.terms.maximum_reserved_input_sompi)
            ||self.bytes.checked_add(r.signed_bytes).is_none_or(|n|n>self.terms.maximum_signed_bytes){
            return Err(invalid("minimal payment exceeds original finite monetary authority"));
        }Ok(())
    }
    fn add(&mut self,r:Record){self.fees+=r.fee_sompi;self.service+=r.service_sompi;self.inputs+=r.input_sompi;self.bytes+=r.signed_bytes;self.rows.insert(r.action,r);}
    pub(super) fn reserve(&mut self,root:&Path,params:&Params,lease:Hash64,quote:&MinimalReviewFeeQuoteV1,
        binding:&[u8],prepared:&kaspa_pq_validator_core::palw_carrier::PreparedFeeCarrier,daa:u64)->io::Result<Hash64>{
        self.terms.params(params)?;
        if daa>self.terms.drain_until_daa||kaspa_hashes::blake2b_512_address_payload(&quote.payer_key)!=self.terms.payer{
            return Err(invalid("minimal payment payer or drain interval changed"));
        }
        let action=self.action(quote.instruction.offer,quote.instruction.allocation);
        let mut row=Record{action,binding:hash(binding),offer:quote.instruction.offer,lease,allocation:quote.instruction.allocation,
            input:quote.input,input_sompi:quote.input_amount,service_sompi:quote.service_sompi,fee_sompi:quote.transaction_fee_sompi,
            signed_bytes:(borsh::to_vec(prepared.unsigned_transaction())?.len()+3+4628+3+2592)as u64,admitted_daa:daa};
        if let Some(old)=self.rows.get(&action){row.admitted_daa=old.admitted_daa;
            return if &row==old{Ok(action)}else{Err(invalid("SigningStateUncertain: minimal payment changes original reserved envelope"))};
        }
        self.check_new(&row)?;
        super::super::retain_once(root,&format!("minimal-payment-reservation-{}-{}",self.id,self.rows.len()),&borsh::to_vec(&row)?)?;
        self.add(row);Ok(action)
    }
}
