//! Dedicated one-use Original fees. A quote cannot unlock ordinary money.
//! Source publication records a pending exact transaction; only ordinary UTXO
//! acceptance can debit the offer and retain an earned-job expenditure receipt.
use super::{ACTIVE, AcceptedJobOfferV1, INVALID, JobPhaseV1, OFFER, TABLE, fee_key, invalid, key, write};
use crate::{
    Hash64,
    api::ConsensusApi,
    block::Block,
    config::params::Params,
    hashing::tx::hash,
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource},
    palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22},
    palw_native_resource_v1::{NativeDecodeErrorV1, NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1},
    palw_state_v2::{PalwBlockContextV2, PalwBondKeyV2, PalwChainStateV2, PalwStateV2Error, TransitionBuilder},
    palw_tb1::{
        exec_registration::ExecRegistration,
        qf1_original_carrier::{Qf1OriginalAdmission, Qf1OriginalCarrier, signing_id},
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint, UtxoEntry, VerifiableTransaction},
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::io;

const PENDING: &[u8] = b"FastJob/v1/original-pending/";
const SOURCE: &[u8] = b"FastJob/v1/original-source/";
const PAID: &[u8] = b"FastJob/v1/original-paid/";

fn digest(bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(Sha3_512::digest(bytes).into())
}
fn pending_error(s: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, s.to_string())
}

#[derive(Clone, Debug)]
pub struct FastJobOriginalFunding {
    parent: Hash64,
    offer: Hash64,
    claim: Hash64,
    payload: Hash64,
    payer: Hash64,
    input: TransactionOutpoint,
    amount: u64,
    maximum_fee: u64,
    envelope: NativeCarrierEnvelopeV22,
}
impl FastJobOriginalFunding {
    pub fn offer(&self) -> Hash64 {
        self.offer
    }
    pub fn claim(&self) -> Hash64 {
        self.claim
    }
    pub fn input(&self) -> TransactionOutpoint {
        self.input
    }
    pub fn payer(&self) -> Hash64 {
        self.payer
    }
    pub fn maximum_fee(&self) -> u64 {
        self.maximum_fee
    }
    pub fn source_amount(&self) -> u64 {
        self.amount
    }
    pub fn verify_transaction(&self, params: &Params, carrier: &impl VerifiableTransaction) -> io::Result<u64> {
        let tx = carrier.tx();
        if !tx.id_is_current()
            || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || tx.inputs.len() != 1
            || tx.outputs.len() != 1
            || tx.inputs[0].previous_outpoint != self.input
            || digest(&tx.payload) != self.payload
        {
            return Err(invalid("Original fee carrier changes the exact offered input, payload or payer change"));
        }
        let coin = carrier.utxo(0).ok_or_else(|| invalid("Original fee input lacks actual native value"))?;
        if coin.amount != self.amount
            || p2pkh_mldsa87_payload(&coin.script_public_key) != Some(self.payer)
            || p2pkh_mldsa87_payload(&tx.outputs[0].script_public_key) != Some(self.payer)
            || tx.outputs[0].value == 0
        {
            return Err(invalid("Original fee changes the locked source value or payer"));
        }
        NativeCarriageMassParamsV22::from_consensus_params(params)
            .check_transaction(&self.envelope, carrier)
            .map_err(io::Error::other)?;
        coin.amount
            .checked_sub(tx.outputs[0].value)
            .filter(|fee| *fee > 0 && *fee <= self.maximum_fee)
            .ok_or_else(|| invalid("Original fee exceeds its signed finite budget"))
    }
}

fn body(native: &dyn ConsensusApi, id: Hash64) -> io::Result<Block> {
    let block = match native.get_block(id) {
        Err(crate::errors::consensus::ConsensusError::BlockNotFound(_)) => native.palw_qf1_source_body(id),
        value => value,
    }
    .map_err(pending_error)?;
    crate::palw_tb1::verify_accepted_body(&block, id).map_err(|e| match e {
        NativeDecodeErrorV1::Resource(e) => pending_error(e),
        NativeDecodeErrorV1::Decode(()) => invalid("Original fee source body differs from its native commitment"),
    })?;
    Ok(block)
}

#[derive(Clone, Copy)]
pub(super) enum QuoteScope {
    LiveTip,
    SelectedParent,
}

/// The signing RPC pins the current virtual generation. A candidate or a
/// historical replay already owns its checked parent, which can differ from
/// that tip. Both readers require the selected close and its exact v2 body.
pub(super) fn registration(
    native: &dyn ConsensusApi, state: &PalwChainStateV2, close: &Block, slot: u64, scope: QuoteScope,
) -> io::Result<Vec<u8>> {
    let tip = state.last_point().ok_or_else(|| pending_error("Original quote has no selected point"))?.block;
    if !native.palw_gc2_checked_ancestor_v1(close.hash(), tip)? {
        return Err(invalid("Original close is not selected"));
    }
    match scope {
        QuoteScope::LiveTip => native.palw_fast_exec_registration_v1(tip, close.hash(), slot)?,
        QuoteScope::SelectedParent => state.fast_exec_context(close, slot)?.map(<[u8]>::to_vec),
    }
    .ok_or_else(|| pending_error("actual v2 EXEC registration is not accepted"))
}

pub(super) fn check_original_slot(
    state: &PalwChainStateV2, terms: &crate::palw_fast_final600::CycleTermsV1, offer_id: Hash64, slot: u64,
) -> io::Result<()> {
    let (funded, actual_slot) = state.fast_cycle_offer_and_slot_for_terms(terms)?
        .ok_or_else(|| invalid("Original quote lost the reward funding index"))?;
    if funded.id() != offer_id || actual_slot != slot {
        return Err(invalid("Original quote changes the funded offer or its frozen slot"));
    }
    Ok(())
}

pub fn quote(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    offer_id: Hash64,
    payload: &[u8],
    input: TransactionOutpoint,
) -> io::Result<Option<FastJobOriginalFunding>> {
    let daa = state.last_point().ok_or_else(|| pending_error("Original quote parent unavailable"))?.daa_score;
    quote_for_candidate(params, native, state, offer_id, payload, input, daa)
}

