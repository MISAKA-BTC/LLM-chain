//! D-only loss for explicitly signed GC2 contracts. The original award and
//! source remain immutable; neither this receipt nor a worker refutation grants
//! a new Panel/BFT payment or changes already issued POSITION.
mod replay;
pub(in crate::palw_state_v2) use replay::LossEdge;
use super::*;
use super::maturity_receipt::{claim_key, MATURE, TERMINAL, PRICE};
use super::maturity_progress::MaturitySearch;
use super::super::gc2_original_receipt::{forfeiture_contract,consumption_matches_source,Gc2ForfeitureAuthorization};
use crate::{
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_tb1::qf1_terminal_carrier::Qf1RefutationReceipt,
    tx::{TransactionOutpoint,UtxoEntry},
    palw_native_resource_v1::{NativeWireReaderV1,NativeWireScanV1,NativeWireShapeV1},
};
use sha3::{Digest,Sha3_512};
use std::io::{self,Read};

pub(super) const PREFIX:&[u8]=b"MOE3/v5/worker-forfeit";
pub(super) const RECEIPT:&[u8]=b"MOE3/v5/worker-forfeit/";
pub(super) const TOTAL_D:&[u8]=b"MOE3/v5/worker-forfeit-total";
pub(super) const RECEIPT_MAX_BYTES:usize=578;
pub(super) const LOSS_REMAINDER:&[u8]=b"MISAKA/MOE3/worker-forfeit-remainder/v1";
const AUTHORITY_DOMAIN:&[u8]=b"MISAKA/MOE3/worker-forfeit-authority/v1";
const REFUTATION_DOMAIN:&[u8]=b"MISAKA/MOE3/worker-forfeit-refutation/v1";

fn invalid(why:&'static str)->io::Error{io::Error::new(io::ErrorKind::InvalidData,why)}
fn raw<'a>(route:&'a PalwKernelRouteStateV1,key:&[u8])->Option<&'a [u8]>{
    route.aux.get(&(TABLE,key.to_vec())).map(Vec::as_slice)
}
pub(super) fn authority_digest(a:&Gc2ForfeitureAuthorization)->Hash64{
    let wire=borsh::to_vec(&(a.claim,a.protocol_profile,a.rules_id,a.from_daa,a.registration_id,
        a.execution_anchor,a.original_block,a.open_daa,a.slot,a.reservation)).expect("fixed forfeiture authority encodes");
    Hash64::from_bytes(Sha3_512::new().chain_update(AUTHORITY_DOMAIN).chain_update(wire).finalize().into())
}
fn refutation_digest(r:&Qf1RefutationReceipt)->Hash64{
    let wire=borsh::to_vec(r).expect("fixed refutation encodes");
    Hash64::from_bytes(Sha3_512::new().chain_update(REFUTATION_DOMAIN).chain_update(wire).finalize().into())
}
fn remainder(domain:&[u8],claim:Hash64,input:TransactionOutpoint,amount:u64,debit:u64)
    ->Result<Option<(TransactionOutpoint,u64)>,&'static str>{
    if debit==0 || debit>amount{return Err("forfeiture debit is empty or exceeds its source")}
    Ok(super::market_expiry::remainder(domain,input,claim,amount,debit))
}

/// The source/award/GC2 marker and first Court receipt are authenticated again on
/// restoration. Their domain-separated digests keep this fixed record bounded.
#[derive(Clone,Debug,PartialEq,Eq,borsh::BorshSerialize,borsh::BorshDeserialize)]
pub(super) struct ForfeitureReceipt{
    pub version:u8,
    pub protocol_profile:Hash64,
    pub rules_id:Hash64,
    pub authorization:Hash64,
    pub award:Hash64,
    pub refutation:Hash64,
    pub at:Hash64,
    pub daa:u64,
    pub input:TransactionOutpoint,
    pub input_amount:u64,
    pub input_utxo_daa:u64,
    pub source_daa:u64,
    pub worker_d:u64,
    pub residual_market:u64,
    pub remainder:Option<(TransactionOutpoint,u64)>,
}
impl ForfeitureReceipt{
    pub(super) fn read(route:&PalwKernelRouteStateV1,claim:Hash64)->Result<Option<Self>,&'static str>{
        let Some(bytes)=raw(route,&claim_key(RECEIPT,claim)) else{return Ok(None)};
        if bytes.len()!=502 && bytes.len()!=RECEIPT_MAX_BYTES{return Err("invalid worker forfeiture receipt length")}
        let value:Self=borsh::from_slice(bytes).map_err(|_|"malformed worker forfeiture receipt")?;
        if value.version!=1{return Err("unknown worker forfeiture receipt version")}
        Ok(Some(value))
    }
    pub(super) fn create(authority:&Gc2ForfeitureAuthorization,refuted:&Qf1RefutationReceipt,
        award:&AwardReceipt,funding:&IssuedFunding,at:Hash64,daa:u64,entry:&UtxoEntry)->Result<Self,&'static str>{
        let worker_d=award.purchase.checked_sub(award.lp_cash).ok_or("worker D is not purchase minus LP purchase")?;
        let residual_market=award.lp_cash.checked_mul(2).ok_or("retained LP legs overflow")?;
        Ok(Self{version:1,protocol_profile:authority.protocol_profile,rules_id:authority.rules_id,
            authorization:authority_digest(authority),award:award.block,refutation:refutation_digest(refuted),
            at,daa,input:funding.outpoint,input_amount:funding.output_value,input_utxo_daa:entry.block_daa_score,
            source_daa:funding.source_daa,worker_d,residual_market,
            remainder:remainder(LOSS_REMAINDER,authority.claim,funding.outpoint,funding.output_value,worker_d)?})
    }
    // A bounded maturity cursor may debit later than the Court decision.
    // Retained headers strengthen the check, while pruned history still
    // authenticates the complete first-refutation receipt by its digest.
    fn check_decision(&self, first:&Qf1RefutationReceipt, decision_daa:Option<u64>)->Result<(),&'static str>{
        if self.refutation!=refutation_digest(first)
            || decision_daa.is_some_and(|at|at>self.daa || (first.decision==self.at && at!=self.daa)){
            return Err("worker forfeiture differs from its Court decision or predates it");
        }
        Ok(())
    }
    fn check(&self,claim:Hash64,authority:&Gc2ForfeitureAuthorization,refuted:&Qf1RefutationReceipt,
        locked:&LockedAward,award:&AwardReceipt,funding:&IssuedFunding)->Result<(),&'static str>{
        self.check_decision(refuted,None)?;
        let worker=award.purchase.checked_sub(award.lp_cash).ok_or("invalid original worker leg")?;
        let lp=award.lp_cash.checked_mul(2).ok_or("original LP remainder overflows")?;
        if self.version!=1 || authority.claim!=claim || authority.reservation!=award.reservation
            || authority.open_daa<authority.from_daa || self.daa<authority.from_daa || self.daa<authority.open_daa
            || funding.source_daa<authority.open_daa || self.daa<locked.award_daa || self.at==award.block || self.at==Hash64::default()
            || self.protocol_profile!=authority.protocol_profile || self.rules_id!=authority.rules_id
            || self.authorization!=authority_digest(authority)
            || self.award!=award.block || self.input!=funding.outpoint || self.input_amount!=funding.output_value
            || self.source_daa!=funding.source_daa || self.worker_d!=worker || self.residual_market!=lp
            || funding.expiry_close_slot.is_some_and(|pair|pair!=(authority.execution_anchor,authority.slot))
            || self.remainder!=remainder(LOSS_REMAINDER,claim,self.input,self.input_amount,worker)?{
            return Err("worker forfeiture differs from original signed custody");
        }
        Ok(())
    }
}

