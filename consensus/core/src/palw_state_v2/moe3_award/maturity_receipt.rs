//! Immutable maturity and purpose-specific custody records used by full and
//! pruned restoration. Original source and LockedAward rows remain unchanged.
use super::*;
use super::super::qf1_terminal_court::{EconomicAnchorRow, deferred_award_contract};
use super::maturity_progress::ANCHOR_BYTES;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::tx::{TransactionOutpoint, UtxoEntry};
use std::collections::BTreeSet;

pub(super) const MATURE: &[u8] = b"MOE3/v5/maturity/";
pub(super) const DEBIT: &[u8] = b"MOE3/v5/maturity-debit/";
pub(super) const TERMINAL: &[u8] = b"MOE3/v5/maturity-terminal/";
pub(super) const PRICE: &[u8] = b"MOE3/v5/maturity-price/";
pub(super) const MATURE_HEADER_BYTES: usize = 506;
pub(super) const DEBIT_MAX_BYTES: usize = 307;
pub(super) const TERMINAL_BYTES: usize = 74;
pub(super) const PRICE_BYTES: usize = 72;

pub(super) fn claim_key(prefix: &[u8], claim: Hash64) -> Vec<u8> {
    [prefix, claim.as_byte_slice()].concat()
}
pub(super) fn debit_key(claim: Hash64, kind: u8) -> Vec<u8> {
    [DEBIT, claim.as_byte_slice(), &[kind]].concat()
}

/// Exactly d fixed-size anchors follow the 506-byte Borsh prefix (including
/// Vec length). No historical header timestamp is invented for a pruned peer.
#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub(super) struct MaturityReceipt {
    pub version: u8,
    pub award: Hash64,
    pub subject: Hash64,
    pub policy: Hash64,
    pub matured_at: Hash64,
    pub matured_daa: u64,
    pub funding_outpoint: TransactionOutpoint,
    pub funding_value: u64,
    pub funding_utxo_daa: u64,
    pub source_daa: u64,
    pub expiry_source: bool,
    pub close: Hash64,
    pub slot: u64,
    pub frontier_blue: u64,
    pub frontier: Hash64,
    pub anchors: Vec<EconomicAnchorRow>,
}