pub fn quote_for_candidate(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    offer_id: Hash64,
    payload: &[u8],
    input: TransactionOutpoint,
    daa: u64,
) -> io::Result<Option<FastJobOriginalFunding>> {
    if params.palw_tb1_carriage.is_some_and(|r| r.per_edge()) {
        let parent = state.last_point().ok_or_else(|| pending_error("Original quote parent unavailable"))?.block;
        if relay::selected(params, native, state, parent, daa, input)?.is_none_or(|r| r.id() != offer_id) {
            return Ok(None);
        }
    }
    quote_at(params, native, state, offer_id, payload, input, QuoteScope::LiveTip)
}

fn quote_at(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    offer_id: Hash64,
    payload: &[u8],
    input: TransactionOutpoint,
    scope: QuoteScope,
) -> io::Result<Option<FastJobOriginalFunding>> {
    let point = state.last_point().ok_or_else(|| pending_error("Original funding parent unavailable"))?;
    let Some(profile) = params.palw_fast_final600_at(point.daa_score) else { return Ok(None) };
    let Some(row) = state.fast_cycle_offer(offer_id)? else { return Ok(None) };
    let JobPhaseV1::ExecBound { close, slot, reservation } = row.phase else { return Ok(None) };
    if row.offer.profile != profile.id()
        || row.offer.original_fee.input != input
        || row.original_fee_paid.is_some()
        || row.original_fee_released
        || state.bond(&PalwBondKeyV2(input)).is_some()
    {
        return Ok(None);
    }
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("Original quote has no fee lock table"))?;
    if route.aux.get(&(TABLE, fee_key(input))).map(|v| borsh::from_slice::<Hash64>(v)).transpose()? != Some(offer_id) {
        return Err(invalid("Original quote lost its dedicated native lock"));
    }
    let close_body = body(native, close)?;
    let context = registration(native, state, &close_body, slot, scope)?;
    let registration = ExecRegistration::inspect_context(&context).map_err(|_| invalid("invalid accepted v2 EXEC context"))?;
    row.offer.job.check_registration(&registration, params, close_body.header.daa_score)?;
    let cycle = registration.fast_final.ok_or_else(|| invalid("Original quote lacks new cycle terms"))?;
    cycle.check_profile(&profile, close_body.header.daa_score).map_err(invalid)?;
    check_original_slot(state, &cycle, offer_id, slot)?;
    let clock = super::inclusion_clock(params, native, state, &profile)?;
    let calendar = cycle.calendar().map_err(invalid)?;
    if !calendar.accepts_original(clock)
        || !(registration.open_daa..registration.deadline_exclusive_daa).contains(&point.daa_score)
    {
        return Ok(None);
    }
    let original =
        Qf1OriginalCarrier::decode(payload).map_err(|_| invalid("Original fee payload is not the exact signed Original"))?;
    let annex = original.gc2.as_ref().ok_or_else(|| invalid("Fast Original requires its actual GC2 input binding"))?;
    let reference = Moe2AwardReference {
        claim: annex.binding.original,
        attempt: crate::palw_gc2::container_attempt_label(annex.binding.attempt),
        close,
        slot,
        reservation,
    };
    let chain = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    if signing_id(&chain.as_bytes(), &registration.key, slot, &reference.attempt, original.body) != reference.claim {
        return Err(invalid("Original claim differs from the offered registered job"));
    }
    let (counts, roots) = original.counts_and_roots();
    if crate::palw_qf1::hex64_terminal::hex64_work_ticket(&row.offer.job.descriptor.as_bytes(), &reference.attempt, &counts, &roots)
        .map_err(|_| invalid("Original HEX64 work count is invalid"))?
        != *original.ticket()
    {
        return Err(invalid("Original Ticket differs from its real HEX64 roots"));
    }
    if !registration.ticket_qualifies(original.ticket()).map_err(invalid)? {
        return Err(invalid("Original fee quote requires the frozen trial's natural winning Ticket"));
    }
    use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
    misaka_pq_auth::ml87::verify_portable(
        &MLDSA87VerificationKey::new(*registration.owner),
        reference.claim.as_byte_slice(),
        b"MISAKA/private/QF1/local-original-signature/v1",
        &MLDSA87Signature::new(*original.signature),
    )
    .map_err(|_| invalid("Original owner signature differs"))?;
    annex.check_owner(&registration, reference, &original).map_err(invalid)?;
    Ok(Some(FastJobOriginalFunding {
        parent: point.block,
        offer: offer_id,
        claim: reference.claim,
        payload: digest(payload),
        payer: row.fee_payer,
        input,
        amount: row.fee_source_amount,
        maximum_fee: row.offer.original_fee.maximum_fee,
        envelope: row.offer.original_fee.envelope.clone(),
    }))
}