pub(super) struct ForfeitureOpening{
    pub loss:ForfeitureReceipt,
    pub reference:Moe2AwardReference,
    pub current:Option<(TransactionOutpoint,u64)>,
}

/// Pure route validation is shared by normal execution and pruned snapshots.
/// The original AwardReceipt is not rewritten to pretend that a market filled.
pub(super) fn opening(route:&PalwKernelRouteStateV1,claim:Hash64,locked:&LockedAward,
    award:&AwardReceipt,funding:&IssuedFunding)->Result<Option<ForfeitureOpening>,&'static str>{
    let Some(loss)=ForfeitureReceipt::read(route,claim)? else{return Ok(None)};
    for key in [claim_key(MATURE,claim),claim_key(TERMINAL,claim),claim_key(PRICE,claim),
        MaturitySearch::key(claim),super::maturity_receipt::debit_key(claim,0),
        super::maturity_receipt::debit_key(claim,1),super::maturity_receipt::debit_key(claim,2),
        claim_key(super::market_expiry::BURN,claim)]{
        if raw(route,&key).is_some(){return Err("worker forfeiture conflicts with an existing economic release")}
    }
    award.check_conservation()?;
    locked.check(route,claim,award,funding)?;
    let (authority,source)=forfeiture_contract(route,claim).map_err(|_|"invalid signed GC2 forfeiture source")?
        .ok_or("worker forfeiture has no original GC2 consent")?;
    let refuted=super::super::qf1_terminal_court::checked_first_refutation(route,claim)?.ok_or("worker forfeiture has no authenticated first refutation")?;
    loss.check(claim,&authority,&refuted,locked,award,funding)?;
    let current=loss.remainder;
    let kept=locked.output_remainder.checked_add(award.panel).and_then(|n|n.checked_add(award.bft))
        .and_then(|n|n.checked_add(loss.residual_market))
        .ok_or("forfeited source retained rights overflow")?;
    if current.map_or(0,|(_,amount)|amount)!=kept{return Err("forfeiture does not conserve LP/service/fee custody")}
    let reference=Moe2AwardReference{claim,attempt:funding.attempt,close:authority.execution_anchor,
        slot:authority.slot,reservation:award.reservation};
    if !consumption_matches_source(route,&source,reference,award.work)
        .map_err(|_|"invalid forfeiture full-width attempt binding")? {
        return Err("forfeiture receipt lost its consumed attempt owner");
    }
    Ok(Some(ForfeitureOpening{loss,reference,current}))
}

pub(crate) fn is_terminal(route:&PalwKernelRouteStateV1,claim:Hash64)->bool{
    raw(route,&claim_key(RECEIPT,claim)).is_some()
}

pub(crate) fn scan_row<R:Read>(key:&[u8],frame:&mut NativeWireReaderV1<R>)
    ->Option<io::Result<NativeWireShapeV1>>{
    if !key.starts_with(PREFIX){return None}
    Some((||{
        frame.step()?;
        if key==TOTAL_D{return u128::scan_native_wire_v1(frame)}
        let header=if key.strip_prefix(RECEIPT).is_some_and(|id|id.len()==64){501}
            else{return Err(invalid("unknown worker forfeiture row"))};
        if frame.byte()?!=1{return Err(invalid("unknown worker forfeiture codec version"))}
        frame.skip(header-1)?;
        let shape=<Option<(TransactionOutpoint,u64)>>::scan_native_wire_v1(frame)?;
        if frame.remaining()!=0{return Err(invalid("trailing worker forfeiture bytes"))}
        Ok(shape)
    })())
}

fn total(route:&PalwKernelRouteStateV1,key:&[u8])->Result<u128,&'static str>{
    let Some(bytes)=raw(route,key) else{return Ok(0)};
    if bytes.len()!=16{return Err("invalid forfeiture total length")}
    borsh::from_slice(bytes).map_err(|_|"malformed forfeiture total")
}
pub(crate) fn check_snapshot(route:&PalwKernelRouteStateV1)->io::Result<()>{
    let mut worker_total=0u128;
    for ((_,key),value) in route.aux.range((TABLE,PREFIX.to_vec())..)
        .take_while(|((table,key),_)|*table==TABLE && key.starts_with(PREFIX)){
        let mut reader=NativeWireReaderV1::new(value.as_slice(),value.len() as u64);
        scan_row(key,&mut reader).ok_or_else(||invalid("unknown forfeiture namespace"))??;
        if reader.remaining()!=0{return Err(invalid("trailing forfeiture row"))}
        if key==TOTAL_D{continue}
        let suffix=key.strip_prefix(RECEIPT).ok_or_else(||invalid("unknown forfeiture Claim key"))?;
        let claim=Hash64::from_bytes(suffix.try_into().map_err(|_|invalid("invalid forfeiture Claim length"))?);
        let locked_raw=raw(route,&row(b'L',claim.as_byte_slice())).ok_or_else(||invalid("orphan worker forfeiture"))?;
        let locked=LockedAward::decode_bounded(locked_raw,locked_raw.len()).map_err(invalid)?;
        let award:AwardReceipt=route.aux_row(TABLE,&row(b'r',claim.as_byte_slice())).ok_or_else(||invalid("missing forfeiture award"))?;
        let funding:IssuedFunding=route.aux_row(TABLE,&row(b'U',claim.as_byte_slice())).ok_or_else(||invalid("missing forfeiture source"))?;
        let value=opening(route,claim,&locked,&award,&funding).map_err(invalid)?.ok_or_else(||invalid("missing forfeiture opening"))?;
        worker_total=worker_total.checked_add(u128::from(value.loss.worker_d)).ok_or_else(||invalid("forfeiture total overflows"))?;
    }
    if total(route,TOTAL_D).map_err(invalid)?!=worker_total{
        return Err(invalid("forfeiture totals differ from actual source debits"));
    }
    Ok(())
}