impl MaturityReceipt {
    pub(super) fn max_bytes(depth: u64) -> Result<usize, &'static str> {
        usize::try_from(depth).ok().and_then(|n| n.checked_mul(ANCHOR_BYTES))
            .and_then(|n| n.checked_add(MATURE_HEADER_BYTES)).ok_or("maturity receipt size overflows")
    }
    pub(super) fn read(route: &PalwKernelRouteStateV1, claim: Hash64, depth: u64) -> Result<Option<Self>, &'static str> {
        let Some(raw) = route.aux.get(&(TABLE,claim_key(MATURE,claim))) else { return Ok(None) };
        if raw.first()==Some(&2) {return super::gc2_settlement::Record::read(route,claim,raw).map(Some)}
        if super::super::gc2_original_receipt::read_source(route,claim).map_err(|_|"invalid restored maturity ownership")?.is_some(){
            return Err("GC2 maturity cannot use a legacy frontier receipt");
        }
        if depth == 0 || raw.len() != Self::max_bytes(depth)? {
            return Err("maturity receipt exceeds its original anchor bound");
        }
        let n = u32::from_le_bytes(raw[502..506].try_into().map_err(|_| "invalid maturity receipt count")?);
        if u64::from(n) != depth { return Err("maturity receipt anchor count differs from original depth"); }
        borsh::from_slice(raw).map(Some).map_err(|_| "malformed immutable maturity receipt")
    }
    pub(super) fn reference(&self, claim: Hash64, funding: &IssuedFunding, award: &AwardReceipt) -> Moe2AwardReference {
        Moe2AwardReference { claim, attempt:funding.attempt, close:self.close, slot:self.slot, reservation:award.reservation }
    }
    fn check(&self, claim: Hash64, locked: &LockedAward, award: &AwardReceipt, funding: &IssuedFunding, depth: u64) -> Result<(), &'static str> {
        if !matches!(self.version,1|2) || self.award != award.block || self.subject != locked.subject || self.policy != locked.policy
            || self.matured_at == self.award || self.matured_daa < locked.award_daa
            || self.funding_outpoint != funding.outpoint || self.funding_value != funding.output_value || self.source_daa != funding.source_daa
            || self.expiry_source != funding.expiry_close_slot.is_some()
            || funding.expiry_close_slot.is_some_and(|pair| pair != (self.close,self.slot))
            || (self.version==1 && (self.frontier == Hash64::default() || self.frontier_blue < locked.award_blue
            || (self.frontier_blue == locked.award_blue && self.frontier != award.block)
            || u64::try_from(self.anchors.len()).ok() != Some(depth)
            || self.anchors.windows(2).any(|w| w[0].ordinal <= w[1].ordinal))) {
            return Err("maturity receipt differs from original source and custody");
        }
        let mut claims=BTreeSet::new();
        let mut blocks=BTreeSet::new();
        if self.anchors.iter().any(|row| row.ordinal==0 || row.claim==claim || row.blue<=locked.award_blue
            || [Hash64::default(),self.award,self.matured_at].contains(&row.block) || row.daa<locked.award_daa
            || row.daa>self.matured_daa || !claims.insert(row.claim) || !blocks.insert(row.block)) {
            return Err("maturity receipt repeats or misorders selected anchors");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub(super) struct DebitReceipt {
    pub version: u8,
    pub kind: u8,
    pub matured_at: Hash64,
    pub at: Hash64,
    pub daa: u64,
    pub input: TransactionOutpoint,
    pub input_amount: u64,
    pub input_utxo_daa: u64,
    pub debit: u64,
    pub remainder: Option<(TransactionOutpoint,u64)>,
}

impl DebitReceipt {
    pub(super) fn read(route: &PalwKernelRouteStateV1, claim: Hash64, kind: u8) -> Result<Option<Self>, &'static str> {
        let Some(raw)=route.aux.get(&(TABLE,debit_key(claim,kind))) else { return Ok(None) };
        if raw.len()>DEBIT_MAX_BYTES { return Err("maturity debit exceeds its fixed bound"); }
        let receipt:Self=borsh::from_slice(raw).map_err(|_| "malformed maturity debit")?;
        if receipt.version!=1 || receipt.kind!=kind || kind>2 { return Err("maturity debit changed its purpose"); }
        Ok(Some(receipt))
    }
    pub(super) fn remainder_for(kind:u8, claim:Hash64, input:TransactionOutpoint, amount:u64, debit:u64)
        -> Result<Option<(TransactionOutpoint,u64)>, &'static str>
    {
        let domain:&[u8]=match kind {
            0=>b"MISAKA/MOE3/service-remainder/v2",
            1=>b"MISAKA/MOE3/reserve-remainder/v2",
            2=>b"MISAKA/MOE3/expiry-remainder/v2",
            _=>return Err("unknown maturity debit purpose"),
        };
        if debit==0 || debit>amount { return Err("maturity debit is empty or exceeds custody"); }
        Ok(super::market_expiry::remainder(domain,input,claim,amount,debit))
    }
    pub(super) fn new(kind:u8, claim:Hash64, maturity:&MaturityReceipt, at:Hash64, daa:u64,
        input:TransactionOutpoint, amount:u64, debit:u64) -> Result<Self,&'static str>
    {
        Ok(Self { version:1,kind,matured_at:maturity.matured_at,at,daa,input,input_amount:amount,
            input_utxo_daa:maturity.funding_utxo_daa,debit,remainder:Self::remainder_for(kind,claim,input,amount,debit)? })
    }
    fn check(&self, claim:Hash64, maturity:&MaturityReceipt, expected:(TransactionOutpoint,u64), debit:u64) -> Result<(),&'static str> {
        if self.matured_at!=maturity.matured_at || self.daa<maturity.matured_daa || self.input_utxo_daa!=maturity.funding_utxo_daa
            || (self.input,self.input_amount)!=expected || self.debit!=debit
            || self.remainder!=Self::remainder_for(self.kind,claim,self.input,self.input_amount,self.debit)? {
            return Err("maturity debit differs from its source chain");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub(super) struct TerminalReceipt {
    pub version:u8,
    /// 1: fill, 2: authorized expiry burn, 3: pre-cut retained market cash.
    pub kind:u8,
    pub at:Hash64,
    pub daa:u64,
}
impl TerminalReceipt {
    pub(super) fn read(route:&PalwKernelRouteStateV1,claim:Hash64)->Result<Option<Self>,&'static str> {
        let Some(raw)=route.aux.get(&(TABLE,claim_key(TERMINAL,claim))) else{return Ok(None)};
        if raw.len()!=TERMINAL_BYTES {return Err("invalid maturity terminal size")}
        let v:Self=borsh::from_slice(raw).map_err(|_|"malformed maturity terminal")?;
        if v.version!=1 || !(1..=3).contains(&v.kind) {return Err("invalid maturity terminal purpose")}
        Ok(Some(v))
    }
}

/// The current outpoint is derived solely from immutable original source and at
/// most two purpose records. A retained v1 expiry has no market debit.
pub(super) struct CustodyOpening {
    pub maturity:Option<MaturityReceipt>,
    pub current:Option<(TransactionOutpoint,u64)>,
    pub terminal:Option<TerminalReceipt>,
}

pub(crate) fn check_opening(
    route:&PalwKernelRouteStateV1,claim:Hash64,locked:&LockedAward,receipt:&AwardReceipt,funding:&IssuedFunding,
)->Result<(),&'static str>{
    custody_opening(route,claim,locked,receipt,funding).map(|_|())
}

