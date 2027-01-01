//! Actual ordinary UTXO acceptance owns the transfer seal and debit receipt.
use super::*;
#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub(super) struct FeeOpening {
    pub instruction:MinimalReviewFeeInstructionV1,pub lease:Hash64,pub source:PalwBlockContextV2,pub source_index:u32,
    pub transaction:Hash64,pub transaction_hash:Hash64,pub entry_hash:Hash64,
    pub input:TransactionOutpoint,pub input_amount:u64,pub payer:Hash64,pub recipient:Hash64,
    pub service_sompi:u64,pub transaction_fee_sompi:u64,pub change:TransactionOutpoint,pub change_amount:u64,
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct VerifiedReviewFeeTransferV1 {opening:FeeOpening}
impl VerifiedReviewFeeTransferV1 {
    pub fn transaction_id(&self)->Hash64{self.opening.transaction}
    pub fn permits_input(&self,input:TransactionOutpoint)->bool{input==self.opening.input}
    pub fn change(&self)->Option<TransactionOutpoint>{Some(self.opening.change)}
    pub fn matches(&self,tx:&Transaction,entries:&[UtxoEntry])->bool{
        entries.len()==1 && tx.id_is_current() && tx.id()==self.opening.transaction && hash(tx)==self.opening.transaction_hash
            && digest(b"MISAKA/PALW/MinimalGC2/fee-input-entry/v2",&entries[0])==self.opening.entry_hash
    }
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct MinimalReviewFeeDebitV1 {transfer:VerifiedReviewFeeTransferV1,parent:Hash64,accepted:PalwBlockContextV2}
impl MinimalReviewFeeDebitV1 {pub fn transfer(&self)->&VerifiedReviewFeeTransferV1{&self.transfer}}
#[derive(Clone,Debug,PartialEq,Eq,BorshSerialize,BorshDeserialize)]
pub struct MinimalReviewFeePaymentV1 {pub(super) opening:FeeOpening,pub accepted:PalwBlockContextV2}
impl MinimalReviewFeePaymentV1 {
    pub(super) fn empty()->Self{
        Self{opening:FeeOpening{instruction:MinimalReviewFeeInstructionV1{version:0,offer:Hash64::default(),
            claim:Hash64::default(),allocation:Hash64::default(),role:ReviewRoleV1::G14,position:0,sequence:0},
            lease:Hash64::default(),source:slots::empty_point(),source_index:0,transaction:Hash64::default(),
            transaction_hash:Hash64::default(),entry_hash:Hash64::default(),input:TransactionOutpoint::new(Hash64::default(),0),
            input_amount:0,payer:Hash64::default(),recipient:Hash64::default(),service_sompi:0,transaction_fee_sompi:0,
            change:TransactionOutpoint::new(Hash64::default(),0),change_amount:0},accepted:slots::empty_point()}
    }
    pub fn offer(&self)->Hash64{self.opening.instruction.offer}
    pub fn allocation(&self)->Hash64{self.opening.instruction.allocation}
    pub fn service_sompi(&self)->u64{self.opening.service_sompi}
    pub fn transaction_fee_sompi(&self)->u64{self.opening.transaction_fee_sompi}
}
impl PalwChainStateV2 {
    pub fn minimal_review_fee_payment(&self,transaction:Hash64)->io::Result<Option<MinimalReviewFeePaymentV1>>{
        let Some(route)=&self.kernel_route else{return Ok(None)};let mut found=None;
        for ((t,k),raw) in route.aux.range((TABLE,PAID.to_vec())..){
            if *t!=TABLE||!k.starts_with(PAID){break}
            let slot:PaymentSlot=borsh::from_slice(raw)?;slot.validate()?;
            if *k!=payment_key(slot.offer,slot.role){return Err(invalid("payment slot key mismatch"))}
            if slot.paid&&slot.payment.opening.transaction==transaction{
                if found.is_some(){return Err(invalid("actual fee transaction has multiple native owners"))}
                found=Some(slot.payment);
            }
        }Ok(found)
    }
}
/// Read-only relay/template qualification. This creates neither a source
/// opening nor a debit. The ordinary payer script must still be validated.
pub fn verify_live_payment(params:&Params,state:&PalwChainStateV2,
    carrier:&impl VerifiableTransaction)->io::Result<Option<MinimalReviewFeeQuoteV1>> {
    if !carrier.tx().payload.starts_with(crate::palw_minimal_review_v1::fees::TAG){return Ok(None)}
    let instruction=MinimalReviewFeeInstructionV1::decode(&carrier.tx().payload)?;
    let entry=carrier.utxo(0).ok_or_else(||invalid("review fee has no populated ordinary source"))?;
    let output=carrier.tx().outputs.iter().try_fold(0u64,|n,o|n.checked_add(o.value)).ok_or_else(||invalid("review fee outputs overflow"))?;
    let txfee=entry.amount.checked_sub(output).filter(|n|*n>0).ok_or_else(||invalid("review fee has no positive ordinary transaction fee"))?;
    let Some(quote)=state.minimal_review_fee_quote(instruction.offer,instruction.allocation,txfee)? else{return Ok(None)};
    if instruction!=quote.instruction{return Err(invalid("review fee changes its exact role, position or native input sequence"))}
    quote.verify_transaction(params,carrier)?;
    let parent=state.last_point().ok_or_else(||invalid("review fee lacks native selected context"))?;
    if entry.is_coinbase && entry.block_daa_score.checked_add(params.coinbase_spend_maturity()).is_none_or(|m|m>parent.daa_score){
        return Err(invalid("review fee source has not matured"));
    }
    Ok(Some(quote))
}
pub fn verify_transfer(params:&Params,native:&dyn ConsensusApi,state:&PalwChainStateV2,
    source:Hash64,index:u32,carrier:&impl VerifiableTransaction)->io::Result<Option<VerifiedReviewFeeTransferV1>> {
    let Some(quote)=verify_live_payment(params,state,carrier)? else{return Ok(None)};
    let instruction=quote.instruction;
    let entry=carrier.utxo(0).ok_or_else(||invalid("review fee input unavailable"))?;
    let txfee=quote.transaction_fee_sompi;
    let block=match native.get_block(source) {
        Err(crate::errors::consensus::ConsensusError::BlockNotFound(_))=>native.palw_qf1_source_body(source),
        value=>value,
    }.map_err(|e|io::Error::new(io::ErrorKind::WouldBlock,e.to_string()))?;
    crate::palw_tb1::verify_accepted_body(&block,source).map_err(|e|match e {
        crate::palw_native_resource_v1::NativeDecodeErrorV1::Resource(e)=>io::Error::new(io::ErrorKind::WouldBlock,e.to_string()),
        crate::palw_native_resource_v1::NativeDecodeErrorV1::Decode(())=>invalid("review fee body differs from its authenticated native commitment"),
    })?;
    if index==0 || block.transactions.get(index as usize).is_none_or(|t|t.id()!=carrier.tx().id()||hash(t)!=hash(carrier.tx())) {
        return Err(invalid("review fee source differs from its actual signed transaction body"));
    }
    let account=read::<FeeAccount>(state,key(ACCOUNT,instruction.offer))?.ok_or_else(||invalid("review fee lost account"))?;
    let opening=FeeOpening {instruction,lease:account.lease,
        source:PalwBlockContextV2 {block:source,daa_score:block.header.daa_score,blue_score:block.header.blue_score,subsidy:0},source_index:index,
        transaction:carrier.tx().id(),transaction_hash:hash(carrier.tx()),
        entry_hash:digest(b"MISAKA/PALW/MinimalGC2/fee-input-entry/v2",entry),input:quote.input,input_amount:quote.input_amount,
        payer:kaspa_hashes::blake2b_512_address_payload(&quote.payer_key),recipient:quote.recipient,service_sompi:quote.service_sompi,
        transaction_fee_sompi:txfee,change:TransactionOutpoint::new(carrier.tx().id(),1),change_amount:quote.change_sompi};
    Ok(Some(VerifiedReviewFeeTransferV1 {opening}))
}
pub fn verify_debit(params:&Params,native:&dyn ConsensusApi,state:&PalwChainStateV2,parent:Hash64,
    accepted:PalwBlockContextV2,source:Hash64,index:u32,carrier:&impl VerifiableTransaction)->io::Result<Option<MinimalReviewFeeDebitV1>> {
    let previous=state.last_point().ok_or_else(||invalid("review debit lacks selected parent"))?;
    if previous.block!=parent || accepted.block==parent || accepted.block==source || accepted.block==Hash64::default()
        || accepted.blue_score<=previous.blue_score || accepted.daa_score<previous.daa_score {
        return Err(invalid("review debit is not an actual later ordinary accepting point"));
    }
    let Some(transfer)=verify_transfer(params,native,state,source,index,carrier)? else{return Ok(None)};
    if accepted.blue_score<=transfer.opening.source.blue_score{return Err(invalid("review payment precedes its source body"))}
    Ok(Some(MinimalReviewFeeDebitV1 {transfer,parent,accepted}))
}
// One append-only balance transition for the live transfer and journal replay.
pub(super) fn advance_account(a: &mut FeeAccount, o: &FeeOpening) -> Result<(), PalwStateV2Error> {
    a.paid.validate().map_err(|_| INVALID)?;
    o.instruction.validate().map_err(|_| INVALID)?;
    if a.offer != o.instruction.offer || a.lease != o.lease || a.payer != o.payer
        || a.claim.value != Some(o.instruction.claim) || a.released.value.is_some()
        || a.sequence as usize != a.paid.len() || a.sequence != o.instruction.sequence
        || a.head != o.input || a.remaining != o.input_amount || o.input == o.change
        || o.change != TransactionOutpoint::new(o.transaction, 1)
        || o.service_sompi == 0 || o.transaction_fee_sompi == 0 || o.change_amount == 0
        || o.service_sompi.checked_add(o.transaction_fee_sompi).and_then(|v| v.checked_add(o.change_amount)) != Some(a.remaining)
    {
        return Err(INVALID);
    }
    a.head=o.change;a.remaining=o.change_amount;a.sequence=a.sequence.checked_add(1).ok_or(INVALID)?;
    a.service_paid=a.service_paid.checked_add(o.service_sompi).ok_or(INVALID)?;
    a.transaction_fees=a.transaction_fees.checked_add(o.transaction_fee_sompi).ok_or(INVALID)?;
    a.paid.insert(o.instruction.allocation,o.transaction)?;
    a.paid.validate().map_err(|_| INVALID)
}

pub(in crate::palw_state_v2) fn fold_debit(b:&mut TransitionBuilder<'_>,parent:&PalwChainStateV2,point:&PalwBlockContextV2,
    debit:&MinimalReviewFeeDebitV1)->Result<(),PalwStateV2Error>{
    let o=&debit.transfer.opening;let id=o.instruction.offer;
    let mut a=read::<FeeAccount>(&b.state,key(ACCOUNT,id)).map_err(|_|INVALID)?.ok_or(INVALID)?;
    if parent.last_point().is_none_or(|p|p.block!=debit.parent) || *point!=debit.accepted
        || read::<Hash64>(&b.state,lock_key(o.input)).map_err(|_|INVALID)?!=Some(id)
        || read::<Hash64>(&b.state,lock_key(o.change)).map_err(|_|INVALID)?.is_some()
        || b.state.minimal_review_fee_payment(o.transaction).map_err(|_|INVALID)?.is_some(){return Err(INVALID)}
    let quote=b.state.minimal_review_fee_quote(id,o.instruction.allocation,o.transaction_fee_sompi).map_err(|_|INVALID)?.ok_or(INVALID)?;
    if quote.instruction!=o.instruction || quote.recipient!=o.recipient || quote.service_sompi!=o.service_sompi || quote.change_sompi!=o.change_amount
        || o.change!=TransactionOutpoint::new(o.transaction,1){return Err(INVALID)}
    advance_account(&mut a, o)?;
    check_account(&b.state,&a).map_err(|_|INVALID)?;
    let receipt_key=payment_key(id,o.instruction.role);
    let mut slot=read::<PaymentSlot>(&b.state,receipt_key.clone()).map_err(|_|INVALID)?.ok_or(INVALID)?;
    if slot.paid||slot.offer!=id||slot.lease!=a.lease||slot.role!=o.instruction.role{return Err(INVALID)}
    slot.paid=true;slot.payment=MinimalReviewFeePaymentV1 {opening:o.clone(),accepted:*point};
    slots::replace_lock(b,a.lease,o.input,o.change,id)?;
    write(b,a.lease,receipt_key,Some(&slot))?;
    write(b,a.lease,key(ACCOUNT,id),Some(&a))
}
crate::palw_native_resource_v1::native_struct!(FeeOpening;instruction,lease,source,source_index,transaction,transaction_hash,entry_hash,
    input,input_amount,payer,recipient,service_sompi,transaction_fee_sompi,change,change_amount);
crate::palw_native_resource_v1::wire::wire_struct!(FeeOpening;MinimalReviewFeeInstructionV1,Hash64,PalwBlockContextV2,u32,
    Hash64,Hash64,Hash64,TransactionOutpoint,u64,Hash64,Hash64,u64,u64,TransactionOutpoint,u64);
crate::palw_native_resource_v1::native_struct!(VerifiedReviewFeeTransferV1;opening);
crate::palw_native_resource_v1::native_struct!(MinimalReviewFeeDebitV1;transfer,parent,accepted);
crate::palw_native_resource_v1::native_struct!(MinimalReviewFeePaymentV1;opening,accepted);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalReviewFeePaymentV1;FeeOpening,PalwBlockContextV2);