#[derive(Clone, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub struct OriginalOpening {
    version: u16,
    offer: Hash64,
    lease: Hash64,
    claim: Hash64,
    transaction: Hash64,
    transaction_hash: Hash64,
    source: PalwBlockContextV2,
    input: TransactionOutpoint,
    input_amount: u64,
    entry_hash: Hash64,
    fee: u64,
    change: TransactionOutpoint,
    change_amount: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedFastJobOriginalTransfer {
    opening: OriginalOpening,
}
impl VerifiedFastJobOriginalTransfer {
    pub fn matches(&self, tx: &Transaction, entries: &[UtxoEntry]) -> bool {
        entries.len() == 1
            && tx.id_is_current()
            && tx.id() == self.opening.transaction
            && hash(tx) == self.opening.transaction_hash
            && borsh::to_vec(&entries[0]).ok().map(|raw| digest(&raw)) == Some(self.opening.entry_hash)
    }
    pub fn permits_input(&self, point: TransactionOutpoint) -> bool {
        point == self.opening.input
    }
    pub fn transaction_id(&self) -> Hash64 {
        self.opening.transaction
    }
    pub fn offer(&self) -> Hash64 {
        self.opening.offer
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FastJobOriginalDebit {
    transfer: VerifiedFastJobOriginalTransfer,
    parent: Hash64,
    accepted: PalwBlockContextV2,
    accepted_clock_ms: u64,
}
impl FastJobOriginalDebit {
    pub fn transfer(&self) -> &VerifiedFastJobOriginalTransfer {
        &self.transfer
    }
}

#[derive(Clone, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub struct OriginalPaymentV1 {
    pub opening: OriginalOpening,
    pub accepted: PalwBlockContextV2,
    pub accepted_clock_ms: u64,
}
impl OriginalPaymentV1 {
    /// Coordinates from a native paid receipt; source validity remains checked
    /// by fast_job_original_payment_matches before granting any authority.
    pub fn offer(&self) -> Hash64 { self.opening.offer }
    pub fn claim(&self) -> Hash64 { self.opening.claim }
    pub fn source(&self) -> &PalwBlockContextV2 { &self.opening.source }
    pub fn fee_sompi(&self) -> u64 { self.opening.fee }
    pub fn transaction_hash(&self) -> Hash64 { self.opening.transaction_hash }
}

/// After structural validation, join a pending proposal to its exact
/// populated input, or expose the accepted change to the custody reader.
/// Publication alone never consumes the selected input.
pub(in crate::palw_state_v2) fn restored_original_change(
    state: &PalwChainStateV2,
    row: &AcceptedJobOfferV1,
    input: Option<&UtxoEntry>,
) -> io::Result<Option<(TransactionOutpoint, u64, PalwBlockContextV2)>> {
    validate_offer_payment(state, row)?;
    if let Some(tx) = row.original_fee_paid {
        let payment = state.fast_job_original_payment(tx)?.ok_or_else(|| invalid("missing paid Original"))?;
        if input.is_some() {
            return Err(invalid("paid Original still has a spendable input"));
        }
        return Ok(Some((payment.opening.change, payment.opening.change_amount, payment.accepted)));
    }
    if let Some(pending) = read_pending(state, row.id())? {
        let entry = input.ok_or_else(|| invalid("pending Original lost its selected input"))?;
        if digest(&borsh::to_vec(entry)?) != pending.entry_hash {
            return Err(invalid("pending Original input differs from the published entry"));
        }
    }
    Ok(None)
}

fn read_pending(state: &PalwChainStateV2, offer: Hash64) -> io::Result<Option<OriginalOpening>> {
    state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key(PENDING, offer)))).map(|raw| borsh::from_slice(raw)).transpose()
}
impl PalwChainStateV2 {
    pub fn fast_job_original_payment(&self, transaction: Hash64) -> io::Result<Option<OriginalPaymentV1>> {
        self.kernel_route
            .as_ref()
            .and_then(|r| r.aux.get(&(TABLE, key(PAID, transaction))))
            .map(|raw| borsh::from_slice(raw))
            .transpose()
    }
    pub fn fast_job_original_payment_matches(&self, offer: Hash64, claim: Hash64) -> io::Result<bool> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(false) };
        let Some(row) = self.fast_cycle_offer(offer)? else { return Ok(false) };
        validate_offer_payment(self, &row)?;
        original_payment_matches_from_route(route, offer, claim)
    }

    pub(crate) fn pending_facts_source(&self, offer: Hash64, claim: Hash64) -> io::Result<Option<Hash64>> {
        let Some(row) = read_pending(self, offer)? else { return Ok(None) };
        let Some(point) = self.last_point() else { return Ok(None) };
        if row.source != *point || row.claim != claim || row.offer != offer
            || self.fast_job_pending_original_transaction(point.block)? != Some(row.transaction)
        {
            return Ok(None);
        }
        Ok(Some(row.transaction))
    }

    pub fn fast_job_pending_original_transaction(&self, block: Hash64) -> io::Result<Option<Hash64>> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key(SOURCE, block)))) else { return Ok(None) };
        let offer: Hash64 = borsh::from_slice(raw)?;
        let Some(pending) = read_pending(self, offer)? else { return Err(invalid("Original source lost pending exact transaction")) };
        if pending.source.block != block {
            return Err(invalid("Original pending source index differs"));
        }
        Ok(Some(pending.transaction))
    }
}

/// The restore scanner uses the same immutable payment/source evidence as the
/// live state. This does not grant permission to spend any funding output.
pub(in crate::palw_state_v2) fn original_payment_matches_from_route(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    offer: Hash64,
    claim: Hash64,
) -> io::Result<bool> {
    let Some(row) = super::offer_from_route(route, offer)? else { return Ok(false) };
    let Some(transaction) = row.original_fee_paid else { return Ok(false) };
    let raw = route.aux.get(&(TABLE, key(PAID, transaction))).ok_or_else(|| invalid("Original paid receipt disappeared"))?;
    let payment: OriginalPaymentV1 = borsh::from_slice(raw)?;
    check_opening(&payment.opening, &row)?;
    let lease = crate::palw_state_v2::fast_cycle::lease_from_route(route, row.offer.lease)?
        .ok_or_else(|| invalid("Original payment lost its admitted profile"))?;
    let start = lease.profile.cycle_start(row.offer.cycle_sequence).map_err(invalid)?;
    let calendar = crate::palw_fast_final600::CycleCalendarV1::new(start).map_err(invalid)?;
    if payment.opening.transaction != transaction
        || row.original_fee_released
        || route.aux.contains_key(&(TABLE, key(PENDING, offer)))
        || payment.accepted.block == Hash64::default()
        || payment.accepted.block == payment.opening.source.block
        || payment.accepted.blue_score <= payment.opening.source.blue_score
        || payment.accepted.daa_score < payment.opening.source.daa_score
        || !calendar.accepts_original(crate::palw_fast_final600::ConsensusTimeMs(payment.accepted_clock_ms))
    {
        return Err(invalid("Original payment has no actual in-window accepting point"));
    }
    if payment.opening.claim != claim {
        return Ok(false);
    }
    // read_source also reconciles the ordinary Qf1 receipt and its exact close.
    Ok(crate::palw_state_v2::gc2_original_receipt::read_source(route, claim)?
        .is_some_and(|source| source.subject.original_id == claim && source.original_block == payment.opening.source.block))
}