impl PalwChainStateV2{
    pub fn moe3_total_worker_forfeit(&self)->Result<u128,PalwStateV2Error>{
        self.kernel_route.as_ref().map_or(Ok(0),|r|total(r,TOTAL_D).map_err(PalwStateV2Error::DeltaMismatch))
    }
    pub(super) fn check_worker_forfeiture_headers(&self,claim:Hash64,
        mut header:impl FnMut(Hash64)->Result<Option<u64>,PalwStateV2Error>)->Result<(),PalwStateV2Error>{
        let bad=PalwStateV2Error::DeltaMismatch;
        let route=self.kernel_route.as_ref().ok_or(bad("missing forfeiture state"))?;
        let Some(loss)=ForfeitureReceipt::read(route,claim).map_err(bad)? else{return Ok(())};
        let first=super::super::qf1_terminal_court::checked_first_refutation(route,claim).map_err(bad)?
            .ok_or(bad("worker forfeiture lacks the selected Court receipt"))?;
        let debit_daa=header(loss.at)?;
        let decision_daa=if first.decision==loss.at{debit_daa}else{header(first.decision)?};
        loss.check_decision(&first,decision_daa).map_err(bad)?;
        if self.last_point().is_none_or(|p|loss.daa>p.daa_score) || debit_daa.is_some_and(|daa|daa!=loss.daa){
            return Err(bad("worker forfeiture clock differs from restored state"));
        }
        Ok(())
    }
    pub(super) fn check_worker_forfeiture_utxo(&self,claim:Hash64,genesis:Hash64,
        mut lookup:impl FnMut(TransactionOutpoint)->Option<UtxoEntry>)->Result<bool,PalwStateV2Error>{
        let bad=PalwStateV2Error::DeltaMismatch;
        let route=self.kernel_route.as_ref().ok_or(bad("missing forfeiture UTXO state"))?;
        let Some(loss)=ForfeitureReceipt::read(route,claim).map_err(bad)? else{return Ok(false)};
        let locked_raw=raw(route,&row(b'L',claim.as_byte_slice())).ok_or(bad("missing forfeiture custody"))?;
        let locked=LockedAward::decode_bounded(locked_raw,MAX_DEFERRED_AWARD_CUSTODY_BYTES).map_err(bad)?;
        let award=self.moe3_award_receipt(claim).ok_or(bad("missing forfeiture award"))?;
        let funding=self.moe3_issued_funding(claim).ok_or(bad("missing forfeiture funding"))?;
        let view=opening(route,claim,&locked,&award,&funding).map_err(bad)?.ok_or(bad("missing forfeiture opening"))?;
        locked.check_service_plan(self,claim,&award,&funding).map_err(bad)?;
        super::restored_funding::reject_stale_changes(claim,&award,&funding,&locked,view.current,&mut lookup)?;
        if lookup(loss.input).is_some(){return Err(bad("forfeited original source remains spendable"))}
        if let Some((outpoint,amount))=view.current{
            let entry=lookup(outpoint).ok_or(bad("missing forfeiture custody remainder"))?;
            if !entry.is_coinbase || entry.amount!=amount || entry.block_daa_score!=loss.input_utxo_daa
                || entry.script_public_key!=deferred_source_script(genesis,view.reference){
                return Err(bad("forfeiture remainder changed retained source terms"));
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
pub(super) mod tests{
    use super::*;
    use crate::palw_tb1::qf1_terminal_carrier::Qf1FilingSource;
    use crate::palw_state_v2::moe3_award::maturity_receipt::restore_tests::fixture;
    use crate::utxo::{utxo_collection::UtxoCollection,utxo_diff::UtxoDiff,utxo_view::{UtxoView,UtxoViewComposition}};
    use crate::muhash::MuHashExtensions;
    use kaspa_muhash::MuHash;

    fn loss_fixture(expiry:bool)->(Hash64,LockedAward,AwardReceipt,IssuedFunding,Gc2ForfeitureAuthorization,Qf1RefutationReceipt,UtxoEntry,ForfeitureReceipt){
        let (_,claim,locked,award,funding,_)=fixture(expiry);
        let h=Hash64::from_u64_word;
        let authorization=Gc2ForfeitureAuthorization{claim,protocol_profile:h(31),rules_id:h(32),from_daa:9,
            registration_id:h(33),execution_anchor:h(7),original_block:h(34),open_daa:10,slot:2,reservation:award.reservation};
        let refuted=Qf1RefutationReceipt{case:h(35),decision:h(36),verdict_marker:[37;64],
            filing:Qf1FilingSource{transaction:h(38),funding:Some((TransactionOutpoint::new(h(39),0),h(40)))}};
        let reference=Moe2AwardReference{claim,attempt:funding.attempt,close:h(7),slot:2,reservation:award.reservation};
        let entry=UtxoEntry::new(funding.output_value,deferred_source_script(h(41),reference),12,true);
        let loss=ForfeitureReceipt::create(&authorization,&refuted,&award,&funding,h(42),100,&entry).unwrap();
        (claim,locked,award,funding,authorization,refuted,entry,loss)
    }

    #[test]
    fn worker_forfeiture_rebinds_the_first_court_case_and_never_predates_its_decision(){
        let (_,_,_,_,_,first,_,loss)=loss_fixture(true);
        for daa in [None, Some(loss.daa-1), Some(loss.daa)] {
            loss.check_decision(&first,daa).unwrap();
        }
        assert!(loss.check_decision(&first,Some(loss.daa+1)).is_err());
        let mut other=first;
        other.case=Hash64::from_u64_word(301);
        assert!(loss.check_decision(&other,None).is_err());
        let mut same=loss.clone();
        same.at=first.decision;
        assert!(same.check_decision(&first,Some(loss.daa-1)).is_err());
        same.check_decision(&first,Some(loss.daa)).unwrap();
    }

    #[test]
    fn worker_forfeiture_burns_d_only_and_preserves_lp_service_fee_and_original_bytes(){
        let (claim,locked,award,funding,authority,refuted,_,loss)=loss_fixture(true);
        let original=borsh::to_vec(&award).unwrap();
        loss.check(claim,&authority,&refuted,&locked,&award,&funding).unwrap();
        assert_eq!((loss.worker_d,loss.residual_market,loss.remainder.unwrap().1),(50,40,57));
        assert_eq!(loss.remainder.unwrap().1,award.lp_cash*2+award.panel+award.bft+locked.output_remainder);
        assert_eq!(borsh::to_vec(&award).unwrap(),original);
        assert!(!award.bft_paid && award.market_terminal.is_none() && award.miner_atoms==0);
        assert_eq!((loss.source_daa,loss.input_utxo_daa),(11,12));
        let mut oversized=loss.clone();oversized.worker_d=award.purchase;
        assert!(oversized.check(claim,&authority,&refuted,&locked,&award,&funding).is_err());
        let mut other_authority=authority;other_authority.rules_id=Hash64::from_u64_word(99);
        assert!(loss.check(claim,&other_authority,&refuted,&locked,&award,&funding).is_err());
    }

    #[test]
    fn worker_forfeiture_deadline_does_not_grant_lp_or_service_burn(){
        for original_v2 in [false,true]{
            let (claim,locked,award,funding,authority,refuted,entry,_)=loss_fixture(original_v2);
            let late=ForfeitureReceipt::create(&authority,&refuted,&award,&funding,Hash64::from_u64_word(43),
                award.deadline+1,&entry).unwrap();
            late.check(claim,&authority,&refuted,&locked,&award,&funding).unwrap();
            assert_eq!((late.worker_d,late.residual_market,late.remainder.unwrap().1),(50,40,57));
            let mut invented_lp_expiry=NativeWireReaderV1::new(&[][..],0);
            assert!(scan_row(&claim_key(b"MOE3/v5/worker-forfeit-expiry/",claim),&mut invented_lp_expiry).unwrap().is_err());
        }
    }

    #[test]
    fn worker_forfeiture_outpoint_is_nonce_independent_and_codec_is_bounded(){
        let (claim,_,award,funding,authority,refuted,entry,loss)=loss_fixture(true);
        let alternate=ForfeitureReceipt::create(&authority,&refuted,&award,&funding,Hash64::from_u64_word(999),100,&entry).unwrap();
        assert_ne!(loss.at,alternate.at);assert_eq!(loss.remainder,alternate.remainder);
        for (key,bytes,size) in [(claim_key(RECEIPT,claim),borsh::to_vec(&loss).unwrap(),RECEIPT_MAX_BYTES)]{
            assert_eq!(bytes.len(),size);
            let scan=|bytes:&[u8]|{
                let mut f=NativeWireReaderV1::new(bytes,bytes.len() as u64);
                scan_row(&key,&mut f).unwrap().is_ok() && f.remaining()==0
            };
            assert!(scan(&bytes));assert!(!scan(&bytes[..bytes.len()-1]));
            let mut future=bytes;future[0]=2;assert!(!scan(&future));
        }
    }

    #[test]
    fn worker_forfeiture_requires_original_consent_and_does_not_upgrade_old_l(){
        let (mut route,claim,locked,award,funding,_)=fixture(true);
        let (_,_,_,_,_,_,_,loss)=loss_fixture(true);
        route.aux.insert((TABLE,claim_key(RECEIPT,claim)),borsh::to_vec(&loss).unwrap());
        assert!(opening(&route,claim,&locked,&award,&funding).is_err());
        assert!(check_snapshot(&route).is_err());
    }

    #[test]
    fn worker_forfeiture_uses_one_exact_utxo_effect_and_reorg(){
        let (_,_,_,funding,_,_,entry,loss)=loss_fixture(true);
        let (out,amount)=loss.remainder.unwrap();
        let kept=UtxoEntry::new(amount,entry.script_public_key.clone(),entry.block_daa_score,true);
        let mut base=UtxoCollection::default();base.insert(funding.outpoint,entry.clone());
        let mut diff=UtxoDiff::default();
        let mut hash=MuHash::from_utxo(&funding.outpoint,&entry);
        let original=hash.clone().finalize();
        let effect=||super::super::maturity::DeferredSourceDebit::from_custody(funding.outpoint,entry.clone(),Some((out,kept.clone())));
        effect().stage(&base,&mut diff,&mut hash).unwrap();
        assert_eq!((&base).compose(&diff).get(&out),Some(kept.clone()));
        assert_eq!(hash.clone().finalize(),MuHash::from_utxo(&out,&kept).finalize());
        assert!((&base).compose(&diff).get(&funding.outpoint).is_none());
        assert!(effect().stage(&base,&mut diff,&mut hash).is_err());
        assert_eq!(diff.with_diff(&diff.as_reversed()).unwrap(),UtxoDiff::default());
        hash.remove_utxo(&out,&kept);hash.add_utxo(&funding.outpoint,&entry);
        assert_eq!(hash.finalize(),original);
    }

    #[test]
    fn maturity_original_contract_cap_covers_maximum_canonical_custody(){
        let (_,_,mut locked,_,_,_)=fixture(true);
        assert_eq!(locked.market.reservation_bytes.len(),237);
        locked.service=vec![(Hash64::from_u64_word(1),1);3+crate::palw_tb1::mad2_admission::service::MAX_SEATS];
        let wire=borsh::to_vec(&locked).unwrap();
        assert_eq!(wire.len(),MAX_DEFERRED_AWARD_CUSTODY_BYTES);
        assert!(LockedAward::decode_bounded(&wire,5921).is_ok());
        assert!(LockedAward::decode_bounded(&wire,5920).is_err());
        let mut budget=DeferredMaturityBudget{max_original_depth:1,max_custody_bytes:5921,max_progress_bytes:366};
        assert!(budget.check_original_contract(1).is_ok());
        for short_custody in 5905..5921 {
            budget.max_custody_bytes=short_custody;
            assert!(budget.check_original_contract(1).is_err());
        }
        budget.max_custody_bytes=5921;budget.max_progress_bytes=365;assert!(budget.check_original_contract(1).is_err());
        assert!(budget.check_original_contract(0).is_err());
        assert!(budget.check_original_contract(u64::MAX).is_err());
    }
    /// Authenticated row fixture for accounting/replay. Original signature and
    /// Court-carrier verification are exercised by their owner tests; this does
    /// not claim to be a complete Node history.
    fn authorized_accounting_fixture()->(PalwChainStateV2,Hash64,LockedAward,AwardReceipt,IssuedFunding,UtxoEntry,Hash64){
        authorized_accounting_version(false)
    }
    fn authorized_accounting_version(funded:bool)->(PalwChainStateV2,Hash64,LockedAward,AwardReceipt,IssuedFunding,UtxoEntry,Hash64){
        use crate::palw_state_v2::gc2_original_receipt::tests::{forfeiture_manifest_fixture,install_forfeiture_source};
        use crate::palw_tb1::exec_registration::PostFinalTerms;
        use crate::palw_state_v2::qf1_terminal_court::{DEFERRED_AWARD_CONTRACT,POST_FINAL_CONTRACT,POST_FINAL_SUBJECT,PublicFinalReceipt};
        let h=Hash64::from_u64_word;
        let (mut route,old,mut locked,award,mut funding,_)=fixture(true);
        for key in [row(b'L',old.as_byte_slice()),row(b'r',old.as_byte_slice()),row(b'U',old.as_byte_slice()),
            claim_key(DEFERRED_AWARD_CONTRACT,old),claim_key(POST_FINAL_SUBJECT,old)]{
            route.aux.remove(&(TABLE,key));
        }
        let mut manifest=forfeiture_manifest_fixture();
        let registration=h(33);
        let claim=if funded {
            manifest.version=2;
            crate::palw_state_v2::gc2_original_receipt::tests::install_funded_fault_source(&mut route,&manifest,h(7),2,award.reservation,h(34),registration,30)
        } else {install_forfeiture_source(&mut route,&manifest,h(7),2,award.reservation,h(34),registration,30)};
        funding.source_daa=40;
        locked.award_daa=41;
        locked.market.claim=claim;
        // Preserve the original amount-based subsidy reservation.
        // funding.source_daa is an independent issuance clock.
        route.aux.insert((TABLE,claim_key(DEFERRED_AWARD_CONTRACT,claim)),borsh::to_vec(&(locked.policy,60u64,1u64)).unwrap());
        route.aux.insert((TABLE,claim_key(POST_FINAL_SUBJECT,claim)),borsh::to_vec(&locked.subject).unwrap());
        let terms=PostFinalTerms{last_final_daa:40,notice_width_daa:1,miner_liability_sompi:20,panel_liability_sompi:15};
        route.aux.insert((TABLE,claim_key(POST_FINAL_CONTRACT,claim)),borsh::to_vec(&(terms,registration)).unwrap());
        let finality=PublicFinalReceipt{claim,approval:h(50),actor:h(51),duty:[52;64],miner:award.miner,payout:h(53),final_daa:40};
        route.aux.insert((TABLE,claim_key(b"FOW1G14F",locked.subject)),borsh::to_vec(&finality).unwrap());
        for (tag,bytes) in [(b'L',borsh::to_vec(&locked).unwrap()),(b'r',borsh::to_vec(&award).unwrap()),
            (b'U',borsh::to_vec(&funding).unwrap())]{
            route.aux.insert((TABLE,row(tag,claim.as_byte_slice())),bytes);
        }
        for key in [funding_owner_key(funding.outpoint),row(b's',award.source.as_byte_slice()),
            row(b'w',award.work.as_byte_slice()),row(b'a',&funding.attempt)]{
            route.aux.insert((TABLE,key),borsh::to_vec(&claim).unwrap());
        }
        route.aux.insert((TABLE,row(b'G',award.reservation.as_byte_slice())),borsh::to_vec(&(claim,100u64)).unwrap());
        locked.check(&route,claim,&award,&funding).unwrap();
        let reference=Moe2AwardReference{claim,attempt:funding.attempt,close:h(7),slot:2,reservation:award.reservation};
        let entry=UtxoEntry::new(funding.output_value,deferred_source_script(manifest.genesis,reference),41,true);
        let mut state=PalwChainStateV2::genesis();
        state.kernel_route=Some(route);
        state.set_last_point_for_tests(Some(PalwBlockContextV2{block:h(60),daa_score:90,blue_score:30,subsidy:0}));
        (state,claim,locked,award,funding,entry,manifest.genesis)
    }

    /// Complete only the maturity regression's authenticated rows with the
    /// canonical identities and ownership rows retained by SuccessFinal and
    /// the ordinary MOE3 award writer. The partial accounting fixture above
    /// remains unchanged for its existing loss-accounting tests.
    fn restorable_gc2_maturity_fixture()->(PalwChainStateV2,Hash64,LockedAward,AwardReceipt,IssuedFunding,UtxoEntry,Hash64){
        restorable_gc2_maturity_version(false)
    }
    pub(in crate::palw_state_v2::moe3_award) fn restorable_gc2_maturity_version(funded:bool)->(PalwChainStateV2,Hash64,LockedAward,AwardReceipt,IssuedFunding,UtxoEntry,Hash64){
        use crate::palw_state_v2::{gc2_original_receipt,gc2_certification};
        let (mut state,claim,locked,mut award,mut funding,_,genesis)=authorized_accounting_version(funded);
        let source=state.gc2_original_source(claim).unwrap().unwrap();
        let settled_finals=state.settled_attempt_finals();
        let route=state.kernel_route.as_mut().unwrap();
        // GC2 consumes the full-width attempt, never the legacy container map.
        for key in [row(b'w',award.work.as_byte_slice()),row(b'a',&funding.attempt)]{
            assert_eq!(route.aux.remove(&(TABLE,key)),Some(borsh::to_vec(&claim).unwrap()));
        }
        award.work=source.subject.work_key;
        funding.attempt=crate::palw_gc2::container_attempt_label(source.subject.attempt);
        for (key,bytes) in [
            (row(b'r',claim.as_byte_slice()),borsh::to_vec(&award).unwrap()),
            (row(b'U',claim.as_byte_slice()),borsh::to_vec(&funding).unwrap()),
            (row(b'w',award.work.as_byte_slice()),borsh::to_vec(&claim).unwrap()),
            (gc2_original_receipt::final_attempt_key(source.subject.attempt),borsh::to_vec(&(claim,locked.subject)).unwrap()),
            ([b"W".as_slice(),award.work.as_byte_slice()].concat(),borsh::to_vec(&(locked.subject,settled_finals)).unwrap()),
            ([gc2_original_receipt::CONSUMED_ATTEMPT,source.subject.attempt.as_byte_slice()].concat(),
                borsh::to_vec(&(claim,award.work)).unwrap()),
        ]{route.aux.insert((TABLE,key),bytes);}
        locked.check(route,claim,&award,&funding).unwrap();
        gc2_original_receipt::validate_snapshot(route).unwrap();
        gc2_certification::validate_snapshot(route).unwrap();
        let reference=Moe2AwardReference{claim,attempt:funding.attempt,close:source.work.execution_anchor,
            slot:source.work.exec_slot,reservation:source.reservation};
        assert_eq!(state.qf1_final_attempt_owner_for(reference).unwrap(),Some(locked.subject));
        assert_eq!(state.gc2_consumed_attempt_work(source.subject.attempt).unwrap(),Some(award.work));
        assert!(!state.moe3_attempt_consumed(&funding.attempt));
        let entry=UtxoEntry::new(funding.output_value,deferred_source_script(genesis,reference),locked.award_daa,true);
        (state,claim,locked,award,funding,entry,genesis)
    }

    // Fixed authenticated-row fixture, not a substitute for native certificate
    // signature/admission tests. The production receipt reader checks every binding.
    pub(in crate::palw_state_v2::moe3_award) fn install_selected_gate_c_fixture(state:&mut PalwChainStateV2,claim:Hash64)
        ->(Hash64,crate::palw_state_v2::gc2_certification::SelectedCertificationReceipt){
        use crate::palw_state_v2::{gc2_certification,gc2_original_receipt};
        let h=Hash64::from_u64_word;
        let source=state.gc2_original_source(claim).unwrap().unwrap();
        let draw=crate::palw_tb1::panel_reply_carrier::PanelReplayDuty{
            chain:source.work.network_id.as_bytes(),original:claim,original_block:source.original_block,
            certificate:h(81),deadline:source.deadline,duty:h(82).as_bytes(),selected:vec![h(83)],
        };
        let opening=gc2_original_receipt::OriginalOpening{
            work:source.work,subject:source.subject,original_block:source.original_block,
            g14_block:h(84),g14_approval:gc2_original_receipt::g14_approval(&source,&draw).unwrap(),
        };
        let selection=h(85);
        let receipt=gc2_certification::SelectedCertificationReceipt{
            original:claim,attempt:source.subject.attempt,selection,
            certificate:source.subject.certificate_id(selection).unwrap(),
            execution_anchor:source.work.execution_anchor,
            weight_le:crate::palw_gc2::work_weight(&source.work.ticket_target,&source.subject.ticket).unwrap().to_le_bytes(),
        };
        let key=|prefix:&[u8],id:Hash64|[prefix,id.as_byte_slice()].concat();
        let route=state.kernel_route.as_mut().unwrap();
        for (key,bytes) in [
            (key(b"D",claim),borsh::to_vec(&draw).unwrap()),
            (key(b"A",claim),borsh::to_vec(&opening.g14_block).unwrap()),
            (key(gc2_original_receipt::PREFIX,claim),borsh::to_vec(&opening).unwrap()),
            (key(gc2_certification::WORK,source.subject.work_key),borsh::to_vec(&receipt).unwrap()),
            (key(gc2_certification::ATTEMPT,source.subject.attempt),borsh::to_vec(&source.subject.work_key).unwrap()),
        ]{route.aux.insert((TABLE,key),bytes);}
        assert_eq!(state.gc2_selected_certification_receipt(source.subject.work_key).unwrap(),Some(receipt));
        (source.subject.work_key,receipt)
    }

    #[test]
    fn gc2_maturity_keeps_source_locked_without_complete_selected_confirmation(){
        use crate::palw_state_v2::{PalwStateParamsV2,PalwStateDeltaV2,PalwDeltaEntryV2,PalwTransitionExtrasV1,
            apply_delta_v2,revert_delta_v2,gc2_certification,gc2_original_receipt};
        let h=Hash64::from_u64_word;
        let params=PalwStateParamsV2::new(100,10,10,20,500,1000,h(1),4,1000,100,1000,0).unwrap().with_fp_quanta(8,64).unwrap();
        let extras=PalwTransitionExtrasV1::default();
        let budget=DeferredMaturityBudget{max_original_depth:30,max_custody_bytes:6986,max_progress_bytes:6630};
        for own_gate_c in [false,true]{
            let (mut parent,claim,_,_,funding,entry,genesis)=restorable_gc2_maturity_fixture();
            let work=if own_gate_c {install_selected_gate_c_fixture(&mut parent,claim).0}
                else {parent.gc2_original_source(claim).unwrap().unwrap().subject.work_key};
            assert_eq!(parent.gc2_selected_certification_receipt(work).unwrap().is_some(),own_gate_c);
            let report=parent.moe3_gc2_award_observation(claim).unwrap().unwrap();
            assert_eq!(report["status"],if own_gate_c {"certifiedImmature"} else {"awaitingGateC"});
            assert_eq!(report["certificateId"].is_string(),own_gate_c);
            super::super::super::palw_claim_local_execution_cohort_census_v15::rebuild_v15(&mut parent,&params).unwrap();
            let mut base=UtxoCollection::default();base.insert(funding.outpoint,entry.clone());
            // The second visit is after the original quote deadline. Neither
            // an own certificate nor expiry supplies the missing confirmation.
            for (block,daa) in [(h(61),100),(h(62),201)]{
                let previous=*parent.last_point().unwrap();
                let point=PalwBlockContextV2{block,daa_score:daa,blue_score:previous.blue_score+1,subsidy:0};
                let mut builder=TransitionBuilder::new(&parent,&params,false,false,false,false,&extras);
                builder.entries.push(PalwDeltaEntryV2::LastPoint{old:Some(previous),new:Some(point)});
                builder.state.set_last_point_for_tests(Some(point));
                let anchor=crate::palw_state_v2::qf1_terminal_court::EconomicAnchorRow{
                    ordinal:1,claim:h(96),subject:h(97),block:h(98),daa:80,blue:31,
                };
                assert!(builder.state.deferred_settlement_candidate(&parent,previous.block,block,claim,2,
                    &[anchor],1,6986,|_,_|panic!("GC2 candidate must not use legacy history")).unwrap().is_none());
                let status=builder.state.moe3_deferred_award_status_with_history(claim,
                    |_,_|panic!("GC2 status must not use legacy history")).unwrap().unwrap();
                assert_eq!(status["custody"],"locked");
                assert_eq!(status["economicConditionsMet"],false);
                assert_eq!(status["economicPendingReason"],"gc2-selected-confirmation-unavailable");
                for field in ["courtReady","safeFrontierCoversAward","eligibleLaterAnchorsUpToRequired","requiredLaterAnchors"]{
                    assert!(status[field].is_null());
                }
                assert_eq!(status["maturityCommitted"],false);
                assert_eq!(status["spendable"],false);
                let mut expected=builder.state.clone();
                expected.kernel_route.as_mut().unwrap().aux.insert((TABLE,super::super::maturity_progress::CURSOR.to_vec()),
                    borsh::to_vec(&claim).unwrap());
                let mut charged=false;
                let effect=super::super::maturity::advance_deferred_maturity(&mut builder,&parent,previous.block,block,genesis,budget,
                    |charge|{assert!(!charged);charged=true;assert!(charge.custody_bytes<=24*6986+2*5658);Ok(())},
                    |_,_|panic!("pending GC2 must not consult legacy maturity ancestry"),&base).unwrap();
                assert!(charged && effect.is_none());
                // Full equality permits only the one-Claim cursor: service
                // queues, POSITION, reserve, debit/burn and search remain intact.
                assert_eq!(builder.state,expected);
                assert_eq!(base.get(&funding.outpoint),Some(&entry));
                let delta=PalwStateDeltaV2{point,entries:builder.entries.clone()};
                let after=builder.state.clone();
                assert_eq!(apply_delta_v2(&parent,&delta,&params).unwrap(),after);
                assert_eq!(revert_delta_v2(&after,&delta,&params).unwrap(),parent);
                let encoded=borsh::to_vec(&after.kernel_route.as_ref().unwrap().aux).unwrap();
                let mut restored=after.clone();
                restored.kernel_route.as_mut().unwrap().aux=borsh::from_slice(&encoded).unwrap();
                gc2_original_receipt::validate_snapshot(restored.kernel_route.as_ref().unwrap()).unwrap();
                gc2_certification::validate_snapshot(restored.kernel_route.as_ref().unwrap()).unwrap();
                assert_eq!(restored,after);
                assert_eq!(restored.gc2_selected_certification_receipt(work).unwrap().is_some(),own_gate_c);
                assert!(super::super::maturity::gc2_maturity_pending(&restored,&restored,claim).unwrap());
                drop(builder);
                parent=restored;
            }
        }
    }

    #[test]
    fn gc2_maturity_rejects_changed_or_missing_original_contract_source(){
        use crate::palw_state_v2::{gc2_original_receipt,qf1_terminal_court::Qf1PanelOriginal};
        let h=Hash64::from_u64_word;
        let (parent,claim,_,_,_,_,_)=authorized_accounting_fixture();
        let key=[gc2_original_receipt::SOURCE_PREFIX,claim.as_byte_slice()].concat();
        let source=parent.gc2_original_source(claim).unwrap().unwrap();
        let mut absent=parent.clone();absent.kernel_route.as_mut().unwrap().aux.remove(&(TABLE,key.clone()));
        assert!(super::super::maturity::gc2_maturity_pending(&parent,&absent,claim).is_err());
        assert!(super::super::maturity::gc2_maturity_pending(&absent,&parent,claim).is_err());
        let mut changed=parent.clone();
        let mut replacement=source;replacement.funding_ref=h(98);
        let intake_key=[b"I".as_slice(),source.work.execution_anchor.as_byte_slice(),
            &source.work.exec_slot.to_be_bytes(),claim.as_byte_slice()].concat();
        let route=changed.kernel_route.as_mut().unwrap();
        let mut intake:Qf1PanelOriginal=borsh::from_slice(route.aux.get(&(TABLE,intake_key.clone())).unwrap()).unwrap();
        intake.funding_ref=replacement.funding_ref;
        route.aux.insert((TABLE,intake_key),borsh::to_vec(&intake).unwrap());
        route.aux.insert((TABLE,key.clone()),borsh::to_vec(&replacement).unwrap());
        assert!(changed.gc2_original_source(claim).unwrap().is_some());
        assert!(super::super::maturity::gc2_maturity_pending(&parent,&changed,claim).is_err());
        let mut malformed=parent.clone();replacement=source;replacement.version=2;
        malformed.kernel_route.as_mut().unwrap().aux.insert((TABLE,key),borsh::to_vec(&replacement).unwrap());
        assert!(super::super::maturity::gc2_maturity_pending(&parent,&malformed,claim).is_err());
    }

    #[test]
    fn gc2_maturity_does_not_promote_legacy_v5_at_current_gc2_profile(){
        use crate::palw_state_v2::{gc2_protocol_profile,gc2_original_receipt::tests::forfeiture_manifest_fixture};
        for original_v2 in [false,true]{
            let (mut route,claim,locked,award,funding,_)=fixture(original_v2);
            let profile=gc2_protocol_profile::ProtocolProfileRow{version:1,manifest:forfeiture_manifest_fixture()};
            route.aux.insert((TABLE,gc2_protocol_profile::PROFILE_KEY.to_vec()),borsh::to_vec(&profile).unwrap());
            locked.check(&route,claim,&award,&funding).unwrap();
            let mut legacy=PalwChainStateV2::genesis();legacy.kernel_route=Some(route);
            legacy.set_last_point_for_tests(Some(PalwBlockContextV2{block:Hash64::from_u64_word(60),daa_score:90,blue_score:30,subsidy:0}));
            assert!(legacy.gc2_original_source(claim).unwrap().is_none());
            assert!(!super::super::maturity::gc2_maturity_pending(&legacy,&legacy,claim).unwrap());
        }
    }

    #[test]
    fn gc2_maturity_does_not_unlock_for_foreign_selected_certificate(){
        use crate::palw_state_v2::gc2_certification;
        let h=Hash64::from_u64_word;
        let (mut parent,claim,_,_,_,_,_)=authorized_accounting_fixture();
        let (work,receipt)=install_selected_gate_c_fixture(&mut parent,claim);
        for (index,mut wrong) in [receipt;5].into_iter().enumerate(){
            match index{
                0=>wrong.original=h(99),1=>wrong.attempt=h(99),2=>wrong.execution_anchor=h(99),
                3=>wrong.certificate=h(99),_=>wrong.weight_le[0]^=1,
            }
            let mut bad=parent.clone();
            bad.kernel_route.as_mut().unwrap().aux.insert((TABLE,[gc2_certification::WORK,work.as_byte_slice()].concat()),
                borsh::to_vec(&wrong).unwrap());
            // The existing certificate owner rejects these bindings on restore.
            // None can turn the maturity pending boundary into authorization.
            assert!(bad.gc2_selected_certification_receipt(work).is_err());
            assert!(gc2_certification::validate_snapshot(bad.kernel_route.as_ref().unwrap()).is_err());
            assert!(super::super::maturity::gc2_maturity_pending(&bad,&bad,claim).unwrap());
        }
    }

    #[test]
    fn gc2_maturity_rejects_both_missing_sources_with_retained_gc2_opening(){
        use crate::palw_state_v2::{gc2_certification,gc2_original_receipt};
        let (mut state,claim,_,_,_,_,_)=authorized_accounting_fixture();
        install_selected_gate_c_fixture(&mut state,claim);
        state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE,[gc2_original_receipt::SOURCE_PREFIX,claim.as_byte_slice()].concat()));
        let route=state.kernel_route.as_ref().unwrap();
        assert!(route.aux.contains_key(&(TABLE,[gc2_original_receipt::PREFIX,claim.as_byte_slice()].concat())));
        assert!(gc2_original_receipt::forfeiture_authorization_preflight(route,claim).is_err());
        assert!(state.gc2_original_source(claim).is_err());
        assert!(super::super::maturity::gc2_maturity_pending(&state,&state,claim).is_err());
        assert!(state.moe3_deferred_award_status_with_history(claim,
            |_,_|panic!("missing GC2 source must not fall back to legacy status")).is_err());
        assert!(gc2_original_receipt::validate_snapshot(route).is_err());
        assert!(gc2_certification::validate_snapshot(route).is_err());
        // A malformed retained opening is still evidence against legacy
        // fallback. The source owner performs no opening-byte decode here.
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE,[gc2_original_receipt::PREFIX,claim.as_byte_slice()].concat()),Vec::new());
        assert!(gc2_original_receipt::forfeiture_authorization_preflight(state.kernel_route.as_ref().unwrap(),claim).is_err());
    }

