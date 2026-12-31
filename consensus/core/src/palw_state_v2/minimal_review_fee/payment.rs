//! Actual ordinary UTXO acceptance owns the transfer seal and debit receipt.
use super::*;
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(super) struct FeeOpening {
    pub instruction: MinimalReviewFeeInstructionV1,
    pub lease: Hash64,
    pub source: PalwBlockContextV2,
    pub source_index: u32,
    pub transaction: Hash64,
    pub transaction_hash: Hash64,
    pub entry_hash: Hash64,
    pub input: TransactionOutpoint,
    pub input_amount: u64,
    pub payer: Hash64,
    pub recipient: Hash64,
    pub service_sompi: u64,
    pub transaction_fee_sompi: u64,
    pub change: TransactionOutpoint,
    pub change_amount: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedReviewFeeTransferV1 {
    opening: FeeOpening,
}
impl VerifiedReviewFeeTransferV1 {
    pub fn transaction_id(&self) -> Hash64 {
        self.opening.transaction
    }
    pub fn permits_input(&self, input: TransactionOutpoint) -> bool {
        input == self.opening.input
    }
    pub fn change(&self) -> Option<TransactionOutpoint> {
        Some(self.opening.change)
    }
    pub fn matches(&self, tx: &Transaction, entries: &[UtxoEntry]) -> bool {
        entries.len() == 1
            && tx.id_is_current()
            && tx.id() == self.opening.transaction
            && hash(tx) == self.opening.transaction_hash
            && digest(b"MISAKA/PALW/MinimalGC2/fee-input-entry/v2", &entries[0]) == self.opening.entry_hash
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MinimalReviewFeeDebitV1 {
    transfer: VerifiedReviewFeeTransferV1,
    parent: Hash64,
    accepted: PalwBlockContextV2,
}
impl MinimalReviewFeeDebitV1 {
    pub fn transfer(&self) -> &VerifiedReviewFeeTransferV1 {
        &self.transfer
    }
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalReviewFeePaymentV1 {
    pub(super) opening: FeeOpening,
    pub accepted: PalwBlockContextV2,
}
impl MinimalReviewFeePaymentV1 {
    pub(super) fn empty() -> Self {
        Self {
            opening: FeeOpening {
                instruction: MinimalReviewFeeInstructionV1 {
                    version: 0,
                    offer: Hash64::default(),
                    claim: Hash64::default(),
                    allocation: Hash64::default(),
                    role: ReviewRoleV1::G14,
                    position: 0,
                    sequence: 0,
                },
                lease: Hash64::default(),
                source: slots::empty_point(),
                source_index: 0,
                transaction: Hash64::default(),
                transaction_hash: Hash64::default(),
                entry_hash: Hash64::default(),
                input: TransactionOutpoint::new(Hash64::default(), 0),
                input_amount: 0,
                payer: Hash64::default(),
                recipient: Hash64::default(),
                service_sompi: 0,
                transaction_fee_sompi: 0,
                change: TransactionOutpoint::new(Hash64::default(), 0),
                change_amount: 0,
            },
            accepted: slots::empty_point(),
        }
    }
    pub fn offer(&self) -> Hash64 {
        self.opening.instruction.offer
    }
    pub fn allocation(&self) -> Hash64 {
        self.opening.instruction.allocation
    }
    pub fn service_sompi(&self) -> u64 {
        self.opening.service_sompi
    }
    pub fn transaction_fee_sompi(&self) -> u64 {
        self.opening.transaction_fee_sompi
    }
}
impl PalwChainStateV2 {
    pub fn minimal_review_fee_payment(&self, transaction: Hash64) -> io::Result<Option<MinimalReviewFeePaymentV1>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let mut found = None;
        for ((t, k), raw) in route.aux.range((TABLE, PAID.to_vec())..) {
            if *t != TABLE || !k.starts_with(PAID) {
                break;
            }
            let slot: PaymentSlot = borsh::from_slice(raw)?;
            slot.validate()?;
            if *k != payment_key(slot.offer, slot.role) {
                return Err(invalid("payment slot key mismatch"));
            }
            if slot.paid && slot.payment.opening.transaction == transaction {
                if found.is_some() {
                    return Err(invalid("actual fee transaction has multiple native owners"));
                }
                found = Some(slot.payment);
            }
        }
        Ok(found)
    }
}
/// Read-only relay/template qualification. This creates neither a source
/// opening nor a debit. The ordinary payer script must still be validated.
pub fn verify_live_payment(
    params: &Params,
    state: &PalwChainStateV2,
    carrier: &impl VerifiableTransaction,
) -> io::Result<Option<MinimalReviewFeeQuoteV1>> {
    if !carrier.tx().payload.starts_with(crate::palw_minimal_review_v1::fees::TAG) {
        return Ok(None);
    }
    let instruction = MinimalReviewFeeInstructionV1::decode(&carrier.tx().payload)?;
    let entry = carrier.utxo(0).ok_or_else(|| invalid("review fee has no populated ordinary source"))?;
    let output = carrier
        .tx()
        .outputs
        .iter()
        .try_fold(0u64, |n, o| n.checked_add(o.value))
        .ok_or_else(|| invalid("review fee outputs overflow"))?;
    let txfee = entry
        .amount
        .checked_sub(output)
        .filter(|n| *n > 0)
        .ok_or_else(|| invalid("review fee has no positive ordinary transaction fee"))?;
    let Some(quote) = state.minimal_review_fee_quote(instruction.offer, instruction.allocation, txfee)? else { return Ok(None) };
    if instruction != quote.instruction {
        return Err(invalid("review fee changes its exact role, position or native input sequence"));
    }
    quote.verify_transaction(params, carrier)?;
    let parent = state.last_point().ok_or_else(|| invalid("review fee lacks native selected context"))?;
    if entry.is_coinbase && entry.block_daa_score.checked_add(params.coinbase_spend_maturity()).is_none_or(|m| m > parent.daa_score) {
        return Err(invalid("review fee source has not matured"));
    }
    Ok(Some(quote))
}
pub fn verify_transfer(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    source: Hash64,
    index: u32,
    carrier: &impl VerifiableTransaction,
) -> io::Result<Option<VerifiedReviewFeeTransferV1>> {
    let Some(quote) = verify_live_payment(params, state, carrier)? else { return Ok(None) };
    let instruction = quote.instruction;
    let entry = carrier.utxo(0).ok_or_else(|| invalid("review fee input unavailable"))?;
    let txfee = quote.transaction_fee_sompi;
    let block = match native.get_block(source) {
        Err(crate::errors::consensus::ConsensusError::BlockNotFound(_)) => native.palw_qf1_source_body(source),
        value => value,
    }
    .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e.to_string()))?;
    crate::palw_tb1::verify_accepted_body(&block, source).map_err(|e| match e {
        crate::palw_native_resource_v1::NativeDecodeErrorV1::Resource(e) => io::Error::new(io::ErrorKind::WouldBlock, e.to_string()),
        crate::palw_native_resource_v1::NativeDecodeErrorV1::Decode(()) => {
            invalid("review fee body differs from its authenticated native commitment")
        }
    })?;
    if index == 0
        || block.transactions.get(index as usize).is_none_or(|t| t.id() != carrier.tx().id() || hash(t) != hash(carrier.tx()))
    {
        return Err(invalid("review fee source differs from its actual signed transaction body"));
    }
    let account = read::<FeeAccount>(state, key(ACCOUNT, instruction.offer))?.ok_or_else(|| invalid("review fee lost account"))?;
    let opening = FeeOpening {
        instruction,
        lease: account.lease,
        source: PalwBlockContextV2 {
            block: source,
            daa_score: block.header.daa_score,
            blue_score: block.header.blue_score,
            subsidy: 0,
        },
        source_index: index,
        transaction: carrier.tx().id(),
        transaction_hash: hash(carrier.tx()),
        entry_hash: digest(b"MISAKA/PALW/MinimalGC2/fee-input-entry/v2", entry),
        input: quote.input,
        input_amount: quote.input_amount,
        payer: kaspa_hashes::blake2b_512_address_payload(&quote.payer_key),
        recipient: quote.recipient,
        service_sompi: quote.service_sompi,
        transaction_fee_sompi: txfee,
        change: TransactionOutpoint::new(carrier.tx().id(), 1),
        change_amount: quote.change_sompi,
    };
    Ok(Some(VerifiedReviewFeeTransferV1 { opening }))
}
pub fn verify_debit(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    accepted: PalwBlockContextV2,
    source: Hash64,
    index: u32,
    carrier: &impl VerifiableTransaction,
) -> io::Result<Option<MinimalReviewFeeDebitV1>> {
    let previous = state.last_point().ok_or_else(|| invalid("review debit lacks selected parent"))?;
    if previous.block != parent
        || accepted.block == parent
        || accepted.block == source
        || accepted.block == Hash64::default()
        || accepted.blue_score <= previous.blue_score
        || accepted.daa_score < previous.daa_score
    {
        return Err(invalid("review debit is not an actual later ordinary accepting point"));
    }
    let Some(transfer) = verify_transfer(params, native, state, source, index, carrier)? else { return Ok(None) };
    if accepted.blue_score <= transfer.opening.source.blue_score {
        return Err(invalid("review payment precedes its source body"));
    }
    Ok(Some(MinimalReviewFeeDebitV1 { transfer, parent, accepted }))
}
pub(in crate::palw_state_v2) fn fold_debit(
    b: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    debit: &MinimalReviewFeeDebitV1,
) -> Result<(), PalwStateV2Error> {
    let o = &debit.transfer.opening;
    let id = o.instruction.offer;
    let mut a = read::<FeeAccount>(&b.state, key(ACCOUNT, id)).map_err(|_| INVALID)?.ok_or(INVALID)?;
    if parent.last_point().is_none_or(|p| p.block != debit.parent)
        || *point != debit.accepted
        || a.released.value.is_some()
        || a.sequence != o.instruction.sequence
        || a.head != o.input
        || a.remaining != o.input_amount
        || a.paid.contains_key(&o.instruction.allocation)
        || a.payer != o.payer
        || a.claim.value != Some(o.instruction.claim)
        || a.lease != o.lease
        || read::<Hash64>(&b.state, lock_key(o.input)).map_err(|_| INVALID)? != Some(id)
        || read::<Hash64>(&b.state, lock_key(o.change)).map_err(|_| INVALID)?.is_some()
        || b.state.minimal_review_fee_payment(o.transaction).map_err(|_| INVALID)?.is_some()
    {
        return Err(INVALID);
    }
    let quote = b
        .state
        .minimal_review_fee_quote(id, o.instruction.allocation, o.transaction_fee_sompi)
        .map_err(|_| INVALID)?
        .ok_or(INVALID)?;
    if quote.instruction != o.instruction
        || quote.recipient != o.recipient
        || quote.service_sompi != o.service_sompi
        || quote.change_sompi != o.change_amount
        || o.change != TransactionOutpoint::new(o.transaction, 1)
    {
        return Err(INVALID);
    }
    a.head = o.change;
    a.remaining = o.change_amount;
    a.sequence = a.sequence.checked_add(1).ok_or(INVALID)?;
    a.service_paid = a.service_paid.checked_add(o.service_sompi).ok_or(INVALID)?;
    a.transaction_fees = a.transaction_fees.checked_add(o.transaction_fee_sompi).ok_or(INVALID)?;
    a.paid.insert(o.instruction.allocation, o.transaction)?;
    check_account(&b.state, &a).map_err(|_| INVALID)?;
    let receipt_key = payment_key(id, o.instruction.role);
    let mut slot = read::<PaymentSlot>(&b.state, receipt_key.clone()).map_err(|_| INVALID)?.ok_or(INVALID)?;
    if slot.paid || slot.offer != id || slot.lease != a.lease || slot.role != o.instruction.role {
        return Err(INVALID);
    }
    slot.paid = true;
    slot.payment = MinimalReviewFeePaymentV1 { opening: o.clone(), accepted: *point };
    slots::replace_lock(b, a.lease, o.input, o.change, id)?;
    write(b, a.lease, receipt_key, Some(&slot))?;
    write(b, a.lease, key(ACCOUNT, id), Some(&a))
}
crate::palw_native_resource_v1::native_struct!(FeeOpening;instruction,lease,source,source_index,transaction,transaction_hash,entry_hash,
    input,input_amount,payer,recipient,service_sompi,transaction_fee_sompi,change,change_amount);
crate::palw_native_resource_v1::wire::wire_struct!(FeeOpening;MinimalReviewFeeInstructionV1,Hash64,PalwBlockContextV2,u32,
    Hash64,Hash64,Hash64,TransactionOutpoint,u64,Hash64,Hash64,u64,u64,TransactionOutpoint,u64);
crate::palw_native_resource_v1::native_struct!(VerifiedReviewFeeTransferV1;opening);
crate::palw_native_resource_v1::native_struct!(MinimalReviewFeeDebitV1;transfer,parent,accepted);
crate::palw_native_resource_v1::native_struct!(MinimalReviewFeePaymentV1;opening,accepted);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalReviewFeePaymentV1;FeeOpening,PalwBlockContextV2);