pub(crate) fn bound_offer(state: &PalwChainStateV2, reference: Moe2AwardReference) -> io::Result<AcceptedJobOfferV1> {
    let mut offers = state.fast_cycle_pending_jobs()?.into_iter().filter(|row| {
        matches!(row.phase, JobPhaseV1::ExecBound { close, slot, reservation } if
            (close,slot,reservation) == (reference.close,reference.slot,reference.reservation))
    });
    let row = offers.next().ok_or_else(|| invalid("Fast Original has no accepted exact job offer"))?;
    if offers.next().is_some() {
        return Err(invalid("ambiguous Original offer"));
    }
    Ok(row)
}

mod relay;
pub use relay::relay_original;

/// A producer's unsigned attempt is not an admission. Re-open the same
/// native fee lock and Ticket on its selected parent before drawing work.
pub fn check_attempt_payment(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    daa: u64,
    reference: Moe2AwardReference,
    tx: &Transaction,
    entry: UtxoEntry,
) -> io::Result<()> {
    let row = bound_offer(state, reference)?;
    if state.last_point().is_none_or(|p| p.block != parent || p.daa_score > daa)
        || entry.block_daa_score > daa
        || entry.is_coinbase && entry.block_daa_score.checked_add(params.coinbase_spend_maturity()).is_none_or(|m| m > daa)
        || relay::selected(params, native, state, parent, daa, row.offer.original_fee.input)?.is_none_or(|r| r.id() != row.id())
    {
        return Err(invalid("stale Original source or unavailable fee input"));
    }
    let quote = quote_at(params, native, state, row.id(), &tx.payload, row.offer.original_fee.input, QuoteScope::SelectedParent)?
        .ok_or_else(|| invalid("Original attempt is outside its selected funding window"))?;
    if quote.parent != parent || quote.claim != reference.claim || tx.inputs.len() != 1 {
        return Err(invalid("Original attempt differs from funded Claim"));
    }
    quote.verify_transaction(params, &crate::tx::PopulatedTransaction::new(tx, vec![entry]))?;
    Ok(())
}

/// The existing ordinary Original admission supplies the fully checked runtime
/// input and signed claim. This function cannot mint an Original admission.
pub fn prepare_original_payment(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    block: &Block,
    admission: &Qf1OriginalAdmission,
    carrier: &impl VerifiableTransaction,
) -> io::Result<Option<VerifiedFastJobOriginalTransfer>> {
    let Some(cycle) = admission.fast_final else { return Ok(None) };
    let source = Moe2AwardSource::from_transactions(block.transactions.iter()).map_err(|e| invalid(e.reason()))?;
    let reference = source.reference;
    let row = bound_offer(state, reference)?;
    if admission.gc2.is_none()
        || admission.original != reference.claim
        || admission.block != point.block
        || block.hash() != point.block
        || cycle.cycle_sequence != row.offer.cycle_sequence
        || cycle.profile != row.offer.profile
        || read_pending(state, row.id())?.is_some()
        || block
            .transactions
            .iter()
            .filter(|tx| {
                tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(crate::palw_tb1::qf1_original_carrier::TAG)
            })
            .count()
            != 1
        || !block.transactions.iter().skip(1).any(|tx| hash(tx) == hash(carrier.tx()))
    {
        return Err(invalid("Original fee proposal changes the actual native signed job or source"));
    }
    let quote = quote_at(params, native, state, row.id(), &carrier.tx().payload, row.offer.original_fee.input, QuoteScope::SelectedParent)?
        .ok_or_else(|| invalid("Original fee quote is outside its signed use window"))?;
    if quote.claim != admission.original || quote.parent != state.last_point().ok_or_else(|| invalid("missing Original parent"))?.block
    {
        return Err(invalid("Original fee differs from its native admitted claim"));
    }
    let fee = quote.verify_transaction(params, carrier)?;
    let entry = carrier.utxo(0).ok_or_else(|| invalid("missing actual Original fee source"))?;
    if entry.is_coinbase && entry.block_daa_score.checked_add(params.coinbase_maturity()).is_none_or(|m| m > point.daa_score) {
        return Err(invalid("Original fee source is immature"));
    }
    let tx = carrier.tx();
    Ok(Some(VerifiedFastJobOriginalTransfer {
        opening: OriginalOpening {
            version: 1,
            offer: row.id(),
            lease: row.offer.lease,
            claim: quote.claim,
            transaction: tx.id(),
            transaction_hash: hash(tx),
            source: *point,
            input: quote.input,
            input_amount: entry.amount,
            entry_hash: digest(&borsh::to_vec(entry)?),
            fee,
            change: TransactionOutpoint::new(tx.id(), 0),
            change_amount: tx.outputs[0].value,
        },
    }))
}