    #[test]
    fn worker_forfeiture_consumes_authenticated_source_once_after_current_court_and_replays(){
        use crate::palw_state_v2::{PalwStateParamsV2,PalwStateDeltaV2,PalwDeltaEntryV2,PalwTransitionExtrasV1,apply_delta_v2,revert_delta_v2};
        use crate::palw_state_v2::qf1_terminal_court::{fold_terminal_court, key as court_key, Qf1TerminalUpdate};
        use crate::palw_tb1::qf1_terminal_carrier::{Qf1TerminalRelation, Qf1TerminalRuling};
        let h=Hash64::from_u64_word;
        let (mut parent,claim,_,award,funding,entry,genesis)=restorable_gc2_maturity_fixture();
        let route=parent.kernel_route.as_ref().unwrap();
        let (authority_bytes,owner_bytes)=crate::palw_state_v2::gc2_original_receipt::forfeiture_sweep_preflight(route,claim).unwrap();
        assert!(authority_bytes>0);
        assert_eq!(owner_bytes,128);
        // The old charge envelope has one full custody slot for the u128 total.
        // Its unused space covers the real canonical owner at the smallest profile.
        assert!(borsh::to_vec(&u128::MAX).unwrap().len()+owner_bytes<=MAX_DEFERRED_AWARD_CUSTODY_BYTES);
        let source_bytes=route.aux.get(&(TABLE,row(b'r',claim.as_byte_slice()))).unwrap().clone();
        let params=PalwStateParamsV2::new(100,10,10,20,500,1000,h(1),4,1000,100,1000,0).unwrap().with_fp_quanta(8,64).unwrap();
        // This Original predates clocked immediate rulings. Its first adverse
        // receipt consumes a selected pending verdict and its filing.
        let point=PalwBlockContextV2{block:h(61),daa_score:100,blue_score:31,subsidy:0};
        let refuted=Qf1RefutationReceipt{case:h(35),decision:point.block,verdict_marker:[37;64],
            filing:Qf1FilingSource{transaction:h(38),funding:None}};
        let ruling=Qf1TerminalRuling{original:claim,case:refuted.case,verdict:refuted.verdict_marker,
            deadline:parent.qf1_hard_end(claim).unwrap(),refuted:true};
        let status_key=court_key(b'O',claim.as_byte_slice());
        let route=parent.kernel_route.as_mut().unwrap();
        for (key,bytes) in [
            (court_key(b'V',&ruling.verdict),borsh::to_vec(&ruling).unwrap()),
            (court_key(b'K',&ruling.verdict),borsh::to_vec(&refuted.filing).unwrap()),
            (court_key(b'X',&ruling.verdict),vec![Qf1TerminalRelation::Stop.code()]),
            (status_key.clone(),borsh::to_vec(&(1u32,false)).unwrap()),
        ] { assert!(route.aux.insert((TABLE,key),bytes).is_none()); }
        // Initialize this hand-built historical parent through the same
        // derived-census owner used by restored states before the transition.
        super::super::super::palw_claim_local_execution_cohort_census_v15::rebuild_v15(&mut parent,&params).unwrap();
        let extras=PalwTransitionExtrasV1{
            private_moe2_registration:true,
            kernel_route:Some(crate::palw_kernel_route_v1::PalwKernelRouteExtrasV1{
                network_domain:h(19),ruleset_digest:h(20),..Default::default()
            }),..Default::default()
        };
        let mut builder=TransitionBuilder::new(&parent,&params,false,false,false,false,&extras);
        builder.entries.push(PalwDeltaEntryV2::LastPoint{old:parent.last_point().copied(),new:Some(point)});
        builder.state.set_last_point_for_tests(Some(point));
        let refutation_key=court_key(b'F',claim.as_byte_slice());
        fold_terminal_court(&mut builder,Some(h(60)),&point,
            Qf1TerminalUpdate::Verdict{block:point.block,marker:ruling.verdict}).unwrap();
        assert!(parent.qf1_first_refutation(claim).is_none());
        assert_eq!(builder.state.qf1_first_refutation(claim),Some(refuted));
        let pending=builder.state.moe3_gc2_award_observation(claim).unwrap().unwrap();
        assert_eq!(pending["status"],"courtRefuted");
        assert!(pending["workerBurnedSompi"].is_null());
        let mut malformed=builder.state.clone();
        malformed.kernel_route.as_mut().unwrap().aux.insert((TABLE,refutation_key),vec![1]);
        assert!(malformed.moe3_gc2_award_observation(claim).is_err());
        let budget=DeferredMaturityBudget{max_original_depth:30,max_custody_bytes:6986,max_progress_bytes:6630};
        let mut base=UtxoCollection::default();base.insert(funding.outpoint,entry.clone());
        // Neither an unpaired receipt nor a decision backdated to a
        // different candidate may authorize a debit or reset the award.
        for (decision, confirmed) in [(point.block,false), (h(59),true)] {
            let mut rejected=TransitionBuilder::new(&parent,&params,false,false,false,false,&extras);
            rejected.state.set_last_point_for_tests(Some(point));
            let key=super::super::super::qf1_terminal_court::key(b'F',claim.as_byte_slice());
            rejected.write_kernel_row_encoded_v1(TABLE,&key,Some(&Qf1RefutationReceipt{decision,..refuted})).unwrap();
            if confirmed {rejected.write_kernel_row_encoded_v1(TABLE,&status_key,Some(&(0u32,true))).unwrap();}
            assert!(super::super::maturity::advance_deferred_maturity(&mut rejected,&parent,h(60),point.block,genesis,budget,
                |_|Ok(()),|_,_|Ok(true),&base).is_err());
            assert_eq!(rejected.state.moe3_total_worker_forfeit().unwrap(),0);
            assert_eq!(rejected.state.kernel_route.as_ref().unwrap().aux.get(&(TABLE,row(b'r',claim.as_byte_slice()))).unwrap(),&source_bytes);
        }
        let effect=super::super::maturity::advance_deferred_maturity(&mut builder,&parent,h(60),point.block,genesis,budget,
            |charge|{assert!(charge.custody_bytes<=24*6986+2*5658);Ok(())},
            |low,high|{assert_eq!((low,high),(award.block,h(60)));Ok(true)},&base).unwrap().unwrap();
        let mut diff=UtxoDiff::default();let mut multiset=MuHash::from_utxo(&funding.outpoint,&entry);
        effect.stage(&base,&mut diff,&mut multiset).unwrap();
        let view=builder.state.moe3_deferred_custody_view(claim).unwrap().unwrap();
        assert_eq!(view.phase,DeferredCustodyPhase::WorkerForfeited);
        assert_eq!(view.worker_forfeiture.unwrap().worker_burned,50);
        assert_eq!(view.retained.total(),Some(57));
        assert!(view.service.is_none() && view.market_reserve.is_none() && view.expiry_burn.is_none());
        assert_eq!(builder.state.pending_payouts_iter().count(),parent.pending_payouts_iter().count());
        assert_eq!(builder.state.moe3_total_worker_forfeit().unwrap(),50);
        assert_eq!(builder.state.kernel_route.as_ref().unwrap().aux.get(&(TABLE,row(b'r',claim.as_byte_slice()))).unwrap(),&source_bytes);
        check_snapshot(builder.state.kernel_route.as_ref().unwrap()).unwrap();
        builder.state.check_moe3_maturity_utxos(genesis,|out|(&base).compose(&diff).get(&out)).unwrap();
        let status=builder.state.moe3_deferred_award_status_with_history(claim,|_,_|panic!("forfeiture status must not request history")).unwrap().unwrap();
        assert_eq!(status["custody"],"worker-forfeited");
        assert_eq!(status["workerForfeitBurnSompi"],50);
        let observed=builder.state.moe3_gc2_award_observation(claim).unwrap().unwrap();
        assert_eq!(observed["status"],"workerForfeited");
        assert_eq!(observed["workerBurnedSompi"],"50");
        let rpc=crate::palw_user_status_v1::palw_status_view_checked_with_cut_v1(&builder.state,&params,
            crate::palw_user_status_v1::PalwStatusViewV1::Moe3Award(claim),
            &crate::palw_user_views_v1::PalwUserViewClockV1{next_daa:101,..Default::default()},None).unwrap().unwrap();
        assert!(rpc["serviceFunding"].is_null() && rpc["marketReserveFunding"].is_null() && rpc["marketBurn"].is_null());
        assert_eq!(rpc["workerForfeiture"]["workerBurnedSompi"],"50");
        assert_eq!(rpc["workerForfeiture"]["remainder"]["sompi"],"57");
        assert_eq!(rpc["workerForfeiture"]["retained"]["lpPurchaseSompi"],"20");
        assert_eq!(rpc["workerForfeiture"]["retained"]["lpCashSompi"],"20");
        assert_eq!(rpc["workerForfeiture"]["retained"]["panelSompi"],"5");
        assert_eq!(rpc["workerForfeiture"]["retained"]["bftSompi"],"5");
        assert_eq!(rpc["workerForfeiture"]["retained"]["otherSompi"],"7");
        assert_eq!(rpc["workerForfeiture"]["authorityDigest"],serde_json::json!(view.worker_forfeiture.unwrap().authorization));
        assert_eq!(rpc["workerForfeiture"]["firstRefutationDigest"],serde_json::json!(view.worker_forfeiture.unwrap().refutation));
        assert_eq!(rpc["currentCustodyOutput"]["sompi"],"57");
        assert_eq!(rpc["cumulativeWorkerForfeitureSompi"],"50");
        assert_eq!(rpc["receipt"]["bftPaid"],false);
        let mut corrupt=builder.state.clone();
        corrupt.kernel_route.as_mut().unwrap().aux.get_mut(&(TABLE,claim_key(RECEIPT,claim))).unwrap()[0]=2;
        assert!(crate::palw_user_status_v1::palw_status_view_checked_with_cut_v1(&corrupt,&params,
            crate::palw_user_status_v1::PalwStatusViewV1::Moe3Award(claim),
            &crate::palw_user_views_v1::PalwUserViewClockV1::default(),None).is_err());
        let delta=PalwStateDeltaV2{point,entries:builder.entries.clone()};
        let after=builder.state.clone();
        assert_eq!(apply_delta_v2(&parent,&delta,&params).unwrap(),after);
        assert_eq!(revert_delta_v2(&after,&delta,&params).unwrap(),parent);
        // Replay both ways with a child that *agrees* with the damaged
        // row. Compare-and-swap alone cannot detect any of these changes.
        let loss_key = claim_key(RECEIPT, claim);
        let loss_index = delta.entries.iter().position(|e| matches!(e,
            PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key,..} if key == &loss_key)).unwrap();
        let total_index = delta.entries.iter().position(|e| matches!(e,
            PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key,..} if key == TOTAL_D)).unwrap();
        let reject = |bad: &PalwStateDeltaV2, child: &PalwChainStateV2| {
            assert!(apply_delta_v2(&parent,bad,&params).is_err());
            assert!(revert_delta_v2(child,bad,&params).is_err());
        };
        let mut reordered = delta.clone();
        reordered.entries.swap(loss_index,total_index);
        reject(&reordered,&after);
        for index in [loss_index,total_index] {
            let mut bad=delta.clone();
            let mut child=after.clone();
            let PalwDeltaEntryV2::KernelRouteRow{key,old,..}=bad.entries.remove(index) else{unreachable!()};
            assert!(old.is_none());
            child.kernel_route.as_mut().unwrap().aux.remove(&(TABLE,key));
            reject(&bad,&child);
        }
        for index in [loss_index,total_index] {
            let mut bad=delta.clone();
            let mut child=after.clone();
            let PalwDeltaEntryV2::KernelRouteRow{key,new:Some(bytes),..}=&mut bad.entries[index] else{unreachable!()};
            if index==loss_index {
                let mut loss:ForfeitureReceipt=borsh::from_slice(bytes).unwrap();
                loss.residual_market+=1;
                *bytes=borsh::to_vec(&loss).unwrap();
            } else {
                *bytes=borsh::to_vec(&51u128).unwrap();
            }
            child.kernel_route.as_mut().unwrap().aux.insert((TABLE,key.clone()),bytes.clone());
            reject(&bad,&child);
        }
        // Even a transient market price row, removed before the final
        // snapshot, conflicts with this worker-only loss.
        let mut market=delta.clone();
        let price=claim_key(PRICE,claim);
        market.entries.push(PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key:price.clone(),old:None,new:Some(vec![1])});
        market.entries.push(PalwDeltaEntryV2::KernelRouteRow{table:TABLE,key:price,old:Some(vec![1]),new:None});
        reject(&market,&after);
        // This ledger fixture omits unrelated Court scheduling contracts.
        // Round-trip its exact authenticated aux rows, then run the same loss
        // namespace checks used by full pruned restoration.
        let encoded=borsh::to_vec(&after.kernel_route.as_ref().unwrap().aux).unwrap();
        let mut restored=after.kernel_route.as_ref().unwrap().clone();
        restored.aux=borsh::from_slice(&encoded).unwrap();
        check_snapshot(&restored).unwrap();
        let mut missing_status=restored.clone();
        missing_status.aux.remove(&(TABLE,status_key));
        assert!(check_snapshot(&missing_status).is_err());
        // A legacy-shaped row cannot repair a missing, foreign or malformed
        // GC2 receipt, including on a pruned checkpoint.
        let original=parent.gc2_original_source(claim).unwrap().unwrap();
        let index=(TABLE,[crate::palw_state_v2::gc2_original_receipt::CONSUMED_ATTEMPT,
            original.subject.attempt.as_byte_slice()].concat());
        for replacement in [None,Some(borsh::to_vec(&(h(123),award.work)).unwrap()),Some(vec![0;127])] {
            let mut bad=restored.clone();
            bad.aux.insert((TABLE,row(b'a',&funding.attempt)),borsh::to_vec(&claim).unwrap());
            bad.aux.remove(&index);
            if let Some(bytes)=replacement {bad.aux.insert(index.clone(),bytes);}
            assert!(check_snapshot(&bad).is_err());
        }
        let mut bad=restored.clone();
        bad.aux.insert((TABLE,TOTAL_D.to_vec()),borsh::to_vec(&100u128).unwrap());
        assert!(check_snapshot(&bad).is_err());
        let late=PalwBlockContextV2{block:h(62),daa_score:201,blue_score:32,subsidy:0};
        let mut replay=TransitionBuilder::new(&after,&params,false,false,false,false,&extras);
        replay.state.set_last_point_for_tests(Some(late));
        let effect=super::super::maturity::advance_deferred_maturity(&mut replay,&after,point.block,late.block,genesis,budget,
            |_|Ok(()),|_,_|Ok(true),&(&base).compose(&diff)).unwrap();
        assert!(effect.is_none(),"duplicate and deadline must not debit D or LP again");
        assert_eq!(replay.state.moe3_total_worker_forfeit().unwrap(),50);
        assert_eq!(replay.state.moe3_deferred_custody_view(claim).unwrap().unwrap().remainder,view.remainder);
    }

}
