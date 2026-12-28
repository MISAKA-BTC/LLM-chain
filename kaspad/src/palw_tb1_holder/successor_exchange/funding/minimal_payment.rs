//! Separate payer-signed authority for earned minimal-review service payments.
//! Old one-output fee authority cannot authorize these two-output transfers.
mod recovery;
use super::{bounded_packet,invalid};
use misaka_palw_remote::tb1_exposure::resident_authority::SignedPaymentSuccessorsV3 as SignedSuccessors;
use kaspa_consensus_core::{Hash64,config::params::Params,tx::TransactionOutpoint,
    palw_minimal_review_v1::fees::MinimalReviewFeeQuoteV1};
use libcrux_ml_dsa::ml_dsa_87;
use borsh::{BorshDeserialize,BorshSerialize};
use std::{collections::BTreeMap,io,path::Path};
const DOMAIN:&[u8]=b"MISAKA/autonomous-minimal-review-payment-policy/v2";
const MAX_ACTIONS:usize=4096;
const SUCCESSOR_DOMAIN:&[u8]=b"MISAKA/autonomous-minimal-review-payment-successors/v3";
use misaka_palw_remote::tb1_exposure::resident_authority::legacy::{MinimalPaymentTermsV2 as Terms, SignedMinimalPaymentPolicyV2 as Signed};
#[derive(Clone,Debug,PartialEq,Eq,BorshDeserialize,BorshSerialize)]
struct Record{
    action:Hash64,binding:Hash64,offer:Hash64,lease:Hash64,allocation:Hash64,input:TransactionOutpoint,
    input_sompi:u64,service_sompi:u64,fee_sompi:u64,signed_bytes:u64,admitted_daa:u64,
}
pub(super) struct Policy{authority:Hash64, indices:BTreeMap<Hash64,usize>,debits:crate::palw_tb1_holder::fee_scope::Debits,live_inputs:crate::palw_tb1_holder::fee_scope::Lease,terms:Terms,id:Hash64,successors:Option<(u16,super::super::successor_scope::Scope)>,rows:BTreeMap<Hash64,Record>,fees:u64,service:u64,inputs:u64,bytes:u64}
fn hash(b:&[u8])->Hash64{Hash64::from_bytes(*blake2b_simd::blake2b(b).as_array())}
fn hex<const N:usize>(s:&str)->io::Result<[u8;N]>{
    if s.len()!=2*N||!s.bytes().all(|b|b.is_ascii_hexdigit()){return Err(invalid("invalid minimal payment authority key/signature"));}
    let mut out=[0;N];for(i,p)in s.as_bytes().chunks_exact(2).enumerate(){
        let n=|b:u8|if b<=b'9'{b-b'0'}else{b.to_ascii_lowercase()-b'a'+10};out[i]=16*n(p[0])+n(p[1]);
    }Ok(out)
}
impl Policy{
    pub(super) fn open(root:&Path,genesis:Hash64,fee_plan:Hash64,payer:&ml_dsa_87::MLDSA87VerificationKey)->io::Result<Option<Self>>{
        let Some(raw)=bounded_packet(&root.join("autonomous-minimal-review-payments-v2.json"),1<<20)? else{recovery::slots(root,None)?;return Ok(None)};
        let _guard=recovery::writer(root)?;
        let signed:Signed=serde_json::from_slice(&raw)?;signed.terms.check()?;
        let key=ml_dsa_87::MLDSA87VerificationKey::new(hex::<2592>(&signed.verification_key_hex)?);
        if key.as_slice()!=payer.as_slice()||signed.terms.payer!=kaspa_hashes::blake2b_512_address_payload(payer.as_slice())
            ||signed.terms.genesis!=genesis||signed.terms.fee_plan!=fee_plan{return Err(invalid("minimal payment signer, genesis or exact fee plan differs"));}
        let signature=ml_dsa_87::MLDSA87Signature::new(hex::<4627>(&signed.signature_hex)?);
        let body=borsh::to_vec(&signed.terms)?;
        ml_dsa_87::portable::verify(&key,&body,DOMAIN,&signature).map_err(|_|invalid("invalid minimal payment policy signature"))?;
        let id=hash(&[DOMAIN,&body].concat());
        super::super::retain_once(root,&format!("minimal-payment-policy-{id}"),&[body.as_slice(),signature.as_slice()].concat())?;
        let successors=bounded_packet(&root.join("autonomous-minimal-review-payment-successors-v3.json"),32768)?
            .map(|raw|serde_json::from_slice::<SignedSuccessors>(&raw)).transpose()?;
        if let Some(s)=&successors {
            s.terms.scope.validate()?;
            if !matches!(s.terms.version,3|4)||s.terms.genesis!=signed.terms.genesis||s.terms.profile!=signed.terms.profile||s.terms.base_policy!=id {
                return Err(invalid("payment successor scope changes its original finite payer policy"));
            }
            let body=borsh::to_vec(&s.terms)?;
            let signature=ml_dsa_87::MLDSA87Signature::new(hex::<4627>(&s.signature_hex)?);
            ml_dsa_87::portable::verify(&key,&body,SUCCESSOR_DOMAIN,&signature).map_err(|_|invalid("invalid payment successor scope signature"))?;
            super::super::retain_once(root,&format!("minimal-payment-successor-authority-{id}"),&body)?;
        }
        // Keep the original ID and every prior debit; the extension cannot
        // replenish a consumed action, service, input, fee or byte allowance.
        let mut me=Self{authority:hash(&raw),indices:BTreeMap::new(),debits:crate::palw_tb1_holder::fee_scope::Debits::new(genesis,root)?,live_inputs:crate::palw_tb1_holder::fee_scope::Lease::ordinary(genesis, [])?,terms:signed.terms,id,successors:successors.map(|s|(s.terms.version,s.terms.scope)),rows:BTreeMap::new(),fees:0,service:0,inputs:0,bytes:0};
        let limit=me.terms.maximum_actions as usize;
        let count=recovery::slots(root,Some((id,limit)))?;
        let mut groups = Vec::new();
        for i in 0..count{
            let raw=bounded_packet(&root.join(format!("minimal-payment-reservation-{id}-{i}")),2048)?
                .ok_or_else(||invalid("missing minimal payment reservation"))?;
            let row:Record=borsh::from_slice(&raw)?;
            me.check_new(&row)?;
            if me.action(row.offer,row.allocation)!=row.action{return Err(invalid("minimal payment action changed"));}
            recovery::seal(root,id,i,&raw)?;
            groups.push(crate::palw_tb1_holder::fee_scope::Group {
                index: i, record: hash(&raw), inputs: vec![(row.input, row.action, row.binding)],
            });
            me.add(row);
        }
        let ack=recovery::restore(root,&mut me,&mut groups)?;
        me.live_inputs.extend(me.rows.values().map(|row| row.input))?;
        me.debits.book(me.rows.values().map(|r| (r.input, r.action, r.binding)))?;
        me.debits.connect(id, || Ok(groups))?;
        if let Some(ack)=ack {ack.finish()?;}
        Ok(Some(me))
    }
    pub(super) fn inventory_id(&self)->Hash64 { self.id }
    pub(super) fn reload_if_pending(&mut self,root:&Path)->io::Result<()> {
        if !root.join(format!("resident-prepared-v1-{}",self.id)).try_exists()?
            && !root.join(format!("minimal-payment-reservation-{}-{}",self.id,self.rows.len())).try_exists()? {
            return Ok(());
        }
        let bad=||invalid("minimal payment policy changed during append recovery");
        let raw=bounded_packet(&root.join("autonomous-minimal-review-payments-v2.json"),1<<20)?.ok_or_else(bad)?;
        if hash(&raw)!=self.authority {return Err(bad());}
        let signed:Signed=serde_json::from_slice(&raw)?;
        let key=ml_dsa_87::MLDSA87VerificationKey::new(hex::<2592>(&signed.verification_key_hex)?);
        let next=Self::open(root,self.terms.genesis,self.terms.fee_plan,&key)?.ok_or_else(bad)?;
        if self.authority!=next.authority || self.rows.iter().any(|(a,r)|next.rows.get(a)!=Some(r)) {
            return Err(bad());
        }
        *self=next;
        Ok(())
    }
    pub(super) fn check_shared_send(&self, tx: &kaspa_consensus_core::tx::Transaction) -> io::Result<()> {
        for row in self.rows.values().filter(|row|tx.inputs.iter().any(|i|i.previous_outpoint==row.input)){
            self.verify_row(self.debits.directory(),row.action)?;
        }
        self.debits.check_send(tx,|_,binding|Ok(binding))
    }
    pub(super) fn payer(&self) -> Hash64 { self.terms.payer }
    pub(super) fn cap(&self)->u64{self.terms.maximum_fee_per_action_sompi}
    pub(super) fn check_params(&self,params:&Params)->io::Result<()>{self.terms.params(params)}
    pub(super) fn permits(&self,native:&dyn kaspa_consensus_core::api::ConsensusApi,tip:Hash64,epoch:u64,lease:Hash64)->io::Result<bool>{
        if self.terms.leases.contains(&lease){return Ok(true);}
        self.successors.as_ref().map(|(version,s)|s.permits_version(native,tip,epoch,self.terms.profile,lease,*version)).transpose().map(|v|v.unwrap_or(false))
    }
    pub(super) fn source_busy(&self,action:Hash64,input:TransactionOutpoint)->bool{
        self.debits.busy(input, action) || crate::palw_tb1_holder::fee_scope::key_in_use(self.terms.genesis, input)
            || self.rows.values().any(|r|r.action!=action&&r.input==input)
    }
    pub(super) fn action(&self,offer:Hash64,allocation:Hash64)->Hash64{
        hash(&borsh::to_vec(&(DOMAIN,self.id,offer,allocation)).expect("fixed payment action"))
    }
    fn check_new(&self,r:&Record)->io::Result<()>{
        if r.action==Hash64::default()||r.binding==Hash64::default()||r.offer==Hash64::default()||r.allocation==Hash64::default()
            ||r.lease==Hash64::default()||(!self.terms.leases.contains(&r.lease)&&self.successors.is_none())||self.rows.contains_key(&r.action)||self.source_busy(r.action,r.input)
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
    fn add(&mut self,r:Record){self.indices.insert(r.action,self.rows.len());self.fees+=r.fee_sompi;self.service+=r.service_sompi;self.inputs+=r.input_sompi;self.bytes+=r.signed_bytes;self.rows.insert(r.action,r);}
    pub(super) fn reserve(&mut self,root:&Path,params:&Params,lease:Hash64,quote:&MinimalReviewFeeQuoteV1,
        binding:&[u8],prepared:&kaspa_pq_validator_core::palw_carrier::PreparedFeeCarrier,daa:u64,
        native:&dyn kaspa_consensus_core::api::ConsensusApi,tip:Hash64,epoch:u64)->io::Result<Hash64>{
        let _guard=recovery::writer(root)?;
        let raw=bounded_packet(&root.join("autonomous-minimal-review-payments-v2.json"),1<<20)?
            .ok_or_else(||invalid("missing minimal payment policy"))?;
        if self.authority!=hash(&raw){return Err(invalid("minimal payment policy changed"));}
        self.terms.params(params)?;
        if !self.permits(native,tip,epoch,lease)?{return Err(invalid("payment lease is outside its original or explicitly extended native scope"));}
        if daa>self.terms.drain_until_daa||kaspa_hashes::blake2b_512_address_payload(&quote.payer_key)!=self.terms.payer{
            return Err(invalid("minimal payment payer or drain interval changed"));
        }
        let action=self.action(quote.instruction.offer,quote.instruction.allocation);
        let mut row=Record{action,binding:hash(binding),offer:quote.instruction.offer,lease,allocation:quote.instruction.allocation,
            input:quote.input,input_sompi:quote.input_amount,service_sompi:quote.service_sompi,fee_sompi:quote.transaction_fee_sompi,
            signed_bytes:(borsh::to_vec(prepared.unsigned_transaction())?.len()+3+4628+3+2592)as u64,admitted_daa:daa};
        if let Some(old)=self.rows.get(&action){row.admitted_daa=old.admitted_daa;
            self.verify_row(root,action)?;
            return if &row==old{Ok(action)}else{Err(invalid("SigningStateUncertain: minimal payment changes original reserved envelope"))};
        }
        self.check_new(&row)?;
        self.live_inputs.extend([row.input])?;
        let bytes = borsh::to_vec(&row)?;
        let index=self.rows.len();
        if bounded_packet(&root.join(format!("minimal-payment-reservation-{}-{index}",self.id)),2048)?.is_some()
            || bounded_packet(&root.join(format!("minimal-payment-commit-v1-{}-{index}",self.id)),64)?.is_some(){
            return Err(invalid("stale minimal payment cursor"));
        }
        let append=self.debits.book_group(crate::palw_tb1_holder::fee_scope::Group {
            index: self.rows.len(), record: hash(&bytes), inputs: vec![(row.input, row.action, row.binding)],
        },&bytes,crate::palw_tb1_holder::fee_scope::Attachments::Minimal)?;
        super::super::retain_once(root,&format!("minimal-payment-reservation-{}-{}",self.id,self.rows.len()),&bytes)?;
        recovery::seal(root,self.id,index,&bytes)?;
        append.finish()?;
        self.add(row);Ok(action)
    }
}