pub fn verify_pending_original_transfer(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    source: Hash64,
    index: u32,
    carrier: &impl VerifiableTransaction,
) -> io::Result<Option<VerifiedFastJobOriginalTransfer>> {
    if state.last_point().is_none_or(|p| p.block != parent) {
        return Err(pending_error("Original accepting parent differs"));
    }
    let Some(id) = state.fast_job_pending_original_transaction(source)? else { return Ok(None) };
    if id != carrier.tx().id() {
        return Ok(None);
    }
    let raw = state.kernel_route.as_ref().unwrap().aux.get(&(TABLE, key(SOURCE, source))).unwrap();
    let offer: Hash64 = borsh::from_slice(raw)?;
    let opening = read_pending(state, offer)?.ok_or_else(|| invalid("missing pending Original"))?;
    let row = state.fast_cycle_offer(offer)?.ok_or_else(|| invalid("missing accepted Original offer"))?;
    if row.original_fee_paid.is_some() || row.original_fee_released || !native.palw_gc2_checked_ancestor_v1(source, parent)? {
        return Ok(None);
    }
    let original = body(native, source)?;
    if original.transactions.get(index as usize).is_none_or(|tx| hash(tx) != opening.transaction_hash || tx.id() != id)
        || original.header.daa_score != opening.source.daa_score
        || original.header.blue_score != opening.source.blue_score
    {
        return Err(invalid("Original ordinary acceptance differs from its actual native source"));
    }
    let reference = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|e| invalid(e.reason()))?.reference;
    let JobPhaseV1::ExecBound { close, slot, reservation } = row.phase else { return Err(invalid("Original source lost bound EXEC")) };
    let input =
        state.gc2_original_source(opening.claim)?.ok_or_else(|| invalid("Original payment lacks authenticated runtime source"))?;
    let signed = Qf1OriginalCarrier::from_block(&original).map_err(|_| invalid("Original payment source is ambiguous"))?;
    if reference.claim != opening.claim
        || (reference.close, reference.slot, reference.reservation) != (close, slot, reservation)
        || input.original_block != source
        || input.work.execution_anchor != close
        || input.work.exec_slot != slot
        || input.reservation != reservation
        || state.qf1_original_receipt(opening.claim).map(|r| r.0) != Some(source)
    {
        return Err(invalid("Original payment no longer belongs to the same native claim and input"));
    }
    input.check_carrier(&signed).map_err(|_| invalid("Original payment changed authenticated roots/input"))?;
    let transfer = VerifiedFastJobOriginalTransfer { opening };
    if !transfer.matches(carrier.tx(), &carrier.utxo(0).cloned().into_iter().collect::<Vec<_>>()) {
        return Err(invalid("Original payment changed actual UTXO value or signed bytes"));
    }
    // Reopen the original quote at the actual source parent, not a current
    // expiry clock. The current unpaid lock still gates this exact transfer.
    let mut checked = false;
    native.palw_gc2_read_parent_state_v1(parent, source, &mut |original_parent| {
        if checked {
            return Err(invalid("repeated Original source callback"));
        }
        let quote = quote_at(params, native, original_parent, offer, &carrier.tx().payload, transfer.opening.input, QuoteScope::SelectedParent)?
            .ok_or_else(|| invalid("original native fee authority no longer reconstructs"))?;
        if quote.claim != transfer.opening.claim || quote.verify_transaction(params, carrier)? != transfer.opening.fee {
            return Err(invalid("Original payment changed original fee authority"));
        }
        checked = true;
        Ok(())
    })?;
    if !checked {
        return Err(pending_error("Original source-parent history unavailable"));
    }
    Ok(Some(transfer))
}

pub fn verify_original_debit(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    accepted: &PalwBlockContextV2,
    source: Hash64,
    index: u32,
    carrier: &impl VerifiableTransaction,
) -> io::Result<Option<FastJobOriginalDebit>> {
    let before = state.last_point().ok_or_else(|| pending_error("Original accepting native state absent"))?;
    if before.block != parent
        || accepted.block == crate::blockhash::ORIGIN
        || accepted.block == parent
        || accepted.block == source
        || accepted.blue_score <= before.blue_score
        || accepted.daa_score < before.daa_score
    {
        return Err(invalid("Original fee debit is not an actual later native accepting point"));
    }
    let Some(transfer) = verify_pending_original_transfer(params, native, state, parent, source, index, carrier)? else {
        return Ok(None);
    };
    if accepted.blue_score <= transfer.opening.source.blue_score {
        return Err(invalid("Original debit precedes its published source"));
    }
    let row = state.fast_cycle_offer(transfer.opening.offer)?.ok_or_else(|| invalid("accepted Original lost its job"))?;
    let profile = params.palw_fast_final600_at(accepted.daa_score).ok_or_else(|| invalid("Original accepting profile is inactive"))?;
    if row.offer.profile != profile.id() {
        return Err(invalid("Original accepting profile changed"));
    }
    let clock = super::inclusion_clock(params, native, state, &profile)?;
    let start = profile.cycle_start(row.offer.cycle_sequence).map_err(invalid)?;
    let calendar = crate::palw_fast_final600::CycleCalendarV1::new(start).map_err(invalid)?;
    if !calendar.accepts_original(clock) {
        return Ok(None);
    }
    Ok(Some(FastJobOriginalDebit { transfer, parent, accepted: *accepted, accepted_clock_ms: clock.0 }))
}