pub(super) fn custody_opening(
    route:&PalwKernelRouteStateV1,claim:Hash64,locked:&LockedAward,receipt:&AwardReceipt,funding:&IssuedFunding,
)->Result<CustodyOpening,&'static str>{
    if let Some(forfeited)=super::worker_forfeiture::opening(route,claim,locked,receipt,funding)?{
        return Ok(CustodyOpening{maturity:None,current:forfeited.current,terminal:None});
    }
    let terms=deferred_award_contract(route,claim).ok_or("missing original maturity contract")?;
    let maturity=MaturityReceipt::read(route,claim,terms.economic_depth)?;
    let service=DebitReceipt::read(route,claim,0)?;
    let reserve=DebitReceipt::read(route,claim,1)?;
    let burn=DebitReceipt::read(route,claim,2)?;
    let terminal=TerminalReceipt::read(route,claim)?;
    if maturity.is_none() {
        if service.is_some() || reserve.is_some() || burn.is_some() || terminal.is_some()
            || route.aux.contains_key(&(TABLE,claim_key(PRICE,claim))) {
            return Err("maturity economic records have no immutable release receipt");
        }
        locked.check(route,claim,receipt,funding)?;
        return Ok(CustodyOpening { maturity:None,current:Some((funding.outpoint,funding.output_value)),terminal:None });
    }
    let maturity=maturity.expect("checked maturity presence");
    maturity.check(claim,locked,receipt,funding,terms.economic_depth)?;
    receipt.check_conservation()?;
    if receipt.bft_paid!=locked.bft_service_planned {return Err("matured service differs from its original plan")}
    let opening=AwardReceipt{ bft_paid:false,market_terminal:None,unallocated_cash:0,gross_atoms:0,lp_atoms:0,miner_atoms:0,..receipt.clone() };
    locked.check(route,claim,&opening,funding)?;
    let expected_service=locked.service.iter().try_fold(0u64,|n,(_,amount)|n.checked_add(*amount)).ok_or("maturity service overflow")?;
    let mut current=Some((funding.outpoint,funding.output_value));
    match (expected_service,service.as_ref()) {
        (0,None)=>{},
        (amount,Some(service)) if amount>0=>{
            service.check(claim,&maturity,current.ok_or("missing original service custody")?,amount)?;
            if service.at!=maturity.matured_at || service.daa!=maturity.matured_daa {return Err("service did not debit at initial maturity")}
            current=service.remainder;
        },
        _=>return Err("matured service receipt is missing or unexpected"),
    }
    let market=receipt.purchase.checked_add(receipt.lp_cash).ok_or("maturity market overflow")?;
    match (terminal,receipt.market_terminal) {
        (None,None) if reserve.is_none() && burn.is_none()=>{},
        (Some(term),Some(block)) if term.at==block && term.daa>=maturity.matured_daa=>{
            receipt.check_market_terminal_daa(term.daa)?;
            match term.kind {
                1 if receipt.gross_atoms>0 && burn.is_none() && term.daa>=locked.market.offer.valid_from=>{
                    let debit=reserve.as_ref().ok_or("missing mature market reserve debit")?;
                    debit.check(claim,&maturity,current.ok_or("missing mature market input")?,market)?;
                    if (debit.at,debit.daa)!=(term.at,term.daa) {return Err("reserve debit differs from terminal")}
                    current=debit.remainder;
                },
                2 if receipt.unallocated_cash==market && maturity.expiry_source && reserve.is_none()=>{
                    let debit=burn.as_ref().ok_or("missing authorized mature expiry debit")?;
                    debit.check(claim,&maturity,current.ok_or("missing mature expiry input")?,market)?;
                    if (debit.at,debit.daa)!=(term.at,term.daa) {return Err("expiry debit differs from terminal")}
                    let expected=market_expiry::MarketBurn { claim,outpoint:debit.input,reference:maturity.reference(claim,funding,receipt),
                        input_sompi:debit.input_amount,burned_sompi:market,deadline:receipt.deadline,source_daa:funding.source_daa };
                    let stored:Option<(Hash64,market_expiry::MarketBurn)>=route.aux_row(TABLE,&claim_key(market_expiry::BURN,claim));
                    if stored!=Some((term.at,expected)) {return Err("mature burn ledger differs from custody debit")}
                    current=debit.remainder;
                },
                3 if receipt.unallocated_cash==market && !maturity.expiry_source && reserve.is_none() && burn.is_none()=>{},
                _=>return Err("mature terminal changes the original source disposition"),
            }
        },
        _=>return Err("mature market terminal lacks its authenticated decision"),
    }
    let retained=locked.output_remainder.checked_add(if locked.bft_service_planned {0}else{receipt.bft})
        .and_then(|n|n.checked_add(if terminal.is_none_or(|t|t.kind==3) {market}else{0}))
        .ok_or("mature retained source overflow")?;
    if current.map_or(0,|(_,amount)|amount)!=retained {return Err("mature source debits do not conserve retained legs")}
    if let Some(raw)=route.aux.get(&(TABLE,claim_key(PRICE,claim))) {
        if raw.len()!=PRICE_BYTES {return Err("invalid maturity pricing clock size")}
        let (at,daa):(Hash64,u64)=borsh::from_slice(raw).map_err(|_|"malformed maturity pricing clock")?;
        if at==Hash64::default() || daa<maturity.matured_daa || daa<locked.market.offer.valid_from || daa>receipt.deadline
            || terminal.is_some_and(|term| daa>term.daa || (term.kind==1 && (at,daa)!=(term.at,term.daa))) {return Err("maturity pricing clock changed its signed window")}
    } else if terminal.is_some_and(|term|term.kind==1) {return Err("mature fill has no authenticated pricing attempt")}
    Ok(CustodyOpening{maturity:Some(maturity),current,terminal})
}