impl PalwChainStateV2 {
    /// Read a fee change only in the state immediately after its actual
    /// acceptance. The service payment (#0) stays ordinary. Its change
    /// (#1) was reserved for the whole acceptance even if the last
    /// obligation released the account during the same fold.
    pub fn minimal_review_fee_change_v1(
        &self,
        instruction: &MinimalReviewFeeInstructionV1,
        transaction: Hash64,
        signed: Hash64,
    ) -> io::Result<Option<TransactionOutpoint>> {
        instruction.validate()?;
        let Some(point) = self.last_point().filter(|_| self.kernel_route.is_some()) else {
            return Err(invalid("review fee acceptance state unavailable"));
        };
        let offer = instruction.offer;
        let account = read::<FeeAccount>(self, key(ACCOUNT, offer))?;
        let slot = read::<PaymentSlot>(self, payment_key(offer, instruction.role))?;
        let (account, slot) = match (account, slot) {
            (None, None) => return Ok(None),
            (Some(a), Some(s)) => (a, s),
            _ => return Err(invalid("incomplete review fee receipt")),
        };
        slot.validate()?;
        if account.offer != offer || slot.offer != offer || slot.role != instruction.role || slot.lease != account.lease {
            return Err(invalid("review fee slot differs from its account"));
        }
        let current = slot.payment;
        let o = &current.opening;
        if !slot.paid || o.transaction != transaction {
            if account.paid.iter().any(|(_, id)| *id == transaction) {
                return Err(invalid("review fee payment missing from its own slot"));
            }
            return Ok(None);
        }
        if o.instruction != *instruction || o.transaction_hash != signed {
            return Err(invalid("review fee instruction or signed transaction changed"));
        }
        if current.accepted.block != point.block {
            return Ok(None);
        }
        if current.accepted != *point {
            return Err(invalid("review fee acceptance clock changed"));
        }
        check_account(self, &account)?;
        // The two fixed paid roles can occur in either order. Only the
        // other slot can supply the input to the second payment.
        let previous = match instruction.sequence {
            0 => None,
            1 => {
                let role = match instruction.role {
                    ReviewRoleV1::G14 => ReviewRoleV1::GateC,
                    ReviewRoleV1::GateC => ReviewRoleV1::G14,
                };
                let prior = read::<PaymentSlot>(self, payment_key(offer, role))?
                    .ok_or_else(|| invalid("review fee predecessor unavailable"))?;
                prior.validate()?;
                if !prior.paid || prior.role != role {
                    return Err(invalid("review fee predecessor is not the other paid role"));
                }
                Some(prior.payment)
            }
            _ => return Err(invalid("review fee sequence exceeds the reserved slots")),
        };
        review_change(&account, previous.as_ref(), &current).map(Some)
    }
}