/// Validate the signed Facts carrier against either a prior payment or the
/// exact debit this edge must perform. This never writes a payment receipt.
pub fn verify_facts_payment(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    claim: Hash64,
    mut lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> io::Result<()> {
    use crate::{pow_layer0::POW_ALGO_ID_TB1_CONTROL_V1, tx::PopulatedTransaction};
    let job = state.minimal_review_original_offer(claim)?.ok_or_else(|| invalid("missing Facts Job"))?;
    if state.fast_job_original_payment_matches(job.id(), claim)? {
        return Ok(());
    }
    let id = state.pending_facts_source(job.id(), claim)?.ok_or_else(|| invalid("missing exact parent Original"))?;
    let source = state.last_point().ok_or_else(|| invalid("missing Facts parent"))?.block;
    let block = body(native, source)?;
    if !params.palw_tb1_carriage.is_some_and(|r| r.paid_transport())
        || block.header.pow_algo_id != POW_ALGO_ID_TB1_CONTROL_V1
    {
        return Err(invalid("pending payment needs a W13 Original parent"));
    }
    let mut matches = block.transactions.iter().enumerate().skip(1).filter(|(_, tx)| tx.id() == id);
    let (index, tx) = matches.next().ok_or_else(|| invalid("missing paid source transaction"))?;
    if matches.next().is_some() || tx.inputs.len() != 1 {
        return Err(invalid("ambiguous Original source or input"));
    }
    let entry = lookup(&tx.inputs[0].previous_outpoint).ok_or_else(|| invalid("missing pending Original UTXO"))?;
    let index = u32::try_from(index).map_err(|_| invalid("Original source index overflows"))?;
    let populated = PopulatedTransaction::new(tx, vec![entry]);
    let debit = verify_original_debit(params, native, state, source, point, source, index, &populated)?
        .ok_or_else(|| invalid("Facts cannot carry unpaid Original"))?;
    if debit.transfer().offer() != job.id() || debit.transfer().transaction_id() != id {
        return Err(invalid("different Facts debit"));
    }
    Ok(())
}

fn check_opening(value: &OriginalOpening, row: &AcceptedJobOfferV1) -> io::Result<()> {
    if value.version != 1
        || value.offer != row.id()
        || value.lease != row.offer.lease
        || value.input != row.offer.original_fee.input
        || value.input_amount != row.fee_source_amount
        || value.fee == 0
        || value.fee > row.offer.original_fee.maximum_fee
        || value.change_amount == 0
        || value.change_amount.checked_add(value.fee) != Some(value.input_amount)
        || value.change != TransactionOutpoint::new(value.transaction, 0)
        || [value.claim, value.transaction, value.transaction_hash, value.source.block, value.entry_hash].contains(&Hash64::default())
        || value.source.blue_score <= row.accepted.blue_score
        || value.source.daa_score < row.accepted.daa_score
        || !matches!(row.phase, JobPhaseV1::ExecBound { .. })
    {
        return Err(invalid("invalid exact Original payment opening"));
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn fold_original_proposal(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    transfer: &VerifiedFastJobOriginalTransfer,
) -> Result<(), PalwStateV2Error> {
    let value = &transfer.opening;
    let row = builder.state.fast_cycle_offer(value.offer).map_err(|_| INVALID)?.ok_or(INVALID)?;
    check_opening(value, &row).map_err(|_| INVALID)?;
    if *point != value.source
        || read_pending(&builder.state, value.offer).map_err(|_| INVALID)?.is_some()
        || row.original_fee_paid.is_some()
        || row.original_fee_released
        || builder.state.qf1_original_receipt(value.claim).map(|r| r.0) != Some(point.block)
        || builder.state.gc2_original_source(value.claim).map_err(|_| INVALID)?.is_none_or(|s| s.original_block != point.block)
        || builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE, key(SOURCE, point.block)))
    {
        return Err(INVALID);
    }
    write(builder, value.lease, key(PENDING, value.offer), Some(value))?;
    write(builder, value.lease, key(SOURCE, point.block), Some(&value.offer))
}

pub(in crate::palw_state_v2) fn fold_original_debit(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    debit: &FastJobOriginalDebit,
) -> Result<(), PalwStateV2Error> {
    let value = &debit.transfer.opening;
    let mut row = builder.state.fast_cycle_offer(value.offer).map_err(|_| INVALID)?.ok_or(INVALID)?;
    check_opening(value, &row).map_err(|_| INVALID)?;
    if parent.last_point().is_none_or(|p| p.block != debit.parent)
        || *point != debit.accepted
        || row.original_fee_paid.is_some()
        || row.original_fee_released
        || read_pending(&builder.state, value.offer).map_err(|_| INVALID)?.as_ref() != Some(value)
        || builder.state.fast_job_original_payment(value.transaction).map_err(|_| INVALID)?.is_some()
        || builder
            .state
            .kernel_route
            .as_ref()
            .ok_or(INVALID)?
            .aux
            .get(&(TABLE, fee_key(value.input)))
            .map(|raw| borsh::from_slice::<Hash64>(raw))
            .transpose()
            .map_err(|_| INVALID)?
            != Some(value.offer)
    {
        return Err(INVALID);
    }
    let payment = OriginalPaymentV1 { opening: value.clone(), accepted: *point, accepted_clock_ms: debit.accepted_clock_ms };
    write(builder, value.lease, key(PAID, value.transaction), Some(&payment))?;
    write::<OriginalOpening>(builder, value.lease, key(PENDING, value.offer), None)?;
    write::<Hash64>(builder, value.lease, key(SOURCE, value.source.block), None)?;
    write::<Hash64>(builder, value.lease, fee_key(value.input), None)?;
    row.original_fee_paid = Some(value.transaction);
    write(builder, value.lease, key(OFFER, value.offer), Some(&row))?;
    write::<Hash64>(builder, value.lease, key(ACTIVE, value.offer), None)
}

/// Expiry may release the still-unspent owner coin. It cannot erase or invent
/// an actual payment; retained signed/native Original records keep their rules.
pub(super) fn expire_pending(builder: &mut TransitionBuilder<'_>, row: &AcceptedJobOfferV1) -> Result<(), PalwStateV2Error> {
    if let Some(value) = read_pending(&builder.state, row.id()).map_err(|_| INVALID)? {
        if row.original_fee_paid.is_some() {
            return Err(INVALID);
        }
        write::<OriginalOpening>(builder, row.offer.lease, key(PENDING, row.id()), None)?;
        write::<Hash64>(builder, row.offer.lease, key(SOURCE, value.source.block), None)?;
    }
    Ok(())
}

pub fn validate_offer_payment(state: &PalwChainStateV2, row: &AcceptedJobOfferV1) -> io::Result<()> {
    let pending = read_pending(state, row.id())?;
    if let Some(value) = &pending {
        check_opening(value, row)?;
        if row.original_fee_paid.is_some()
            || row.original_fee_released
            || state
                .kernel_route
                .as_ref()
                .and_then(|r| r.aux.get(&(TABLE, key(SOURCE, value.source.block))))
                .map(|raw| borsh::from_slice::<Hash64>(raw))
                .transpose()?
                != Some(row.id())
        {
            return Err(invalid("pending Original differs from its live owner/lock"));
        }
    }
    if let Some(transaction) = row.original_fee_paid {
        let payment =
            state.fast_job_original_payment(transaction)?.ok_or_else(|| invalid("paid Original flag lost its actual receipt"))?;
        check_opening(&payment.opening, row)?;
        let lease = state.fast_cycle_lease(row.offer.lease)?.ok_or_else(|| invalid("Original payment lost its admitted profile"))?;
        let start = lease.profile.cycle_start(row.offer.cycle_sequence).map_err(invalid)?;
        let calendar = crate::palw_fast_final600::CycleCalendarV1::new(start).map_err(invalid)?;
        if !calendar.accepts_original(crate::palw_fast_final600::ConsensusTimeMs(payment.accepted_clock_ms)) {
            return Err(invalid("Original payment was accepted outside its signed consensus-time window"));
        }
        if state.last_point().is_some_and(|p| p.block == payment.accepted.block)
            && state.selected_rate_clock_ms()?.and_then(|elapsed| lease.profile.consensus_time(elapsed).ok().map(|t| t.0))
                != Some(payment.accepted_clock_ms)
        {
            return Err(invalid("Original receipt changed its actual accepted native clock"));
        }
        if payment.opening.transaction != transaction
            || payment.accepted.block == Hash64::default()
            || payment.accepted.block == payment.opening.source.block
            || payment.accepted.blue_score <= payment.opening.source.blue_score
            || payment.accepted.daa_score < payment.opening.source.daa_score
            || pending.is_some()
            || row.original_fee_released
        {
            return Err(invalid("Original paid receipt has no distinct actual accepting point"));
        }
    }
    Ok(())
}

pub(crate) fn owns_key(k: &[u8]) -> bool {
    [PENDING, SOURCE, PAID].iter().any(|p| k.starts_with(p))
}

pub fn retained_bytes(state: &PalwChainStateV2, lease: Hash64) -> io::Result<u64> {
    let Some(route) = &state.kernel_route else { return Ok(0) };
    let mut total = 0u64;
    for ((table, k), raw) in &route.aux {
        if *table != TABLE || !owns_key(k) {
            continue;
        }
        let owner = if k.starts_with(PENDING) {
            borsh::from_slice::<OriginalOpening>(raw)?.lease
        } else if k.starts_with(PAID) {
            borsh::from_slice::<OriginalPaymentV1>(raw)?.opening.lease
        } else {
            let offer: Hash64 = borsh::from_slice(raw)?;
            state.fast_cycle_offer(offer)?.ok_or_else(|| invalid("Original source index lost its offer"))?.offer.lease
        };
        if owner == lease {
            total = total
                .checked_add(u64::try_from(1 + 4 + k.len() + 4 + raw.len()).map_err(|_| invalid("Original row length overflow"))?)
                .ok_or_else(|| invalid("Original retained stock overflow"))?;
        }
    }
    Ok(total)
}

pub(super) fn validate_state(state: &PalwChainStateV2) -> io::Result<()> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    for ((table, k), raw) in &route.aux {
        if *table != TABLE || !owns_key(k) {
            continue;
        }
        if k.starts_with(PENDING) {
            let value: OriginalOpening = borsh::from_slice(raw)?;
            let row = state.fast_cycle_offer(value.offer)?.ok_or_else(|| invalid("orphan pending Original"))?;
            if *k != key(PENDING, value.offer) {
                return Err(invalid("Original pending key differs"));
            }
            validate_offer_payment(state, &row)?;
        } else if k.starts_with(SOURCE) {
            let offer: Hash64 = borsh::from_slice(raw)?;
            let pending = read_pending(state, offer)?.ok_or_else(|| invalid("orphan Original source index"))?;
            if *k != key(SOURCE, pending.source.block) {
                return Err(invalid("Original source key differs"));
            }
        } else {
            let payment: OriginalPaymentV1 = borsh::from_slice(raw)?;
            let row = state.fast_cycle_offer(payment.opening.offer)?.ok_or_else(|| invalid("orphan paid Original"))?;
            if *k != key(PAID, payment.opening.transaction) || row.original_fee_paid != Some(payment.opening.transaction) {
                return Err(invalid("Original payment key/owner differs"));
            }
            validate_offer_payment(state, &row)?;
        }
    }
    Ok(())
}