impl PalwChainStateV2 {
    /// Historical effects remain valid after a later Court result. Recheck exact
    /// anchor identities here, not today's eligibility of those past effects.
    pub(crate) fn check_moe3_maturity_headers(
        &self,claim:Hash64,mut header_daa:impl FnMut(Hash64)->Result<Option<u64>,PalwStateV2Error>,
    )->Result<(),PalwStateV2Error>{
        let bad=PalwStateV2Error::DeltaMismatch;
        let route=self.kernel_route.as_ref().ok_or(bad("missing restored maturity state"))?;
        self.check_worker_forfeiture_headers(claim,&mut header_daa)?;
        let Some(raw)=route.aux.get(&(TABLE,row(b'L',claim.as_byte_slice()))) else{return Ok(())};
        let locked=LockedAward::decode_bounded(raw,MAX_DEFERRED_AWARD_CUSTODY_BYTES).map_err(bad)?;
        let award=self.moe3_award_receipt(claim).ok_or(bad("missing restored maturity award"))?;
        let funding=self.moe3_issued_funding(claim).ok_or(bad("missing restored maturity funding"))?;
        let opening=custody_opening(route,claim,&locked,&award,&funding).map_err(bad)?;
        let Some(maturity)=opening.maturity else{return Ok(())};
        if header_daa(maturity.matured_at)?.is_some_and(|daa|daa!=maturity.matured_daa)
            || header_daa(maturity.award)?.is_some_and(|daa|daa!=locked.award_daa) {
            return Err(bad("maturity clocks differ from retained headers"));
        }
        if maturity.version == 1 {
            let origin = self.qf1_g14_final_position(claim).map_err(bad)?;
            if origin.subject != locked.subject || origin.blue > locked.award_blue || origin.daa > locked.award_daa
                || maturity.anchors.iter().any(|row| row.ordinal <= origin.ordinal) {
                return Err(bad("maturity origin does not precede its selected confirmations"));
            }
        }
        for row in &maturity.anchors {
            if !self.qf1_same_v5_anchor(row).map_err(bad)? || header_daa(row.block)?.is_some_and(|daa|daa!=row.daa) {
                return Err(bad("maturity anchor differs from retained identity"));
            }
        }
        if let Some(raw) = route.aux.get(&(TABLE, claim_key(PRICE, claim))) {
            let (at, daa): (Hash64, u64) = borsh::from_slice(raw).map_err(|_| bad("invalid retained market price clock"))?;
            if header_daa(at)?.is_some_and(|actual| actual != daa)
                || self.last_point().is_some_and(|tip| daa > tip.daa_score || (at == tip.block && daa != tip.daa_score))
            {
                return Err(bad("market pricing clock differs from retained history"));
            }
        }
        for kind in 0..=2 {
            if let Some(debit)=DebitReceipt::read(route,claim,kind).map_err(bad)?
                && header_daa(debit.at)?.is_some_and(|daa|daa!=debit.daa) {
                return Err(bad("maturity debit clock differs from retained header"));
            }
        }
        if let Some(term)=opening.terminal && header_daa(term.at)?.is_some_and(|daa|daa!=term.daa) {
            return Err(bad("maturity terminal clock differs from retained header"));
        }
        Ok(())
    }