pub(super) fn review_change(
    account: &FeeAccount,
    previous: Option<&MinimalReviewFeePaymentV1>,
    current: &MinimalReviewFeePaymentV1,
) -> io::Result<TransactionOutpoint> {
    account.paid.validate()?;
    if account.paid.len() != 1 + usize::from(previous.is_some()) {
        return Err(invalid("review change lacks its exact paid sequence"));
    }
    let mut input = account.original_input;
    let mut amount = account.initial_amount;
    let mut last = account.accepted;
    let mut service = 0u64;
    let mut fees = 0u64;
    for (i, payment) in previous.into_iter().chain([current]).enumerate() {
        let o = &payment.opening;
        if o.instruction.offer != account.offer
            || o.lease != account.lease
            || account.claim.value != Some(o.instruction.claim)
            || o.payer != account.payer
            || o.instruction.sequence as usize != i
            || !history::later(last, payment.accepted)
            || payment.accepted.block == o.source.block
            || payment.accepted.blue_score <= o.source.blue_score
            || account.paid.iter().nth(i) != Some((&o.instruction.allocation, &o.transaction))
            || o.input != input
            || o.input_amount != amount
            || i != 0 && !history::matches_change_entry(o, last.daa_score)
            || o.service_sompi == 0
            || o.transaction_fee_sompi == 0
            || o.change != TransactionOutpoint::new(o.transaction, 1)
            || o.change_amount == 0
            || o.service_sompi.checked_add(o.transaction_fee_sompi).and_then(|v| v.checked_add(o.change_amount)) != Some(amount)
        {
            return Err(invalid("review fee does not spend and continue its original balance"));
        }
        service = service.checked_add(o.service_sompi).ok_or_else(|| invalid("review service overflow"))?;
        fees = fees.checked_add(o.transaction_fee_sompi).ok_or_else(|| invalid("review fee overflow"))?;
        input = o.change;
        amount = o.change_amount;
        last = payment.accepted;
    }
    if account.released.value.is_some_and(|(at, _)| !history::release_after(last, at))
        || account.head != input
        || account.remaining != amount
        || account.sequence != 1 + u32::from(previous.is_some())
        || account.service_paid != service
        || account.transaction_fees != fees
    {
        return Err(invalid("review fee change is not the accepted account head"));
    }
    Ok(input)
}