pub(super) fn check_delta(
    state: &PalwChainStateV2,
    delta: &crate::palw_state_v2::PalwStateDeltaV2,
    revert: bool,
) -> Result<(), PalwStateV2Error> {
    let mut changed = false;
    for entry in &delta.entries {
        let crate::palw_state_v2::PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if !owns_key(k) {
            continue;
        }
        changed = true;
        if k.starts_with(PAID) {
            if old.is_some() || new.is_none() {
                return Err(INVALID);
            }
            let payment: OriginalPaymentV1 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            if payment.accepted != delta.point || *k != key(PAID, payment.opening.transaction) {
                return Err(INVALID);
            }
        } else if k.starts_with(PENDING) {
            if old.is_some() == new.is_some() {
                return Err(INVALID);
            }
            let opening: OriginalOpening = borsh::from_slice(new.as_ref().or(old.as_ref()).ok_or(INVALID)?).map_err(|_| INVALID)?;
            if *k != key(PENDING, opening.offer) || new.is_some() && opening.source != delta.point {
                return Err(INVALID);
            }
        } else {
            if old.is_some() == new.is_some() || k.len() != SOURCE.len() + 64 {
                return Err(INVALID);
            }
            let offer: Hash64 = borsh::from_slice(new.as_ref().or(old.as_ref()).ok_or(INVALID)?).map_err(|_| INVALID)?;
            if offer == Hash64::default() || new.is_some() && *k != key(SOURCE, delta.point.block) {
                return Err(INVALID);
            }
        }
    }
    if changed {
        validate_state(state).map_err(|_| INVALID)?;
        if revert && state.last_point().is_none_or(|p| p.block != delta.point.block) {
            return Err(INVALID);
        }
    }
    Ok(())
}

pub(crate) fn scan_row<R: io::Read>(k: &[u8], reader: &mut NativeWireReaderV1<R>) -> io::Result<Option<NativeWireShapeV1>> {
    if !owns_key(k) {
        return Ok(None);
    }
    if k.strip_prefix(PENDING).is_some_and(|v| v.len() == 64) {
        return OriginalOpening::scan_native_wire_v1(reader).map(Some);
    }
    if k.strip_prefix(SOURCE).is_some_and(|v| v.len() == 64) {
        return Hash64::scan_native_wire_v1(reader).map(Some);
    }
    if k.strip_prefix(PAID).is_some_and(|v| v.len() == 64) {
        return OriginalPaymentV1::scan_native_wire_v1(reader).map(Some);
    }
    Err(invalid("malformed Original fee row key"))
}