    /// Coupled restore verification against the same committed UTXO snapshot.
    pub fn check_moe3_maturity_utxo(
        &self,claim:Hash64,genesis:Hash64,mut utxo:impl FnMut(TransactionOutpoint)->Option<UtxoEntry>,
    )->Result<(),PalwStateV2Error>{
        let bad=PalwStateV2Error::DeltaMismatch;
        let route=self.kernel_route.as_ref().ok_or(bad("missing maturity UTXO state"))?;
        if self.check_worker_forfeiture_utxo(claim,genesis,&mut utxo)?{return Ok(())}
        let Some(raw)=route.aux.get(&(TABLE,row(b'L',claim.as_byte_slice()))) else{return Ok(())};
        let locked=LockedAward::decode_bounded(raw,MAX_DEFERRED_AWARD_CUSTODY_BYTES).map_err(bad)?;
        let award=self.moe3_award_receipt(claim).ok_or(bad("missing maturity UTXO award"))?;
        let funding=self.moe3_issued_funding(claim).ok_or(bad("missing maturity UTXO funding"))?;
        let opening=custody_opening(route,claim,&locked,&award,&funding).map_err(bad)?;
        locked.check_service_plan(self,claim,&award,&funding).map_err(bad)?;
        super::restored_funding::reject_stale_changes(claim,&award,&funding,&locked,opening.current,&mut utxo)?;
        let Some(maturity)=opening.maturity else {
            return self.check_locked_source(genesis,claim,&locked,&award,&funding,&mut utxo);
        };
        let reference=maturity.reference(claim,&funding,&award);
        if let Some((outpoint,amount))=opening.current {
            let entry=utxo(outpoint).ok_or(bad("missing retained maturity UTXO"))?;
            if entry.amount!=amount || entry.block_daa_score!=maturity.funding_utxo_daa || !entry.is_coinbase
                || entry.script_public_key!=deferred_source_script(genesis,reference) {
                return Err(bad("retained maturity UTXO differs from its receipt"));
            }
        }
        for kind in 0..=2 {
            if let Some(debit)=DebitReceipt::read(route,claim,kind).map_err(bad)?
                && utxo(debit.input).is_some() {
                return Err(bad("maturity source input remains unconsumed"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maturity_serialized_limits_match_actual_borsh_layout() {
        let h=Hash64::from_u64_word;
        let receipt=MaturityReceipt {version:1,award:h(1),subject:h(2),policy:h(3),matured_at:h(4),matured_daa:100,
            funding_outpoint:TransactionOutpoint::new(h(5),0),funding_value:107,funding_utxo_daa:12,source_daa:11,
            expiry_source:false,close:h(6),slot:0,frontier_blue:20,frontier:h(7),anchors:vec![]};
        assert_eq!(borsh::to_vec(&receipt).unwrap().len(),MATURE_HEADER_BYTES);
        let debit=DebitReceipt::new(0,h(8),&receipt,h(4),100,receipt.funding_outpoint,107,5).unwrap();
        assert_eq!(borsh::to_vec(&debit).unwrap().len(),DEBIT_MAX_BYTES);
        assert_eq!(debit.input_utxo_daa,12);
        assert_ne!(debit.input_utxo_daa,receipt.source_daa);
        assert_eq!(debit.remainder.unwrap().1,102);
        assert_eq!(borsh::to_vec(&TerminalReceipt{version:1,kind:3,at:h(9),daa:101}).unwrap().len(),TERMINAL_BYTES);
    }
    #[test]
    fn purpose_specific_partial_debits_preserve_fee_and_unplanned_bft() {
        let h=Hash64::from_u64_word;
        let source=TransactionOutpoint::new(h(1),0);
        let service=DebitReceipt::remainder_for(0,h(2),source,107,5).unwrap().unwrap();
        let market=DebitReceipt::remainder_for(1,h(2),service.0,service.1,90).unwrap().unwrap();
        let expiry=DebitReceipt::remainder_for(2,h(2),service.0,service.1,90).unwrap().unwrap();
        assert_eq!((service.1,market.1,expiry.1),(102,12,12));
        assert_ne!(market.0,expiry.0);
        assert!(DebitReceipt::remainder_for(0,h(2),source,107,108).is_err());
        assert!(DebitReceipt::remainder_for(0,h(2),source,107,0).is_err());
    }
}

#[cfg(test)]
pub(super) mod restore_tests {
    use super::*;
    use crate::palw_model_market_v1::moe2::{Moe2QuantityLimits,Moe2PriceLimits,Moe2WorkerPlan};
    use crate::palw_model_market_v1::moe2::settlement::Moe2PreDrawQuote;
    use std::collections::BTreeMap;

    pub(in crate::palw_state_v2::moe3_award) fn fixture(expiry:bool)->(crate::palw_kernel_route_v1::PalwKernelRouteStateV1,Hash64,LockedAward,AwardReceipt,IssuedFunding,MaturityReceipt){
        fixture_at(expiry,Hash64::from_u64_word(1),0)
    }

    // Separate identities for unrelated prior awards in the long-history reader regression.
    pub(in crate::palw_state_v2::moe3_award) fn fixture_at(expiry:bool,claim:Hash64,offset:u64)
        ->(crate::palw_kernel_route_v1::PalwKernelRouteStateV1,Hash64,LockedAward,AwardReceipt,IssuedFunding,MaturityReceipt){
        let h=|n:u64|Hash64::from_u64_word(offset+n);
        let source=h(2);
        let model=h(3);
        let source_root=h(4);
        let reservation_bytes=borsh::to_vec(&(source,source_root,100u128,100u64,
            vec![(model,1u128)],None::<BTreeMap<(u8,Hash64),u128>>)).unwrap();
        let digest=blake2b_simd::Params::new().hash_length(64).key(b"MISAKA/private/MOE3/reservation/v1").hash(&reservation_bytes);
        let mut attempt=[6;32];
        if offset!=0 {attempt[..8].copy_from_slice(&offset.to_be_bytes());}
        let funding=IssuedFunding{outpoint:TransactionOutpoint::new(h(5),1),output_value:107,attempt,
            source_daa:11,expiry_close_slot:expiry.then_some((h(7),2))};
        let receipt=AwardReceipt{source,block:h(8),work:h(9),model,reservation:h(10),
            miner:PalwBondKeyV2(TransactionOutpoint::new(h(11),0)),coinbase:100,purchase:70,lp_cash:20,panel:5,bft:5,
            bft_authority:h(12),bft_paid:false,deadline:200,market_terminal:None,unallocated_cash:0,gross_atoms:0,lp_atoms:0,miner_atoms:0};
        let offer=Moe2PreDrawQuote{funding_bond:receipt.miner,model,artifact_root:h(13),policy:h(14),quote_anchor:h(15),
            valid_from:10,deadline:200,limits:Moe2QuantityLimits{max_reward:100,max_purchase_sompi:70,min_out:1,
                max_purchase_units:1000,max_lp_sompi:20,max_lp_units:1000},plan:Moe2WorkerPlan::Moe3Atoms,
            price_limits:Moe2PriceLimits{max_output_slippage_bps:100,max_purchase_impact_bps:100}};
        let locked=LockedAward{subject:h(16),policy:h(17),award_daa:12,award_blue:20,output_remainder:7,
            bft_service_planned:false,market:PendingMarket{claim,source_root,reservation_digest:Hash64::from_bytes(*digest.as_array()),
                reservation_bytes,offer,anchor:MarketAmounts{virtual_cash:1000,real_cash:1000,seed_floor:0,
                    inventory:1000,holders:0,retired:0,issued:1000}},service:vec![(h(18),5)]};
        let mut route=crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(
            crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(19),h(20)),None,Default::default());
        route.aux.insert((TABLE,[super::super::super::qf1_terminal_court::DEFERRED_AWARD_CONTRACT.as_slice(),claim.as_byte_slice()].concat()),
            borsh::to_vec(&(locked.policy,30u64,1u64)).unwrap());
        route.aux.insert((TABLE,[super::super::super::qf1_terminal_court::POST_FINAL_SUBJECT.as_slice(),claim.as_byte_slice()].concat()),
            borsh::to_vec(&locked.subject).unwrap());
        for (tag,bytes) in [(b'L',borsh::to_vec(&locked).unwrap()),(b'r',borsh::to_vec(&receipt).unwrap()),(b'U',borsh::to_vec(&funding).unwrap())] {
            route.aux.insert((TABLE,row(tag,claim.as_byte_slice())),bytes);
        }
        let maturity=MaturityReceipt{version:1,award:receipt.block,subject:locked.subject,policy:locked.policy,
            matured_at:h(21),matured_daa:100,funding_outpoint:funding.outpoint,funding_value:107,
            funding_utxo_daa:12,source_daa:11,expiry_source:expiry,close:h(7),slot:2,frontier_blue:20,frontier:receipt.block,
            anchors:vec![EconomicAnchorRow{ordinal:1,claim:h(22),subject:h(23),block:h(24),daa:14,blue:21}]};
        (route,claim,locked,receipt,funding,maturity)
    }

    pub(in crate::palw_state_v2::moe3_award) fn selected_status_fixture() -> (PalwChainStateV2, Hash64) {
        use crate::palw_state_v2::{PalwBlockContextV2, qf1_terminal_court::post_final_tests::selected_anchor_fixture};
        let h = Hash64::from_u64_word;
        let (mut state, _) = selected_anchor_fixture();
        // At offset 85 the original locked subject is 101, the first
        // selected Final in the shared fixture. Its own ordinal cannot count.
        let (mut route, claim, mut locked, mut award, funding, _) = fixture_at(true, h(11), 85);
        locked.award_blue = 21;
        award.block = h(401);
        route.aux.insert((TABLE, row(b'L', claim.as_byte_slice())), borsh::to_vec(&locked).unwrap());
        route.aux.insert((TABLE, row(b'r', claim.as_byte_slice())), borsh::to_vec(&award).unwrap());
        for key in [
            row(b's', award.source.as_byte_slice()), funding_owner_key(funding.outpoint),
            row(b'w', award.work.as_byte_slice()), row(b'a', &funding.attempt),
        ] {
            route.aux.insert((TABLE, key), borsh::to_vec(&claim).unwrap());
        }
        for (k, v) in route.aux.iter() {
            state.kernel_route.as_mut().unwrap().aux.insert(k.clone(), v.clone());
        }
        state.safe_frontier = award.block;
        state.safe_frontier_blue_score = locked.award_blue;
        state.set_last_point_for_tests(Some(PalwBlockContextV2 { block:h(500), daa_score:14, blue_score:30, subsidy:0 }));
        (state, claim)
    }

    #[test]
    fn deferred_quantity_requires_selected_owners_after_restore() {
        let (mut state, claim) = selected_status_fixture();
        let parent = state.last_point().unwrap().block;
        let first = state.moe3_confirmation_context(claim, parent).unwrap().unwrap();
        let award = state.moe3_award_receipt(claim).unwrap();
        let funding = state.moe3_issued_funding(claim).unwrap();
        for key in [
            row(b's', award.source.as_byte_slice()), funding_owner_key(funding.outpoint),
            row(b'w', award.work.as_byte_slice()), row(b'a', &funding.attempt),
        ] {
            let k = (TABLE, key);
            let original = state.kernel_route.as_mut().unwrap().aux.remove(&k).unwrap();
            assert!(state.moe3_confirmation_context(claim, parent).is_err());
            let wrong = borsh::to_vec(&Hash64::from_u64_word(777)).unwrap();
            state.kernel_route.as_mut().unwrap().aux.insert(k.clone(), wrong);
            assert!(state.moe3_deferred_award_status_with_history(claim, |_, _| true).is_err());
            state.kernel_route.as_mut().unwrap().aux.insert(k, original);
            assert_eq!(state.moe3_confirmation_context(claim, parent).unwrap(), Some(first));
            let restored = state.moe3_deferred_award_status_with_history(claim, |_, _| true).unwrap().unwrap();
            assert_eq!(restored["confirmationQuantity"]["certifiedDepth"], 1);
        }
    }

    #[test]
    fn gc2_confirmation_owner_never_falls_back_to_a_legacy_label() {
        use crate::palw_state_v2::gc2_original_receipt::CONSUMED_ATTEMPT;
        let (mut state, claim, _, award, funding, _, _) =
            worker_forfeiture::tests::restorable_gc2_maturity_version(true);
        let source = state.gc2_original_source(claim).unwrap().unwrap();
        let k = (TABLE, [CONSUMED_ATTEMPT, source.subject.attempt.as_byte_slice()].concat());
        let alias = (TABLE, row(b'a', &funding.attempt));
        let original = state.kernel_route.as_mut().unwrap().aux.remove(&k).unwrap();
        state.kernel_route.as_mut().unwrap().aux.insert(alias.clone(), borsh::to_vec(&claim).unwrap());
        assert!(!state.confirmation_owners_match(claim, &award, &funding).unwrap());
        let foreign = borsh::to_vec(&(Hash64::from_u64_word(777), award.work)).unwrap();
        state.kernel_route.as_mut().unwrap().aux.insert(k.clone(), foreign);
        assert!(!state.confirmation_owners_match(claim, &award, &funding).unwrap());
        state.kernel_route.as_mut().unwrap().aux.remove(&alias);
        state.kernel_route.as_mut().unwrap().aux.insert(k, original);
        assert!(state.confirmation_owners_match(claim, &award, &funding).unwrap());
    }

    #[test]
    fn missing_or_malformed_award_cannot_reopen_unissued_demand() {
        let (mut state, claim) = selected_status_fixture();
        let parent = state.last_point().unwrap().block;
        let k = (TABLE, row(b'r', claim.as_byte_slice()));
        let award = state.kernel_route.as_mut().unwrap().aux.remove(&k).unwrap();
        for bad in [None, Some(vec![0])] {
            if let Some(raw) = bad {
                state.kernel_route.as_mut().unwrap().aux.insert(k.clone(), raw);
            }
            assert_eq!(state.moe3_confirmation_context(claim, parent).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        }
        state.kernel_route.as_mut().unwrap().aux.insert(k, award);
        assert!(state.moe3_confirmation_context(claim, parent).unwrap().is_some());
    }

    #[test]
    fn confirmation_context_rejects_equal_daa_sibling_and_restores_original_limits_once() {
        use crate::palw_state_v2::{PalwBlockContextV2, qf1_terminal_court::key};
        let h = Hash64::from_u64_word;
        let (mut state, claim) = selected_status_fixture();
        let selected = *state.last_point().unwrap();
        let first = state.moe3_confirmation_context(claim, selected.block).unwrap().unwrap();
        assert_eq!(first.claim, claim);
        assert_eq!(first.original_deadline_daa, 13);
        assert_eq!(first.last_award_daa, Some(30));
        assert_eq!(first.quote_deadline_daa, 200);
        assert_eq!(first.gc2, None);
        let sibling = PalwBlockContextV2 { block: h(503), ..selected };
        state.set_last_point_for_tests(Some(sibling));
        assert_eq!(state.moe3_confirmation_context(claim, selected.block).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
        let hold = (TABLE, key(b'O', &claim.as_bytes()));
        state.kernel_route.as_mut().unwrap().aux.insert(hold.clone(), borsh::to_vec(&(1u32, false)).unwrap());
        assert!(state.moe3_confirmation_context(claim, sibling.block).unwrap().is_none());
        let held = state.moe3_deferred_award_status_with_history(claim, |_, _| true).unwrap().unwrap();
        assert!(held["confirmationQuantity"].is_null() && held["confirmationContext"].is_null());
        // An adverse verdict keeps the debt inactive after the pending
        // counter returns to zero. Only undo restores the previous branch.
        state.kernel_route.as_mut().unwrap().aux.insert(hold.clone(), borsh::to_vec(&(0u32, true)).unwrap());
        assert!(state.moe3_confirmation_context(claim, sibling.block).unwrap().is_none());
        state.kernel_route.as_mut().unwrap().aux.remove(&hold);
        state.set_last_point_for_tests(Some(selected));
        let root = state.state_root();
        for _ in 0..2 {
            assert_eq!(state.moe3_confirmation_context(claim, selected.block).unwrap(), Some(first));
            let restored = state.moe3_deferred_award_status_with_history(claim, |_, _| true).unwrap().unwrap();
            assert_eq!(restored["confirmationContext"], serde_json::to_value(first).unwrap());
            assert_eq!(restored["confirmationQuantity"]["certifiedDepth"], 1);
            assert_eq!(state.state_root(), root);
        }
    }

    #[test]
    fn deferred_status_distinguishes_missing_history_from_zero_and_ready() {
        let (state, claim) = selected_status_fixture();
        let missing = state.moe3_deferred_award_status(claim).unwrap().unwrap();
        assert_eq!(missing["economicPendingReason"], "selected-ancestry-unavailable");
        assert!(missing["eligibleLaterAnchorsUpToRequired"].is_null());
        assert!(missing["confirmationQuantity"].is_null());
        let other = state.moe3_deferred_award_status_with_history(claim, |_, _| false).unwrap().unwrap();
        assert_eq!(other["eligibleLaterAnchorsUpToRequired"], 0);
        assert_eq!(other["confirmationQuantity"]["missingDepth"], 1);
        assert_eq!(other["economicConditionsMet"], false);
        let ok = state.moe3_deferred_award_status_with_history(claim, |_, _| true).unwrap().unwrap();
        assert_eq!(ok["g14FinalPosition"]["ordinal"], "1");
        assert_eq!(ok["eligibleLaterAnchorsUpToRequired"], 1);
        assert_eq!(ok["confirmationQuantity"]["certifiedDepth"], 1);
        assert_eq!(ok["confirmationQuantity"]["missingDepth"], 0);
        assert!(ok["confirmationQuantity"]["work"].is_null());
        assert_eq!(ok["economicConditionsMet"], true);
        assert_eq!(ok["maturityCommitted"], false);
        assert_eq!(ok["spendable"], false);
    }

    #[test]
    fn restored_g14_maturity_rejects_award_and_release_as_confirmers() {
        let (_, claim, locked, award, funding, mut receipt) = fixture(true);
        receipt.check(claim, &locked, &award, &funding, 1).unwrap();
        for block in [award.block, receipt.matured_at, Hash64::default()] {
            receipt.anchors[0].block = block;
            assert!(receipt.check(claim, &locked, &award, &funding, 1).is_err());
        }
    }

    fn mature_service(route:&mut PalwKernelRouteStateV1,claim:Hash64,maturity:&MaturityReceipt)->(TransactionOutpoint,u64){
        let debit=DebitReceipt::new(0,claim,maturity,maturity.matured_at,maturity.matured_daa,
            maturity.funding_outpoint,maturity.funding_value,5).unwrap();
        route.aux.insert((TABLE,claim_key(MATURE,claim)),borsh::to_vec(maturity).unwrap());
        route.aux.insert((TABLE,debit_key(claim,0)),borsh::to_vec(&debit).unwrap());
        debit.remainder.unwrap()
    }

    #[test]
    fn mature_service_releases_once_while_legacy_expiry_keeps_market_and_fee(){
        let (mut route,claim,locked,mut receipt,funding,maturity)=fixture(false);
        locked.check(&route,claim,&receipt,&funding).unwrap();
        let encoded=borsh::to_vec(&locked).unwrap();
        assert_eq!(borsh::to_vec(&LockedAward::decode_bounded(&encoded,encoded.len()).unwrap()).unwrap(),encoded);
        let mut forged=encoded.clone();forged[345..349].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(LockedAward::decode_bounded(&forged,forged.len()).is_err());
        let current=mature_service(&mut route,claim,&maturity);
        assert_eq!(current.1,102);
        assert_eq!(custody_opening(&route,claim,&locked,&receipt,&funding).unwrap().current,Some(current));
        let terminal=TerminalReceipt{version:1,kind:3,at:Hash64::from_u64_word(30),daa:201};
        receipt.market_terminal=Some(terminal.at);receipt.unallocated_cash=90;
        route.aux.insert((TABLE,claim_key(TERMINAL,claim)),borsh::to_vec(&terminal).unwrap());
        assert_eq!(custody_opening(&route,claim,&locked,&receipt,&funding).unwrap().current,Some(current));
        let service=route.aux.remove(&(TABLE,debit_key(claim,0))).unwrap();
        assert!(custody_opening(&route,claim,&locked,&receipt,&funding).is_err());
        route.aux.insert((TABLE,debit_key(claim,0)),service);
        route.aux.insert((TABLE,debit_key(claim,2)),borsh::to_vec(&DebitReceipt::new(2,claim,&maturity,
            terminal.at,201,current.0,current.1,90).unwrap()).unwrap());
        assert!(custody_opening(&route,claim,&locked,&receipt,&funding).is_err());
    }

    #[test]
    fn mature_v2_expiry_burns_only_market_and_requires_exact_source_chain(){
        let (mut route,claim,locked,mut receipt,funding,maturity)=fixture(true);
        let current=mature_service(&mut route,claim,&maturity);
        let terminal=TerminalReceipt{version:1,kind:2,at:Hash64::from_u64_word(30),daa:201};
        let debit=DebitReceipt::new(2,claim,&maturity,terminal.at,201,current.0,current.1,90).unwrap();
        receipt.market_terminal=Some(terminal.at);receipt.unallocated_cash=90;
        let burn=market_expiry::MarketBurn{claim,outpoint:current.0,reference:maturity.reference(claim,&funding,&receipt),
            input_sompi:current.1,burned_sompi:90,deadline:200,source_daa:11};
        route.aux.insert((TABLE,claim_key(TERMINAL,claim)),borsh::to_vec(&terminal).unwrap());
        route.aux.insert((TABLE,debit_key(claim,2)),borsh::to_vec(&debit).unwrap());
        route.aux.insert((TABLE,claim_key(market_expiry::BURN,claim)),borsh::to_vec(&(terminal.at,burn)).unwrap());
        assert_eq!(custody_opening(&route,claim,&locked,&receipt,&funding).unwrap().current.unwrap().1,12);
        let mut wrong=debit.clone();wrong.input_utxo_daa=funding.source_daa;
        route.aux.insert((TABLE,debit_key(claim,2)),borsh::to_vec(&wrong).unwrap());
        assert!(custody_opening(&route,claim,&locked,&receipt,&funding).is_err());
        route.aux.insert((TABLE,debit_key(claim,2)),borsh::to_vec(&debit).unwrap());
        let mut changed=receipt.clone();changed.purchase-=1;changed.lp_cash+=1;
        assert!(custody_opening(&route,claim,&locked,&changed,&funding).is_err());
    }

    #[test]
    fn mature_fill_needs_inclusive_original_quote_and_authenticated_price(){
        let (mut route,claim,locked,mut receipt,funding,maturity)=fixture(false);
        let current=mature_service(&mut route,claim,&maturity);
        let terminal=TerminalReceipt{version:1,kind:1,at:Hash64::from_u64_word(30),daa:200};
        let debit=DebitReceipt::new(1,claim,&maturity,terminal.at,200,current.0,current.1,90).unwrap();
        receipt.market_terminal=Some(terminal.at);receipt.gross_atoms=700;receipt.lp_atoms=200;receipt.miner_atoms=500;
        route.aux.insert((TABLE,claim_key(TERMINAL,claim)),borsh::to_vec(&terminal).unwrap());
        route.aux.insert((TABLE,debit_key(claim,1)),borsh::to_vec(&debit).unwrap());
        assert!(custody_opening(&route,claim,&locked,&receipt,&funding).is_err());
        route.aux.insert((TABLE,claim_key(PRICE,claim)),borsh::to_vec(&(terminal.at,200u64)).unwrap());
        assert_eq!(custody_opening(&route,claim,&locked,&receipt,&funding).unwrap().current.unwrap().1,12);
        let mut late=terminal;late.daa=201;
        route.aux.insert((TABLE,claim_key(TERMINAL,claim)),borsh::to_vec(&late).unwrap());
        assert!(custody_opening(&route,claim,&locked,&receipt,&funding).is_err());
    }
}