#[cfg(test)]
#[test]
fn same_acceptance_review_change_replays_both_fees_after_account_release() {
    let h = Hash64::from_u64_word;
    let at = |n| PalwBlockContextV2 { block: h(n), daa_score: n, blue_score: n, subsidy: 0 };
    let original = TransactionOutpoint::new(h(1), 3);
    let receipt = |role, sequence: u32, input, amount: u64, n: u64| MinimalReviewFeePaymentV1 {
        accepted: at(n),
        opening: FeeOpening {
            instruction: MinimalReviewFeeInstructionV1 {
                version: 2,
                offer: h(2),
                claim: h(3),
                allocation: h(n + 1),
                role,
                position: 0,
                sequence,
            },
            lease: h(4),
            source: at(n - 1),
            source_index: 1,
            transaction: h(n),
            transaction_hash: h(n + 2),
            entry_hash: h(n + 3),
            input,
            input_amount: amount,
            payer: h(5),
            recipient: h(6),
            service_sompi: 7,
            transaction_fee_sompi: 2,
            change: TransactionOutpoint::new(h(n), 1),
            change_amount: amount - 9,
        },
    };
    let first = receipt(ReviewRoleV1::GateC, 0, original, 30, 10);
    let mut second = receipt(ReviewRoleV1::G14, 1, first.opening.change, 21, 20);
    let entry = UtxoEntry::new(21, crate::mldsa87_primitives::p2pkh_mldsa87_spk(&h(5).as_bytes()), 10, false);
    second.opening.entry_hash = digest(b"MISAKA/PALW/MinimalGC2/fee-input-entry/v2", &entry);
    let mut paid = PaidIndex::default();
    paid.insert(first.allocation(), first.opening.transaction).unwrap();
    paid.insert(second.allocation(), second.opening.transaction).unwrap();
    let account = FeeAccount {
        offer: h(2),
        lease: h(4),
        accepted: at(8),
        payer: h(5),
        original_input: original,
        initial_amount: 30,
        head: second.opening.change,
        remaining: 12,
        service_paid: 14,
        transaction_fees: 4,
        sequence: 2,
        claim: ClaimSlot { value: Some(h(3)) },
        paid,
        released: ReleaseSlot { value: Some((at(20), 5)) },
    };
    let mut opening = account.clone();
    opening.paid = PaidIndex::default();
    opening.paid.insert(first.allocation(), first.opening.transaction).unwrap();
    opening.sequence = 1;
    opening.head = first.opening.change;
    opening.remaining = first.opening.change_amount;
    opening.service_paid = first.opening.service_sompi;
    opening.transaction_fees = first.opening.transaction_fee_sompi;
    opening.released = ReleaseSlot::default();
    assert_eq!(review_change(&opening, None, &first).unwrap(), first.opening.change);
    assert_eq!(review_change(&account, Some(&first), &second).unwrap(), TransactionOutpoint::new(h(20), 1));
    assert!(review_change(&account, None, &second).is_err());
    let mut reversed = account.clone();
    reversed.paid = PaidIndex::default();
    reversed.paid.insert(second.allocation(), second.opening.transaction).unwrap();
    reversed.paid.insert(first.allocation(), first.opening.transaction).unwrap();
    assert!(review_change(&reversed, Some(&first), &second).is_err());
    let mut altered = second.clone();
    altered.opening.entry_hash = digest(b"MISAKA/PALW/MinimalGC2/fee-input-entry/v2", &UtxoEntry { block_daa_score: 9, ..entry });
    assert!(review_change(&account, Some(&first), &altered).is_err());
    let mut early = account.clone();
    early.released.value = Some((at(19), 5));
    assert!(review_change(&early, Some(&first), &second).is_err());
    assert!(!history::release_delta(&opening, &early, at(20)));
    assert!(history::release_delta(&opening, &account, at(20)));
    assert!(!history::release_delta(&early, &account, at(20)));
    let mut moved = second.clone();
    moved.accepted.daa_score = first.accepted.daa_score - 1;
    assert!(review_change(&account, Some(&first), &moved).is_err());
    let mut moved = second.clone();
    moved.opening.input = original;
    assert!(review_change(&account, Some(&first), &moved).is_err());
    let mut changed = second.clone();
    changed.opening.change.index = 0;
    assert!(review_change(&account, Some(&first), &changed).is_err());
    let mut changed = first;
    changed.opening.change_amount += 1;
    assert!(review_change(&account, Some(&changed), &second).is_err());
}