crate::palw_native_resource_v1::native_struct!(OriginalOpening;version,offer,lease,claim,transaction,transaction_hash,source,input,input_amount,entry_hash,fee,change,change_amount);
crate::palw_native_resource_v1::wire::wire_struct!(OriginalOpening;u16,Hash64,Hash64,Hash64,Hash64,Hash64,PalwBlockContextV2,TransactionOutpoint,u64,Hash64,u64,TransactionOutpoint,u64);
crate::palw_native_resource_v1::native_struct!(OriginalPaymentV1;opening,accepted,accepted_clock_ms);
crate::palw_native_resource_v1::wire::wire_struct!(OriginalPaymentV1;OriginalOpening,PalwBlockContextV2,u64);
crate::palw_native_resource_v1::native_struct!(VerifiedFastJobOriginalTransfer;opening);
crate::palw_native_resource_v1::native_struct!(FastJobOriginalDebit;transfer,parent,accepted,accepted_clock_ms);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::{PopulatedTransaction, TransactionInput, TransactionOutput};

    fn fixture() -> (Params, FastJobOriginalFunding, Transaction, UtxoEntry) {
        let params = crate::config::params::palw_t12_shipped_params();
        let h = Hash64::from_u64_word;
        let payer = h(4);
        let input = TransactionOutpoint::new(h(5), 0);
        let script = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&payer.as_bytes());
        let coin = UtxoEntry::new(100_000_000, script.clone(), 10, false);
        let mut tx = Transaction::default();
        tx.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
        tx.payload = b"exact-original-payload-fixture".to_vec();
        tx.inputs.push(TransactionInput::new(input, vec![], 0, 1));
        tx.outputs.push(TransactionOutput::new(99_999_000, script.clone()));
        tx.finalize();
        let quote = FastJobOriginalFunding {
            parent: h(1),
            offer: h(2),
            claim: h(3),
            payload: digest(&tx.payload),
            payer,
            input,
            amount: coin.amount,
            maximum_fee: 1000,
            envelope: NativeCarrierEnvelopeV22 {
                max_payload_bytes: tx.payload.len() as u64,
                max_inputs: 1,
                max_outputs: 1,
                max_signature_script_bytes: 0,
                max_output_script_bytes: script.script().len() as u64,
                max_sig_ops: 1,
                max_storage_mass: params.max_block_mass,
            },
        };
        (params, quote, tx, coin)
    }

    #[test]
    fn dedicated_original_quote_cannot_pay_another_input_payload_recipient_or_fee() {
        let (params, quote, tx, coin) = fixture();
        assert_eq!(quote.verify_transaction(&params, &PopulatedTransaction::new(&tx, vec![coin.clone()])).unwrap(), 1000);
        let check = |mut changed: Transaction, entry: UtxoEntry| {
            changed.finalize();
            // Populate every input so malformed quote shapes reach the native
            // exact-one-input guard rather than the wrapper's length assertion.
            let entries = vec![entry; changed.inputs.len()];
            quote.verify_transaction(&params, &PopulatedTransaction::new(&changed, entries)).is_err()
        };
        let mut changed = tx.clone();
        changed.payload.push(0);
        assert!(check(changed, coin.clone()));
        let mut changed = tx.clone();
        changed.inputs[0].previous_outpoint.index = 1;
        assert!(check(changed, coin.clone()));
        let mut changed = tx.clone();
        changed.outputs[0].value -= 1;
        assert!(check(changed, coin.clone()));
        let mut changed = tx.clone();
        changed.outputs[0].script_public_key = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&Hash64::from_u64_word(7).as_bytes());
        assert!(check(changed, coin.clone()));
        let mut changed = coin.clone();
        changed.amount += 1;
        assert!(check(tx.clone(), changed));
        let mut changed = tx;
        changed.inputs.push(changed.inputs[0].clone());
        assert!(check(changed, coin));
    }

    #[test]
    fn sealed_original_transfer_matches_full_transaction_and_actual_native_entry() {
        let (_, quote, tx, coin) = fixture();
        let h = Hash64::from_u64_word;
        let opening = OriginalOpening {
            version: 1,
            offer: quote.offer,
            lease: h(9),
            claim: quote.claim,
            transaction: tx.id(),
            transaction_hash: hash(&tx),
            source: PalwBlockContextV2 { block: h(8), daa_score: 20, blue_score: 20, subsidy: 0 },
            input: quote.input,
            input_amount: coin.amount,
            entry_hash: digest(&borsh::to_vec(&coin).unwrap()),
            fee: 1000,
            change: TransactionOutpoint::new(tx.id(), 0),
            change_amount: tx.outputs[0].value,
        };
        let transfer = VerifiedFastJobOriginalTransfer { opening };
        assert!(transfer.matches(&tx, &[coin.clone()]));
        assert!(transfer.permits_input(quote.input));
        assert!(!transfer.permits_input(TransactionOutpoint::new(quote.input.transaction_id, 1)));
        let mut changed = coin;
        changed.block_daa_score += 1;
        assert!(!transfer.matches(&tx, &[changed]));
        let mut changed = tx.clone();
        changed.inputs[0].signature_script.push(0);
        changed.finalize();
        assert!(!transfer.matches(&changed, &[]));
        let point = PalwBlockContextV2 { block: h(10), daa_score: 21, blue_score: 21, subsidy: 0 };
        let payment = OriginalPaymentV1 { opening: transfer.opening, accepted: point, accepted_clock_ms: 225_000 };
        let raw = borsh::to_vec(&payment).unwrap();
        let delta = crate::palw_state_v2::PalwStateDeltaV2 {
            point,
            entries: vec![crate::palw_state_v2::PalwDeltaEntryV2::KernelRouteRow {
                table: TABLE,
                key: key(PAID, tx.id()),
                old: Some(raw.clone()),
                new: Some(raw),
            }],
        };
        assert!(check_delta(&PalwChainStateV2::genesis(), &delta, false).is_err());
    }
}
