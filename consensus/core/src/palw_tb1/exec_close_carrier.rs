//! Input evidence carried by an ordinary lifecycle transaction in an isolated
//! EXEC close block. The transaction does not change the lifecycle state. Its
//! evidence is consumed only with the close's freeze marker and checked rules.
use super::{
    exec_registration::{ExecInputSetBinding, ExecRegistration, ExecRegistrationError, SignedExecRegistration, input_set_root, registration_key},
    freeze::{Tb1MiningClosure, Tb1MiningPurpose},
};
use crate::{
    Hash64,
    block::Block,
    header::Header,
    palw_model_market_v1::moe2::settlement::{Moe2ExecSlot, Moe2PreDrawQuote},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
use std::collections::BTreeMap;

mod accepted_packet;
pub mod template_packet;

pub const EXEC_CLOSE_CARRIER_TAG: &[u8; 8] = b"TB1EXC01";
const OWNER_SIGNATURE_BYTES: usize = crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;
const FUNDER_SIGNATURE_BYTES: usize = crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;
const LEGACY_CONTEXT_LIMIT: usize = 4096;
// The fixed paid preimage carries the 2,592-byte owner key, three profile roots,
// twelve common roots and a fixed-size signed pre-draw quote (395 B).
// A quote serializes a transaction outpoint, four hashes, two deadlines, six
// quantity limits, one worker-plan discriminant and the two price limits.
const QUOTE_BYTES: usize = (64 + 4) + 4 * 64 + 2 * 8 + 6 * 8 + 1 + 2 + 4;
const PAID_CONTEXT_BYTES: usize = super::exec_registration::QF1_PRIVATE_PAID_CONTEXT_DOMAIN.len()
    + 3 * 64 + 12 * 64 + 2592 + 32 + 33 + 4 * 4 + 3 * 8
    + super::exec_registration::MOE2_QUOTE_DOMAIN.len() + QUOTE_BYTES;

const BALLOT_CONTEXT_BYTES: usize = PAID_CONTEXT_BYTES - super::exec_registration::QF1_PRIVATE_PAID_CONTEXT_DOMAIN.len()
    + super::exec_registration::QF1_BALLOT_CONTEXT_DOMAIN.len();

const HEX64_CONTEXT_BYTES: usize = PAID_CONTEXT_BYTES - super::exec_registration::QF1_PRIVATE_PAID_CONTEXT_DOMAIN.len()
    + super::exec_registration::HEX64_PAID_CONTEXT_DOMAIN.len();

const TIMED_CONTEXT_BYTES: usize = HEX64_CONTEXT_BYTES + super::winner_clock::POLICY_BYTES;

const LOCAL_CONTEXT_BYTES: usize = TIMED_CONTEXT_BYTES + super::exec_registration::LOCAL_EVIDENCE_TAG.len() + 24;

const SPLIT_CONTEXT_BYTES: usize = LOCAL_CONTEXT_BYTES + super::exec_registration::SPLIT_FILING_TAG.len() + super::winner_capacity::SplitFilingPolicy::WIRE_BYTES;

const POST_FINAL_CONTEXT_BYTES: usize = SPLIT_CONTEXT_BYTES + super::exec_registration::PostFinalTerms::WIRE_BYTES;

const DEFERRED_AWARD_CONTEXT_BYTES: usize = POST_FINAL_CONTEXT_BYTES + super::exec_registration::DeferredAwardTerms::WIRE_BYTES;

fn is_ballot_context(context: &[u8]) -> bool {
    context.len() == BALLOT_CONTEXT_BYTES && context.starts_with(super::exec_registration::QF1_BALLOT_CONTEXT_DOMAIN)
}

// Only the explicit signed Court envelope has a variable extent. The GC2
// wrapper and fixed inner job must still pass valid_close_context_size.
// Signature, release and source checks belong to the normal EXEC admission.
fn court_envelope(context: &[u8]) -> bool {
    matches!(crate::palw_gc2::court_v3::registration::split(context), Ok(Some(_)))
}

fn valid_close_context_size(context: &[u8]) -> bool {
    if context.starts_with(crate::palw_gc2::court_v3::TAG) {
        // GC2CRT03 requires the paid split policy even when its inner
        // domain could otherwise fit the legacy opaque-context allowance.
        return matches!(crate::palw_gc2::registration::split_wrapper(context),
            Ok(Some((base, _))) if matches!(base.len(), SPLIT_CONTEXT_BYTES | POST_FINAL_CONTEXT_BYTES | DEFERRED_AWARD_CONTEXT_BYTES)
                && valid_context_size(base));
    }
    is_ballot_context(context) || valid_context_size(context)
}

pub(crate) fn valid_context_size(context: &[u8]) -> bool {
    match crate::palw_fast_final600::registration::split_wrapper(context) {
        Ok(Some((inner, _))) => return valid_context_size(inner),
        Err(_) => return false,
        Ok(None) => {}
    }
    match crate::palw_gc2::registration::split_wrapper(context) {
        Ok(Some((base, _))) => return valid_context_size(base),
        Err(_) => return false,
        Ok(None) => {}
    }
    (1..=LEGACY_CONTEXT_LIMIT).contains(&context.len())
        || (matches!(context.len(), TIMED_CONTEXT_BYTES | LOCAL_CONTEXT_BYTES | SPLIT_CONTEXT_BYTES) && context.starts_with(super::exec_registration::HEX64_COURT_CONTEXT_DOMAIN))
        || (context.len() == POST_FINAL_CONTEXT_BYTES && context.starts_with(super::exec_registration::HEX64_POST_FINAL_DOMAIN))
        || (context.len() == DEFERRED_AWARD_CONTEXT_BYTES && context.starts_with(super::exec_registration::HEX64_DEFERRED_AWARD_DOMAIN))
        || (context.len() == HEX64_CONTEXT_BYTES && (context.starts_with(super::exec_registration::HEX64_PAID_CONTEXT_DOMAIN)
                || context.starts_with(super::exec_registration::HEX64_TICKET_QUALIFIED_DOMAIN)))
        || (context.len() == PAID_CONTEXT_BYTES && context.starts_with(super::exec_registration::QF1_PRIVATE_PAID_CONTEXT_DOMAIN))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecCloseCarrierError {
    Encoding,
    Limit,
    SlotOrder,
    Multiple,
    Missing,
    Position,
    Freeze,
    Registration(ExecRegistrationError),
}

/// Capacity refusal from the selected parent before producer signing.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("shared EXEC requested {requested} Court marker turns, {remaining} free: {reason}")]
pub struct SharedCourtRefusal {
    pub requested: usize,
    pub remaining: usize,
    pub reason: &'static str,
}

struct Record<'a> {
    slot: u64,
    funding_ref: [u8; 64],
    context: &'a [u8],
    owner_signature: MLDSA87Signature,
    quote_consent: Option<MLDSA87Signature>,
}

/// Read-only projection from the nonce- and owner-bound registration.
/// Kept outside the carrier codec. A quote alone carries no evidence of
/// the chosen review profile, model decision or qualified preparation.
pub struct ObservedExecSlot {
    pub(crate) preparation: Hash64,
    pub(crate) slot: Moe2ExecSlot,
    pub(crate) paid: Option<PaidPreparation>,
}

pub(crate) struct PaidPreparation {
    pub preparation: Hash64,
    pub slot: Moe2ExecSlot,
    pub decision: Hash64,
    pub descriptor: Hash64,
    pub qualified: Hash64,
    pub closure: Tb1MiningClosure,
    pub open_daa: u64,
    pub deadline: u64,
}

pub struct ExecCloseCarrier<'a> {
    pub closure: Tb1MiningClosure,
    pub preparation: Hash64,
    pub qualified_rounds: Hash64,
    records: Vec<Record<'a>>,
}

fn take<'a, const N: usize>(bytes: &mut &'a [u8]) -> Result<[u8; N], ExecCloseCarrierError> {
    take_ref(bytes).copied()
}

/// Locate the one lifecycle transaction carrying this block's signed EXEC close.
pub fn carrier_transaction(txs: &[Transaction]) -> Result<&Transaction, ExecCloseCarrierError> {
    use ExecCloseCarrierError::*;
    let mut found =
        txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG));
    let tx = found.next().ok_or(Missing)?;
    if found.next().is_some() {
        return Err(Multiple);
    }
    Ok(tx)
}

struct RecordBytes<'a> {
    slot: u64,
    funding_ref: [u8; 64],
    context: &'a [u8],
    owner_signature: &'a [u8; OWNER_SIGNATURE_BYTES],
    quote_consent: Option<&'a [u8; FUNDER_SIGNATURE_BYTES]>,
}

fn take_ref<'a, const N: usize>(bytes: &mut &'a [u8]) -> Result<&'a [u8; N], ExecCloseCarrierError> {
    let (value, tail) = bytes.split_first_chunk::<N>().ok_or(ExecCloseCarrierError::Encoding)?;
    *bytes = tail;
    Ok(value)
}

impl<'a> RecordBytes<'a> {
    fn read(bytes: &mut &'a [u8]) -> Result<Self, ExecCloseCarrierError> {
        use ExecCloseCarrierError::*;
        let slot = u64::from_be_bytes(take(bytes)?);
        let funding_ref = take(bytes)?;
        let len = usize::from(u16::from_be_bytes(take(bytes)?));
        let fixed = PAID_CONTEXT_BYTES.max(DEFERRED_AWARD_CONTEXT_BYTES)
            + crate::palw_gc2::registration::WRAPPER_OVERHEAD + crate::palw_fast_final600::registration::WRAPPER_OVERHEAD;
        if len == 0 || (len > fixed && !bytes.get(..len).is_some_and(court_envelope)) {
            return Err(Limit);
        }
        let (context, tail) = bytes.split_at_checked(len).ok_or(Encoding)?;
        if !valid_close_context_size(context) {
            return Err(Limit);
        }
        *bytes = tail;
        let owner_signature = take_ref(bytes)?;
        let quote_consent = match take::<1>(bytes)? {
            [0] if len <= LEGACY_CONTEXT_LIMIT && !court_envelope(context) => None,
            [1] => Some(take_ref(bytes)?),
            _ => return Err(Encoding),
        };
        Ok(Self { slot, funding_ref, context, owner_signature, quote_consent })
    }
}

impl<'a> ExecCloseCarrier<'a> {
    /// The isolated ballot-intent contract predates the general paid-context fence.
    pub(super) fn supports_contexts_at(&self, config: &crate::config::params::Params, daa: u64) -> bool {
        let current = config.palw_current_protocol_active_at(daa);
        let mut ballot = false;
        for row in &self.records {
            if is_ballot_context(row.context) {
                ballot = true;
            } else if !current && row.context.len() > LEGACY_CONTEXT_LIMIT {
                return false;
            }
        }
        !ballot || config.private_mad2_exec_intent()
    }

    pub fn closure_from_block(block: &'a Block, max_bytes: usize) -> Result<Tb1MiningClosure, ExecCloseCarrierError> {
        Ok(Self::header_from_block(block, max_bytes)?.closure)
    }

    pub fn preparation_from_block(block: &'a Block, max_bytes: usize) -> Result<Hash64, ExecCloseCarrierError> {
        Ok(Self::header_from_block(block, max_bytes)?.preparation)
    }

    /// Inspect the bounded carrier prefix before loading preparation history.
    /// The full close, including its registrations, still requires verification.
    pub fn candidate_freeze(
        block: &'a Block, selected_parent: Hash64, max_bytes: usize,
    ) -> Result<(Hash64, [u8; 64]), ExecCloseCarrierError> {
        let carrier = Self::header_from_block(block, max_bytes)?;
        if !carrier.closure.round.accepts_exec_close_at(block.header.blue_score, block.header.daa_score) {
            return Err(ExecCloseCarrierError::Position);
        }
        Ok((carrier.preparation, carrier.closure.commitment(selected_parent)))
    }

    /// Prefix filter only. The selected parent's PREPARED row and the
    /// original authenticated calendar are mandatory in full verification.
    pub fn candidate_hint(block: &'a Block, selected_parent: Hash64, max_bytes: usize, params: &crate::config::params::Params)
        -> Result<(Hash64, [u8; 64]), ExecCloseCarrierError> {
        let h = &block.header;
        if !params.palw_tb1_generation.is_some_and(|r| r.edge_commitments.is_some() && h.daa_score >= r.activation_daa) {
            return Self::candidate_freeze(block, selected_parent, max_bytes);
        }
        let carrier = Self::header_from_block(block, max_bytes)?;
        let round = &carrier.closure.round;
        if h.blue_score < round.close_blue_score || h.daa_score >= round.release_from_daa
            || round.release_from_daa >= round.deadline_exclusive_daa {
            return Err(ExecCloseCarrierError::Position);
        }
        Ok((carrier.preparation, carrier.closure.commitment(selected_parent)))
    }

    fn header_from_block(block: &'a Block, max_bytes: usize) -> Result<Self, ExecCloseCarrierError> {
        let payload = carrier_transaction(&block.transactions)?.payload.as_slice();
        if payload.len() > max_bytes {
            return Err(ExecCloseCarrierError::Limit);
        }
        Ok(Self::read_prefix(payload, usize::from(u16::MAX))?.0)
    }

    /// Locate the single carrier in a body already checked against its header.
    /// Looking at the coinbase alone cannot authenticate the allocation set.
    pub fn from_block(block: &'a Block, max_records: usize, max_bytes: usize) -> Result<Self, ExecCloseCarrierError> {
        Self::decode(carrier_transaction(&block.transactions)?.payload.as_slice(), max_records, max_bytes)
    }

    pub fn decode(payload: &'a [u8], max_records: usize, max_bytes: usize) -> Result<Self, ExecCloseCarrierError> {
        use ExecCloseCarrierError::*;
        if payload.len() > max_bytes {
            return Err(Limit);
        }
        let (mut carrier, count, mut bytes) = Self::read_prefix(payload, max_records)?;
        // Slot, funding reference, context length, at least one context byte,
        // owner signature and consent tag must exist before allocating rows.
        if count > bytes.len() / (8 + 64 + 2 + 1 + OWNER_SIGNATURE_BYTES + 1) {
            return Err(Encoding);
        }
        carrier.records.reserve_exact(count);
        let mut prior = None;
        for _ in 0..count {
            let row = RecordBytes::read(&mut bytes)?;
            if prior.is_some_and(|slot| slot >= row.slot) {
                return Err(SlotOrder);
            }
            prior = Some(row.slot);
            carrier.records.push(Record {
                slot: row.slot,
                funding_ref: row.funding_ref,
                context: row.context,
                owner_signature: MLDSA87Signature::new(*row.owner_signature),
                quote_consent: row.quote_consent.map(|consent| MLDSA87Signature::new(*consent)),
            });
        }
        if !bytes.is_empty() {
            return Err(Encoding);
        }
        Ok(carrier)
    }

    /// Inspect one proposed slot before publishing the paid close. This does not establish inclusion.
    pub fn proposed_registration(&self, slot: u64) -> Result<(usize, ExecRegistration<'a>), ExecCloseCarrierError> {
        let row = self.records.iter().find(|row| row.slot == slot).ok_or(ExecCloseCarrierError::Missing)?;
        Ok((row.context.len(), self.decode_context(row.context)?))
    }

    /// Match the same signed registration inside another carrier for the same
    /// EXEC close. The consumer set may grow, changing the freeze commitment.
    /// Callers must authenticate the actual selected receipt and close.
    pub fn contains_signed_slot(&self, expected: &ExecCloseCarrier<'_>, slot: u64) -> bool {
        if !self.same_qualified_close(expected) {
            return false;
        }
        let lookup = |rows: &[Record<'_>]| rows.binary_search_by_key(&slot, |row| row.slot).ok();
        lookup(&self.records).zip(lookup(&expected.records)).is_some_and(|(actual, local)| {
            let actual = &self.records[actual];
            let local = &expected.records[local];
            actual.context == local.context
                && actual.funding_ref == local.funding_ref
                && actual.owner_signature.as_slice() == local.owner_signature.as_slice()
                && actual.quote_consent.as_ref().map(|signature| signature.as_slice())
                    == local.quote_consent.as_ref().map(|signature| signature.as_slice())
        })
    }

    fn same_qualified_close(&self, expected: &ExecCloseCarrier<'_>) -> bool {
        self.preparation == expected.preparation
            && self.qualified_rounds == expected.qualified_rounds
            && self.closure.round.id() == expected.closure.round.id()
            && self.closure.qual_root == expected.closure.qual_root
            && self.closure.policy_root == expected.closure.policy_root
    }

    pub fn registration_count(&self) -> usize {
        self.records.len()
    }

    /// AUTH_LIMITS_V1 source quote. Reuse the bounded variable Court
    /// envelope scanner and the legacy consent flag, without allocating
    /// registration or signature arrays or verifying any authority here.
    pub(crate) fn authorization_count(payload: &'a [u8], max_checks: usize) -> Result<usize, ExecCloseCarrierError> {
        use ExecCloseCarrierError::{Encoding, Limit};
        let (_, count, mut bytes) = Self::read_prefix(payload, max_checks)?;
        let mut checks = count;
        for _ in 0..count {
            let row = RecordBytes::read(&mut bytes)?;
            let approvals = crate::pq_accounts::auth_limits::court_approvals(row.context).map_err(|_| Encoding)?;
            checks = checks.checked_add(approvals).filter(|&n| n <= max_checks).ok_or(Limit)?;
            if row.quote_consent.is_some() {
                checks = checks.checked_add(1).filter(|&n| n <= max_checks).ok_or(Limit)?;
            }
        }
        if !bytes.is_empty() { return Err(Encoding); }
        Ok(checks)
    }

    /// Borrow only the original registration identities. The selected P2
    /// population is keyed by this exact context digest and carrier slot.
    /// No owner, quote, worker or Court verification is performed here.
    pub(crate) fn visit_authorization_slots(
        payload: &'a [u8],
        mut visit: impl FnMut(Hash64, u64) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let invalid = |_| std::io::ErrorKind::InvalidData;
        let limit = crate::pq_accounts::auth_limits::TX_MAX.checks as usize;
        let (_, count, mut bytes) = Self::read_prefix(payload, limit).map_err(invalid)?;
        for _ in 0..count {
            let row = RecordBytes::read(&mut bytes).map_err(invalid)?;
            visit(Hash64::from_bytes(registration_key(row.context)), row.slot)?;
        }
        if !bytes.is_empty() { return Err(std::io::ErrorKind::InvalidData.into()); }
        Ok(())
    }

    /// Template capacity hint. Count only registrations with the deferred
    /// award codec. This does not authenticate a registration or grant a slot.
    pub fn shared_slot_count(payload: &'a [u8]) -> Result<usize, ExecCloseCarrierError> {
        let (_, count, mut bytes) = Self::read_prefix(payload, usize::from(u16::MAX))?;
        let mut shared = 0;
        for _ in 0..count {
            let row = RecordBytes::read(&mut bytes)?;
            let context = crate::palw_gc2::registration::base_context(row.context).map_err(|_| ExecCloseCarrierError::Encoding)?;
            if context.len() == DEFERRED_AWARD_CONTEXT_BYTES && context.starts_with(super::exec_registration::HEX64_DEFERRED_AWARD_DOMAIN) {
                shared += 1;
            }
        }
        if !bytes.is_empty() { return Err(ExecCloseCarrierError::Encoding); }
        Ok(shared)
    }

    /// Local candidate filter. The normal close still verifies all signatures,
    /// paid terms, resource limits and the selected preparation at acceptance.
    pub fn template_phases_fit(
        payload: &'a [u8], state: &crate::palw_state_v2::PalwChainStateV2,
        params: &crate::config::params::Params, blue: u64, daa: u64,
        period: u8, width: u64, free: usize,
    ) -> Result<bool, ExecCloseCarrierError> {
        Self::shared_court_refusal(payload, state, params, blue, daa, period, width, free)
            .map(|refusal| refusal.is_none())
    }

    /// Review the same batch as the template filter and retain the planner's reason.
    pub fn shared_court_refusal(
        payload: &'a [u8], state: &crate::palw_state_v2::PalwChainStateV2,
        params: &crate::config::params::Params, blue: u64, daa: u64,
        period: u8, width: u64, free: usize,
    ) -> Result<Option<SharedCourtRefusal>, ExecCloseCarrierError> {
        let needed = Self::shared_slot_count(payload)?;
        let refusal = |reason| SharedCourtRefusal { requested: needed, remaining: free, reason };
        if needed == 0 { return Ok(None); }
        if needed > free { return Ok(Some(refusal("no remaining independent Court marker turn"))); }
        let Some(policy) = params.palw_tb1_stage_capacity_policy().filter(|policy| policy.original_window) else { return Ok(None) };
        let (carrier, count, mut bytes) = Self::read_prefix(payload, usize::from(u16::MAX))?;
        let Some(id) = state.tb1_common_preparation_assignment(carrier.preparation) else { return Ok(None) };
        let reservation = state.tb1_stage_reservation(id).map_err(|_| ExecCloseCarrierError::Freeze)?;
        if !reservation.is_some_and(|row| row.assignment == id && row.policy == policy.id()) { return Ok(None); }
        let mut slots = Vec::with_capacity(needed);
        let invalid = ExecCloseCarrierError::Registration(ExecRegistrationError::Terms);
        for _ in 0..count {
            let record = RecordBytes::read(&mut bytes)?;
            let context = crate::palw_gc2::registration::base_context(record.context).map_err(|_| invalid)?;
            if context.len() != DEFERRED_AWARD_CONTEXT_BYTES
                || !context.starts_with(super::exec_registration::HEX64_DEFERRED_AWARD_DOMAIN) { continue; }
            let row = carrier.decode_context(record.context)?;
            let clock = row.court_policy.ok_or(invalid)?;
            let (hard, _) = clock.hard_deadline_window(daa, row.deadline_exclusive_daa, row.quote.ok_or(invalid)?.deadline)
                .ok_or(invalid)?;
            let stages = super::winner_capacity::PeriodicCourtStages::from_signed(clock,
                row.local_evidence_policy.ok_or(invalid)?, row.split_filing_policy.ok_or(invalid)?,
                row.post_final.ok_or(invalid)?).map_err(|_| invalid)?;
            slots.push(Some((stages, hard)));
        }
        let close_bound = params.palw_prospective_court_close_bound(state, blue, daa)
            .map_err(|_| ExecCloseCarrierError::Freeze)?;
        Ok(state.plan_court_phases(blue, daa, period, width, &slots, close_bound).err().map(refusal))
    }

    fn read_prefix(payload: &'a [u8], max_records: usize) -> Result<(Self, usize, &'a [u8]), ExecCloseCarrierError> {
        use ExecCloseCarrierError::*;
        let mut bytes = payload.strip_prefix(EXEC_CLOSE_CARRIER_TAG).ok_or(Encoding)?;
        let closure = Tb1MiningClosure::deserialize(&mut bytes).map_err(|_| Encoding)?;
        if closure.round.purpose != Tb1MiningPurpose::Exec {
            return Err(Encoding);
        }
        let preparation = Hash64::from_bytes(take(&mut bytes)?);
        let qualified_rounds = Hash64::from_bytes(take(&mut bytes)?);
        let count = usize::from(u16::from_be_bytes(take(&mut bytes)?));
        // Each row has the same minimum size even if its context and consent
        // were absent. Refuse implausible counts before allocating signatures.
        if count > max_records || count > bytes.len() / (8 + 64 + 2 + OWNER_SIGNATURE_BYTES + 1) {
            return Err(Limit);
        }
        Ok((Self { closure, preparation, qualified_rounds, records: Vec::new() }, count, bytes))
    }

    /// Stream the literal signed preimages in a body authenticated to an accepted
    /// native close. This is an inventory projection; it never admits a new slot.
    /// Only a single record's borrowed context and signatures are live at once.
    pub fn visit_accepted_registration_bytes_v1(
        block:&Block,receipt:&super::moe2_exec_close::Moe2ExecCloseReceipt,
        mut visit:impl FnMut(u64,[u8;64],&ExecRegistration<'_>,&[u8],&[u8],Option<&[u8]>)->std::io::Result<()>,
    )->std::io::Result<()>{
        let why=|e:ExecCloseCarrierError|std::io::Error::new(std::io::ErrorKind::InvalidData,format!("{e:?}"));
        let tx=carrier_transaction(&block.transactions).map_err(why)?;
        let (carrier,count,mut bytes)=ExecCloseCarrier::read_prefix(&tx.payload,usize::from(u16::MAX)).map_err(why)?;
        if receipt.preparation_for(block.hash())!=Some(carrier.preparation) || receipt.freeze_id!=carrier.closure.commitment(receipt.selected_parent()){
            return Err(why(ExecCloseCarrierError::Freeze));
        }
        let mut previous=None;
        for _ in 0..count{
            let row=RecordBytes::read(&mut bytes).map_err(why)?;
            if previous.is_some_and(|slot|slot>=row.slot){return Err(why(ExecCloseCarrierError::SlotOrder));}
            previous=Some(row.slot);
            let signature=MLDSA87Signature::new(*row.owner_signature);
            let (registered,key)=ExecRegistration::verify(row.context,&signature).map_err(|e|why(ExecCloseCarrierError::Registration(e)))?;
            if registered.preparation!=carrier.preparation || registered.qualified_rounds!=carrier.qualified_rounds
                || registered.quote.is_some()!=row.quote_consent.is_some()
                || (registered.quote.is_some() && row.funding_ref!=Moe2ExecSlot::consent_ref(key,row.slot)){
                return Err(why(ExecCloseCarrierError::Registration(ExecRegistrationError::Context)));
            }
            visit(row.slot,row.funding_ref,&registered,row.context,row.owner_signature.as_slice(),row.quote_consent.map(|s|s.as_slice()))?;
        }
        if !bytes.is_empty(){return Err(why(ExecCloseCarrierError::Encoding));}
        Ok(())
    }

    /// Recover the preimage of a reservation committed by a selected-parent
    /// state. The caller supplies the stored close payload after checking the row
    /// and the close's ancestry. The row already authenticates the signed
    /// registration and quote, so historic signatures need no second pass.
    pub fn read_reserved_slot(
        close: &Header,
        payload: &'a [u8],
        wanted_slot: u64,
        reservation: Hash64,
    ) -> Result<(Hash64, Moe2ExecSlot), ExecCloseCarrierError> {
        Self::read_observed_slot(close, payload, wanted_slot, reservation).map(|v| (v.preparation, v.slot))
    }

    /// Only for an authenticated selected body and its accepted reservation.
    pub fn read_observed_slot(
        close: &Header,
        payload: &'a [u8],
        wanted_slot: u64,
        reservation: Hash64,
    ) -> Result<ObservedExecSlot, ExecCloseCarrierError> {
        let (carrier, row) = Self::read_slot(payload, wanted_slot)?;
        let registration = carrier.decode_context(row.context)?;
        if row.quote_consent.is_none() || row.funding_ref != Moe2ExecSlot::consent_ref(registration.key, row.slot) {
            return Err(ExecCloseCarrierError::Registration(ExecRegistrationError::FundingReference));
        }
        use super::exec_registration::ExecRegistrationProfile;
        let paid = match registration.profile {
            ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, .. }
                if registration.ticket_qualified_panel && registration.fast_final.is_none()
                    && registration.quote.is_some_and(|quote|
                        quote.model == registration.class_id && quote.artifact_root == registration.model_root) =>
                Some((accepted, descriptor, registration.open_daa, registration.deadline_exclusive_daa)),
            _ => None,
        };
        let (preparation, slot) = Self::bind_reserved_registration(close.hash, close.daa_score, row.slot, reservation, registration)?;
        Ok(ObservedExecSlot {
            preparation, slot,
            paid: paid.map(|(decision, descriptor, open_daa, deadline)| PaidPreparation {
                preparation, slot, decision, descriptor, open_daa, deadline,
                qualified: carrier.qualified_rounds, closure: carrier.closure,
            }),
        })
    }

    /// Read the registration from the exact close already authenticated by
    /// the selected branch, including closes that made no mining reservation.
    pub fn read_accepted_registration(
        block: &'a Block,
        receipt: &super::moe2_exec_close::Moe2ExecCloseReceipt,
        slot: u64,
    ) -> Result<(&'a [u8], ExecRegistration<'a>, [u8; 64]), ExecCloseCarrierError> {
        let (carrier, row) = Self::accepted_record(block, receipt, slot)?;
        Ok((row.context, carrier.decode_context(row.context)?, row.funding_ref))
    }

    /// Borrow the exact signed bytes already authenticated at this close.
    /// Reuse the ordinary slot reader. Do not reverify every other owner
    /// while recovering a single retained Court registration.
    pub(crate) fn accepted_authority_bytes(
        block: &'a Block,
        receipt: &super::moe2_exec_close::Moe2ExecCloseReceipt,
        slot: u64,
    ) -> Result<(&'a [u8], &'a [u8], Option<&'a [u8]>), ExecCloseCarrierError> {
        let (_, row) = Self::accepted_record(block, receipt, slot)?;
        Ok((row.context, row.owner_signature.as_slice(), row.quote_consent.map(|bytes| bytes.as_slice())))
    }

    fn accepted_record(
        block: &'a Block,
        receipt: &super::moe2_exec_close::Moe2ExecCloseReceipt,
        slot: u64,
    ) -> Result<(Self, RecordBytes<'a>), ExecCloseCarrierError> {
        let (carrier, row) = Self::read_slot(carrier_transaction(&block.transactions)?.payload.as_slice(), slot)?;
        if receipt.block != block.hash()
            || receipt.preparation != carrier.preparation
            || receipt.freeze_id != carrier.closure.commitment(receipt.selected_parent)
        {
            return Err(ExecCloseCarrierError::Freeze);
        }
        Ok((carrier, row))
    }

    fn decode_context(&self, context: &'a [u8]) -> Result<ExecRegistration<'a>, ExecCloseCarrierError> {
        let registration =
            ExecRegistration::decode(context, registration_key(context)).map_err(ExecCloseCarrierError::Registration)?;
        if (registration.preparation, registration.qualified_rounds) != (self.preparation, self.qualified_rounds) {
            return Err(ExecCloseCarrierError::Registration(ExecRegistrationError::Context));
        }
        Ok(registration)
    }

    fn read_slot(payload: &'a [u8], wanted_slot: u64) -> Result<(Self, RecordBytes<'a>), ExecCloseCarrierError> {
        use ExecCloseCarrierError::*;
        let (carrier, count, mut bytes) = Self::read_prefix(payload, usize::from(u16::MAX))?;
        let mut prior = None;
        let mut result = None;
        for _ in 0..count {
            let row = RecordBytes::read(&mut bytes)?;
            if prior.is_some_and(|slot| slot >= row.slot) {
                return Err(SlotOrder);
            }
            prior = Some(row.slot);
            if row.slot == wanted_slot {
                result = Some(row);
            }
        }
        if !bytes.is_empty() {
            return Err(Encoding);
        }
        Ok((carrier, result.ok_or(Missing)?))
    }

    /// Open the already committed reservation with the owner's original
    /// registration preimage. The native parent reservation, not this
    /// transport, is the authority that the close accepted the signatures.
    pub(crate) fn open_reserved_context(
        close: Hash64,
        close_daa: u64,
        slot: u64,
        reservation: Hash64,
        context: &[u8],
    ) -> Result<(Hash64, Moe2ExecSlot), ExecCloseCarrierError> {
        use ExecCloseCarrierError::*;
        if !valid_context_size(context) {
            return Err(Limit);
        }
        let registration = ExecRegistration::decode(context, registration_key(context)).map_err(Registration)?;
        Self::bind_reserved_registration(close, close_daa, slot, reservation, registration)
    }

    fn bind_reserved_registration(
        close: Hash64,
        close_daa: u64,
        slot: u64,
        reservation: Hash64,
        registration: ExecRegistration<'_>,
    ) -> Result<(Hash64, Moe2ExecSlot), ExecCloseCarrierError> {
        use ExecCloseCarrierError::Registration;
        let quote = registration.quote.ok_or(Registration(ExecRegistrationError::FundingReference))?;
        let resolved = Moe2ExecSlot { registration: registration.key, slot, close, close_daa, quote };
        if resolved.reservation_key() != reservation {
            return Err(Registration(ExecRegistrationError::Context));
        }
        Ok((registration.preparation, resolved))
    }

    /// Size-only callers may quote fixed registrations. A variable-size
    /// GC2CRT03 registration needs the actual bytes in encoded_context_len.
    pub fn encoded_len(
        closure: &Tb1MiningClosure, rows: impl ExactSizeIterator<Item = (usize, bool)>,
    ) -> Result<usize, ExecCloseCarrierError> {
        Self::encoded_extent(closure, rows.map(|(len, consent)| (len, consent, false)))
    }

    /// Quote the bytes actually carried, including all source approvals.
    pub fn encoded_context_len<'b>(
        closure: &Tb1MiningClosure, rows: impl ExactSizeIterator<Item = (&'b [u8], bool)>,
    ) -> Result<usize, ExecCloseCarrierError> {
        Self::encoded_extent(closure, rows.map(|(context, consent)| {
            if context.len() > usize::from(u16::MAX) || !valid_close_context_size(context) {
                return (0, consent, false);
            }
            (context.len(), consent, court_envelope(context))
        }))
    }

    fn encoded_extent(
        closure: &Tb1MiningClosure, rows: impl ExactSizeIterator<Item = (usize, bool, bool)>,
    ) -> Result<usize, ExecCloseCarrierError> {
        use ExecCloseCarrierError::{Encoding, Limit};
        u16::try_from(rows.len()).map_err(|_| Limit)?;
        let header = EXEC_CLOSE_CARRIER_TAG.len() + borsh::object_length(closure).map_err(|_| Encoding)? + 64 + 64 + 2;
        rows.into_iter().try_fold(header, |size, (context, consent, court)| {
            let gc2_size = context.checked_sub(crate::palw_gc2::registration::WRAPPER_OVERHEAD)
                .is_some_and(|base| matches!(base, HEX64_CONTEXT_BYTES | TIMED_CONTEXT_BYTES | LOCAL_CONTEXT_BYTES | SPLIT_CONTEXT_BYTES | POST_FINAL_CONTEXT_BYTES | DEFERRED_AWARD_CONTEXT_BYTES));
            let fast_size = context.checked_sub(crate::palw_fast_final600::registration::WRAPPER_OVERHEAD
                + crate::palw_gc2::registration::WRAPPER_OVERHEAD)
                .is_some_and(|base| matches!(base, POST_FINAL_CONTEXT_BYTES | DEFERRED_AWARD_CONTEXT_BYTES));
            if court && !consent { return Err(Limit); }
            if !(1..=LEGACY_CONTEXT_LIMIT).contains(&context) && !((court || matches!(context, PAID_CONTEXT_BYTES | BALLOT_CONTEXT_BYTES | HEX64_CONTEXT_BYTES | TIMED_CONTEXT_BYTES | LOCAL_CONTEXT_BYTES | SPLIT_CONTEXT_BYTES | POST_FINAL_CONTEXT_BYTES | DEFERRED_AWARD_CONTEXT_BYTES) || gc2_size || fast_size) && consent) {
                return Err(Limit);
            }
            let bytes = 8 + 64 + 2 + context + OWNER_SIGNATURE_BYTES + 1 + usize::from(consent) * FUNDER_SIGNATURE_BYTES;
            size.checked_add(bytes).ok_or(Limit)
        })
    }

    /// Bind independently signed single-registration drafts to one EXEC close.
    /// A producer must still verify every row against the selected PREPARED
    /// state and sign its own fee-bearing carrier over the resulting payload.
    pub fn merge_signed_registrations(
        drafts: &[Self],
        max_records: usize,
        max_bytes: usize,
    ) -> Result<Vec<u8>, ExecCloseCarrierError> {
        use ExecCloseCarrierError::{Freeze, Limit, Missing};
        let first = drafts.first().ok_or(Missing)?;
        if drafts.len() > max_records || drafts.len() > usize::from(u16::MAX) {
            return Err(Limit);
        }
        let mut rows = Vec::with_capacity(drafts.len());
        for draft in drafts {
            if !first.same_qualified_close(draft) {
                return Err(Freeze);
            }
            let [row] = draft.records.as_slice() else { return Err(Limit) };
            rows.push(SignedExecRegistration {
                context: row.context, owner_signature: &row.owner_signature, slot: row.slot,
                funding_ref: row.funding_ref, quote_consent: row.quote_consent.as_ref(),
            });
        }
        rows.sort_unstable_by_key(|row| row.slot);
        if rows.windows(2).any(|pair| pair[0].slot == pair[1].slot) {
            return Err(ExecCloseCarrierError::SlotOrder);
        }
        // As in ExecInputSetBinding::verify, a second slot cannot
        // reserve the same registration, even with a new funding ref.
        let mut registrations = std::collections::BTreeSet::new();
        if rows.iter().any(|row| !registrations.insert(registration_key(row.context))) {
            return Err(ExecCloseCarrierError::Registration(ExecRegistrationError::Duplicate));
        }
        let mut closure = first.closure;
        Self::encode_signed_batch(&mut closure, first.preparation, first.qualified_rounds, &rows, max_records, max_bytes)
    }

    /// Build the common close from independently signed rows in slot order.
    /// Candidate admission still verifies the rows and all contextual funding.
    pub fn encode_signed_batch(
        closure: &mut Tb1MiningClosure,
        preparation: Hash64,
        qualified_rounds: Hash64,
        records: &[SignedExecRegistration<'_>],
        max_records: usize,
        max_bytes: usize,
    ) -> Result<Vec<u8>, ExecCloseCarrierError> {
        use ExecCloseCarrierError::{Limit, Registration, SlotOrder};
        if records.len() > max_records || records.len() > usize::from(u16::MAX) {
            return Err(Limit);
        }
        if records.windows(2).any(|pair| pair[0].slot >= pair[1].slot) {
            return Err(SlotOrder);
        }
        let allocations = records.iter().map(|row| (row.slot, (registration_key(row.context), row.funding_ref))).collect();
        let mut bound = *closure;
        bound.consumer_set_root = input_set_root(preparation, qualified_rounds.as_bytes(), &allocations).map_err(Registration)?;
        let bytes = Self::encode(&bound, preparation, qualified_rounds, records, max_records, max_bytes)?;
        *closure = bound;
        Ok(bytes)
    }

    pub fn encode(
        closure: &Tb1MiningClosure,
        preparation: Hash64,
        qualified_rounds: Hash64,
        records: &[SignedExecRegistration<'_>],
        max_records: usize,
        max_bytes: usize,
    ) -> Result<Vec<u8>, ExecCloseCarrierError> {
        use ExecCloseCarrierError::*;
        let count = u16::try_from(records.len()).map_err(|_| Limit)?;
        if records.len() > max_records {
            return Err(Limit);
        }
        if closure.round.purpose != Tb1MiningPurpose::Exec {
            return Err(Encoding);
        }
        if records.windows(2).any(|pair| pair[0].slot >= pair[1].slot) {
            return Err(SlotOrder);
        }
        let len = Self::encoded_context_len(closure, records.iter().map(|row| (row.context, row.quote_consent.is_some())))?;
        if len > max_bytes {
            return Err(Limit);
        }
        let mut bytes = Vec::with_capacity(len);
        bytes.extend_from_slice(EXEC_CLOSE_CARRIER_TAG);
        closure.serialize(&mut bytes).map_err(|_| Encoding)?;
        bytes.extend_from_slice(preparation.as_byte_slice());
        bytes.extend_from_slice(qualified_rounds.as_byte_slice());
        bytes.extend_from_slice(&count.to_be_bytes());
        for row in records {
            bytes.extend_from_slice(&row.slot.to_be_bytes());
            bytes.extend_from_slice(&row.funding_ref);
            bytes.extend_from_slice(&u16::try_from(row.context.len()).map_err(|_| Limit)?.to_be_bytes());
            bytes.extend_from_slice(row.context);
            bytes.extend_from_slice(row.owner_signature.as_slice());
            bytes.push(u8::from(row.quote_consent.is_some()));
            if let Some(consent) = row.quote_consent {
                bytes.extend_from_slice(consent.as_slice());
            }
        }
        if bytes.len() > max_bytes {
            return Err(Limit);
        }
        Ok(bytes)
    }

    /// Use the candidate's actual parent and its coinbase's freeze marker.
    /// The caller checks the preparation, qualified dealer roster, signed
    /// schedules and mining eligibility independently before a reservation.
    pub fn verify<'state>(
        &self,
        parent: Hash64,
        blue_score: u64,
        daa_score: u64,
        freeze_marker: [u8; 64],
        funder_at_preparation: impl FnMut(&Moe2PreDrawQuote) -> Option<&'state [u8]>,
    ) -> Result<BTreeMap<u64, ExecRegistration<'_>>, ExecCloseCarrierError> {
        use ExecCloseCarrierError::*;
        let round = &self.closure.round;
        if !round.accepts_exec_close_at(blue_score, daa_score) {
            return Err(Position);
        }
        self.verify_records(parent, freeze_marker, funder_at_preparation)
    }

    /// Verify registration signatures, input bindings and the parent-bound
    /// marker only. Callers must independently verify the admission calendar.
    pub fn verify_records<'state>(
        &self, parent: Hash64, freeze_marker: [u8; 64],
        funder_at_preparation: impl FnMut(&Moe2PreDrawQuote) -> Option<&'state [u8]>,
    ) -> Result<BTreeMap<u64, ExecRegistration<'_>>, ExecCloseCarrierError> {
        use ExecCloseCarrierError::*;
        if self.closure.commitment(parent) != freeze_marker {
            return Err(Freeze);
        }
        let witnesses: Vec<_> = self
            .records
            .iter()
            .map(|row| SignedExecRegistration {
                context: row.context,
                owner_signature: &row.owner_signature,
                slot: row.slot,
                funding_ref: row.funding_ref,
                quote_consent: row.quote_consent.as_ref(),
            })
            .collect();
        ExecInputSetBinding {
            preparation: self.preparation,
            qualified_rounds: self.qualified_rounds,
            consumer_set_root: self.closure.consumer_set_root,
        }
        .verify(&witnesses, self.records.len(), funder_at_preparation)
        .map_err(Registration)
    }
}

#[cfg(test)]
mod registered_hex64_policy_tests {
    use super::{QUOTE_BYTES, valid_context_size};
    use crate::palw_tb1::exec_registration::{
        ExecRegistration, HEX64_PAID_CONTEXT_DOMAIN, HEX64_TICKET_QUALIFIED_DOMAIN, MOE2_QUOTE_DOMAIN, QF1_PRIVATE_PAID_CONTEXT_DOMAIN, registration_key,
    };

    fn fixture_closure() -> super::Tb1MiningClosure {
        use super::*;
        use crate::palw_tb1::freeze::Tb1MiningRound;
        Tb1MiningClosure {
            round: Tb1MiningRound {
                chain_id: [0; 64], roster_root: [0; 64], role_epoch: 1, logical_round: 1,
                purpose: Tb1MiningPurpose::Exec, schedule_id: [0; 64], close_blue_score: 12,
                release_from_daa: 10, deadline_exclusive_daa: 15,
            },
            qual_root: [0; 64], consumer_set_root: [0; 64], policy_root: [0; 64],
        }
    }

    #[test]
    fn court_close_reopens_the_exact_variable_context_without_widening_fixed_contracts() {
        use super::*;
        use crate::palw_gc2::{court_v3::TAG, registration::{RegistrationTerms, wrap}};
        let closure = fixture_closure();
        let h = Hash64::from_u64_word;
        let mut base = crate::palw_tb1::exec_registration::HEX64_DEFERRED_AWARD_DOMAIN.to_vec();
        base.resize(DEFERRED_AWARD_CONTEXT_BYTES, 0);
        let terms = RegistrationTerms {
            version: 1, protocol_profile: h(1), original_contract: RegistrationTerms::original_contract(h(1), &base),
            model_descriptor: h(2), rule: h(3), decoder: h(4), runtime_semantics: h(5),
            input_generator: h(6), prompt: h(7), resource_envelope: h(8), expiry_policy: h(9),
        };
        let gc2 = wrap(&base, terms).unwrap();
        let mut context = [TAG.as_slice(), &(gc2.len() as u32).to_le_bytes(), &gc2].concat();
        let body_offset = context.len();
        // Framing only. No signed approval, profile or source is authorized by this fixture.
        context.resize(usize::from(u16::MAX), 7);
        let quote = |ctx: &[u8], consent| ExecCloseCarrier::encoded_context_len(&closure, [(ctx, consent)].into_iter());
        let size = quote(&context, true).unwrap();
        assert_eq!(quote(&gc2, true), ExecCloseCarrier::encoded_len(&closure, [(gc2.len(), true)].into_iter()));
        assert!(ExecCloseCarrier::encoded_len(&closure, [(context.len(), true)].into_iter()).is_err());
        assert!(quote(&context, false).is_err());
        assert!(quote(&context[..body_offset], true).is_err());
        let short = crate::palw_tb1::exec_registration::HEX64_DEFERRED_AWARD_DOMAIN;
        let inner = wrap(short, RegistrationTerms {
            original_contract: RegistrationTerms::original_contract(h(1), short), ..terms
        }).unwrap();
        let broken = [TAG.as_slice(), &(inner.len() as u32).to_le_bytes(), &inner, &[1]].concat();
        assert!(quote(&broken, true).is_err());
        assert!(quote(&context[TAG.len()..], true).is_err());
        let signature = MLDSA87Signature::new([0; OWNER_SIGNATURE_BYTES]);
        let row = SignedExecRegistration {
            context: &context, owner_signature: &signature, slot: 1, funding_ref: [1; 64], quote_consent: Some(&signature),
        };
        let bytes = ExecCloseCarrier::encode(&closure, h(1), h(2), &[row], 1, size).unwrap();
        assert_eq!(bytes.len(), size);
        assert!(ExecCloseCarrier::decode(&bytes, 1, size - 1).is_err());
        assert_eq!(ExecCloseCarrier::decode(&bytes, 1, size).unwrap().records[0].context, context.as_slice());
        assert_eq!(ExecCloseCarrier::shared_slot_count(&bytes), Ok(1));
        assert!(ExecCloseCarrier::read_slot(&bytes, 2).is_err());
        let (_, restored) = ExecCloseCarrier::read_slot(&bytes, 1).unwrap();
        assert_eq!(restored.context, context.as_slice());
        assert!(restored.quote_consent.is_some());
        // Random padding is an opaque context to the archive. It is not a valid signed Court registration.
        assert!(ExecCloseCarrier::authorization_count(&bytes, 2).is_err());
        assert!(ExecCloseCarrier::authorization_count(&bytes, 1).is_err());
        assert!(ExecCloseCarrier::authorization_count(&bytes[..size - 1], 2).is_err());
        assert!(ExecCloseCarrier::read_slot(&bytes[..size - 1], 1).is_err());
        let mut damaged = bytes;
        let offset = size - FUNDER_SIGNATURE_BYTES - 1 - OWNER_SIGNATURE_BYTES - context.len();
        damaged[offset] ^= 1;
        assert!(ExecCloseCarrier::decode(&damaged, 1, size).is_err());
        assert!(ExecCloseCarrier::read_slot(&damaged, 1).is_err());
        context.push(0);
        assert!(quote(&context, true).is_err());
    }

    #[test]
    fn close_preflight_counts_each_owner_and_only_present_quote_consents() {
        use super::*;
        let signature = MLDSA87Signature::new([0; OWNER_SIGNATURE_BYTES]);
        let rows = [None, Some(&signature)].map(|quote_consent| SignedExecRegistration {
            context: &[1], owner_signature: &signature, slot: u64::from(quote_consent.is_some()),
            funding_ref: [0; 64], quote_consent,
        });
        let mut bytes = ExecCloseCarrier::encode(&fixture_closure(), Hash64::from_u64_word(1),
            Hash64::from_u64_word(2), &rows, 2, 100_000).unwrap();
        assert_eq!(ExecCloseCarrier::authorization_count(&bytes, 3).unwrap(), 3);
        assert!(ExecCloseCarrier::authorization_count(&bytes, 2).is_err());
        let mut slots = Vec::new();
        ExecCloseCarrier::visit_authorization_slots(&bytes, |registration, slot| {
            slots.push((registration, slot));
            Ok(())
        }).unwrap();
        let registration = Hash64::from_bytes(registration_key(&[1]));
        assert_eq!(slots, [(registration, 0), (registration, 1)]);
        bytes.push(0);
        assert!(ExecCloseCarrier::visit_authorization_slots(&bytes, |_, _| Ok(())).is_err());
        assert!(ExecCloseCarrier::authorization_count(&bytes, 3).is_err());
    }

    #[test]
    fn template_counts_only_slots_requesting_shared_turns() {
        use super::*;
        let closure = fixture_closure();
        let mut shared = crate::palw_tb1::exec_registration::HEX64_DEFERRED_AWARD_DOMAIN.to_vec();
        shared.resize(DEFERRED_AWARD_CONTEXT_BYTES, 0);
        let signature = MLDSA87Signature::new([0; OWNER_SIGNATURE_BYTES]);
        let contexts: [&[u8]; 3] = [&[1], &shared, &shared];
        let rows: Vec<_> = contexts.iter().enumerate().map(|(slot, context)| SignedExecRegistration {
            context: *context, owner_signature: &signature, slot: slot as u64,
            funding_ref: [0; 64], quote_consent: Some(&signature),
        }).collect();
        for (n, expected) in [(0, 0), (1, 0), (2, 1), (3, 2)] {
            let preparation = Hash64::from_u64_word(1);
            let qualified = Hash64::from_u64_word(2);
            let mut bound = closure;
            let mut payload = ExecCloseCarrier::encode_signed_batch(&mut bound, preparation, qualified, &rows[..n], 3, 100_000)
                .unwrap();
            let allocations = rows[..n].iter().map(|row| (row.slot, (registration_key(row.context), row.funding_ref))).collect();
            let expected_root = input_set_root(preparation, qualified.as_bytes(), &allocations).unwrap();
            assert_eq!(bound.consumer_set_root, expected_root);
            assert_eq!(ExecCloseCarrier::decode(&payload, 3, 100_000).unwrap().closure.consumer_set_root, expected_root);
            assert_eq!(payload, ExecCloseCarrier::encode(&bound, preparation, qualified, &rows[..n], 3, 100_000).unwrap());
            assert_eq!(ExecCloseCarrier::shared_slot_count(&payload), Ok(expected));
            let state = crate::palw_state_v2::PalwChainStateV2::genesis();
            let params = crate::config::params::palw_t12_shipped_params();
            let detail = ExecCloseCarrier::shared_court_refusal(&payload, &state, &params, 12, 10, 4, 10, 1).unwrap();
            assert_eq!(detail, (expected > 1).then_some(SharedCourtRefusal {
                requested: expected, remaining: 1, reason: "no remaining independent Court marker turn",
            }));
            assert_eq!(ExecCloseCarrier::template_phases_fit(&payload, &state, &params, 12, 10, 4, 10, 1).unwrap(), detail.is_none());
            payload.push(0);
            assert!(ExecCloseCarrier::shared_slot_count(&payload).is_err());
        }
        let preparation = Hash64::from_u64_word(1);
        let qualified = Hash64::from_u64_word(2);
        let mut single_closure = closure;
        let one = ExecCloseCarrier::encode_signed_batch(&mut single_closure, preparation, qualified, &rows[1..2], 3, 100_000)
            .unwrap();
        let one_payload = one.as_slice();
        let one = ExecCloseCarrier::decode(one_payload, 3, 100_000).unwrap();
        let mut batch_closure = closure;
        let batch = ExecCloseCarrier::encode_signed_batch(&mut batch_closure, preparation, qualified, &rows, 3, 100_000)
            .unwrap();
        let batch = ExecCloseCarrier::decode(&batch, 3, 100_000).unwrap();
        assert_ne!(batch.closure.consumer_set_root, one.closure.consumer_set_root);
        assert!(batch.contains_signed_slot(&one, 1));
        assert!(!batch.contains_signed_slot(&one, 2));

        let mut changed_policy = closure;
        changed_policy.policy_root[0] = 1;
        let wrong_scope = ExecCloseCarrier::encode(&changed_policy, preparation, qualified, &rows, 3, 100_000).unwrap();
        assert!(!ExecCloseCarrier::decode(&wrong_scope, 3, 100_000).unwrap().contains_signed_slot(&one, 1));

        let separate = ExecCloseCarrier::encode(&closure, preparation, qualified, &rows[..1], 3, 100_000).unwrap();
        let separate = ExecCloseCarrier::decode(&separate, 3, 100_000).unwrap();
        let two = ExecCloseCarrier::merge_signed_registrations(&[ExecCloseCarrier::decode(one_payload, 3, 100_000).unwrap(), separate], 3, 100_000).unwrap();
        let sorted = ExecCloseCarrier::decode(&two, 3, 100_000).unwrap();
        assert_eq!(sorted.registration_count(), 2);
        assert!(batch.contains_signed_slot(&sorted, 0));
        assert!(batch.contains_signed_slot(&sorted, 1));

        // Slots 1 and 2 in this synthetic calendar fixture deliberately
        // carry the same context. They cannot form a paid shared close.
        let mut repeated = closure;
        let repeated = ExecCloseCarrier::encode_signed_batch(&mut repeated, preparation, qualified, &rows[2..], 3, 100_000).unwrap();
        let duplicated = [
            ExecCloseCarrier::decode(one_payload, 3, 100_000).unwrap(),
            ExecCloseCarrier::decode(&repeated, 3, 100_000).unwrap(),
        ];
        assert_eq!(ExecCloseCarrier::merge_signed_registrations(&duplicated, 3, 100_000),
            Err(ExecCloseCarrierError::Registration(ExecRegistrationError::Duplicate)));

        let non_single = ExecCloseCarrier::decode(&two, 3, 100_000).unwrap();
        assert!(ExecCloseCarrier::merge_signed_registrations(&[non_single], 3, 100_000).is_err());


        let mut rows = rows;
        let other_signature = MLDSA87Signature::new([1; OWNER_SIGNATURE_BYTES]);
        rows[1].owner_signature = &other_signature;
        let wrong_row = ExecCloseCarrier::encode(&closure, preparation, qualified, &rows, 3, 100_000).unwrap();
        assert!(!ExecCloseCarrier::decode(&wrong_row, 3, 100_000).unwrap().contains_signed_slot(&one, 1));
        rows[1].slot = rows[0].slot;
        let mut unbound = closure;
        assert_eq!(
            ExecCloseCarrier::encode_signed_batch(&mut unbound, Hash64::default(), Hash64::default(), &rows, 3, 100_000),
            Err(ExecCloseCarrierError::SlotOrder),
        );
        assert_eq!(unbound.consumer_set_root, closure.consumer_set_root);
    }

    #[test]
    fn post_final_profile_binds_both_network_ids_and_starts_only_at_its_cut() {
        use crate::{config::params::palw_t12_shipped_params, palw_tb1::exec_registration::PostFinalPolicy};
        let mut params = palw_t12_shipped_params();
        assert!(params.palw_post_final_policy_at(u64::MAX).is_none());
        let baseline = (params.consensus_params_id(), params.consensus_schedule_id());
        let policy = PostFinalPolicy { deferred_award: None, from_daa: 10, notice_width_daa: 2,
            miner_liability_sompi: 5, panel_liability_sompi: 4, max_reward_sompi: 1 };
        params.palw_post_final_policy = Some(policy);
        assert!(params.palw_post_final_policy_at(9).is_none());
        assert_eq!(params.palw_post_final_policy_at(10), Some(policy));
        let enabled = (params.consensus_params_id(), params.consensus_schedule_id());
        assert_ne!(enabled.0, baseline.0);
        assert_ne!(enabled.1, baseline.1);
        params.palw_post_final_policy = Some(PostFinalPolicy { max_reward_sompi: 2, ..policy });
        assert_ne!(params.consensus_params_id(), enabled.0);
        assert_ne!(params.consensus_schedule_id(), enabled.1);
    }

    #[test]
    fn local_contract_is_part_of_registration_key_and_requires_exact_encoding() {
        use crate::palw_tb1::{exec_registration::{HEX64_COURT_CONTEXT_DOMAIN, LOCAL_EVIDENCE_TAG},
            winner_clock::Policy, winner_capacity::LocalEvidencePolicy};
        let mut old = HEX64_COURT_CONTEXT_DOMAIN.to_vec();
        old.resize(old.len() + 15 * 64 + 2592 + 32, 0);
        let mut target = [0; 33];
        target[32] = 1;
        old.extend(target);
        for n in [1u32, 259, 130, 2] { old.extend(n.to_be_bytes()); }
        for n in [1u64, 1, 2] { old.extend(n.to_be_bytes()); }
        let clock = Policy { from_daa: 1, notice: 1, hard: 6, material: 6, liability: 6,
            data: 1, reexecution: 1, filing: 1, adjudication: 1, inclusion: 1, daa_per_service_unit: 1,
            replay_units_per_daa: 1, network_stock_bytes: 1_000_000, evidence_bytes: 1, source_body_bytes: 1, max_position_tiles: 1 };
        old.extend(borsh::to_vec(&clock).unwrap());
        let at = old.len();
        old.extend(MOE2_QUOTE_DOMAIN);
        old.resize(old.len() + QUOTE_BYTES, 0);
        let policy = LocalEvidencePolicy { from_daa: 1, concurrent_cases: 2, openings_per_case: 859, parameter_pieces_per_case: 16, parallel_openings: 4 };
        let mut new = old.clone();
        new.splice(at..at, LOCAL_EVIDENCE_TAG.iter().copied().chain(borsh::to_vec(&policy).unwrap()));
        assert!(valid_context_size(&new));
        assert_ne!(registration_key(&old), registration_key(&new));
        assert!(ExecRegistration::decode(&old, registration_key(&old)).unwrap().local_evidence_policy.is_none());
        assert_eq!(ExecRegistration::decode(&new, registration_key(&new)).unwrap().local_evidence_policy, Some(policy));
        use super::super::{exec_registration::SPLIT_FILING_TAG, winner_capacity::SplitFilingPolicy};
        let after_local = at + LOCAL_EVIDENCE_TAG.len() + borsh::object_length(&policy).unwrap();
        let split = SplitFilingPolicy { from_daa: 1, cases_per_claim: 2, witness_bytes: 200_000,
            chunk_bytes: 16_384, min_fee_per_part: 1 };
        let mut with_split = new.clone();
        with_split.splice(after_local..after_local, SPLIT_FILING_TAG.iter().copied().chain(borsh::to_vec(&split).unwrap()));
        assert!(valid_context_size(&with_split));
        assert_ne!(registration_key(&new), registration_key(&with_split));
        let parsed = ExecRegistration::decode(&with_split, registration_key(&with_split)).unwrap();
        assert_eq!(parsed.split_filing_policy, Some(split));
        assert!(ExecRegistration::decode(&new, registration_key(&new)).unwrap().split_filing_policy.is_none());
        use super::super::exec_registration::{HEX64_POST_FINAL_DOMAIN, PostFinalTerms};
        let terms = PostFinalTerms { last_final_daa: 1, notice_width_daa: 10,
            miner_liability_sompi: 20, panel_liability_sompi: 15 };
        let mut post = HEX64_POST_FINAL_DOMAIN.to_vec();
        let quote_start = with_split.len() - QUOTE_BYTES - MOE2_QUOTE_DOMAIN.len();
        post.extend_from_slice(&with_split[HEX64_COURT_CONTEXT_DOMAIN.len()..quote_start]);
        post.extend(borsh::to_vec(&terms).unwrap());
        post.extend_from_slice(MOE2_QUOTE_DOMAIN);
        let mut quote = parsed.quote.unwrap();
        quote.deadline = 16;
        post.extend(borsh::to_vec(&quote).unwrap());
        assert!(valid_context_size(&post));
        let decoded = ExecRegistration::decode(&post, registration_key(&post)).unwrap();
        assert_eq!(decoded.post_final, Some(terms));
        assert!(!decoded.accepts_mining_policy(true, None, None));
        assert_ne!(decoded.key, parsed.key);
        assert_eq!(terms.notice_until(2), None);
        assert!(!terms.fits(1, 2, 15, clock));
        assert!(!PostFinalTerms { notice_width_daa: u64::MAX, ..terms }.fits(1, 2, 16, clock));
        // Both sides derive the same Final cutoff and liabilities from the profile at close.
        let adopted = super::super::exec_registration::PostFinalPolicy {
            deferred_award: None, from_daa: 1, notice_width_daa: 10, miner_liability_sompi: 20, panel_liability_sompi: 15, max_reward_sompi: 5,
        };
        let reserved = Policy { notice: 14, hard: 19, material: 19, liability: 19, ..clock };
        let signed = adopted.terms(1, reserved, 5).unwrap();
        assert_eq!(signed.last_final_daa, 5);
        let mut active = post.clone();
        let clock_start = at - super::super::winner_clock::POLICY_BYTES;
        active[clock_start-8..clock_start].copy_from_slice(&100u64.to_be_bytes());
        active[clock_start..at].copy_from_slice(&borsh::to_vec(&reserved).unwrap());
        active[quote_start..quote_start+PostFinalTerms::WIRE_BYTES].copy_from_slice(&borsh::to_vec(&signed).unwrap());
        quote.deadline = 100;
        quote.limits.max_reward = 5;
        let quote_offset = active.len() - QUOTE_BYTES;
        active[quote_offset..].copy_from_slice(&borsh::to_vec(&quote).unwrap());
        let registered = ExecRegistration::decode(&active, registration_key(&active)).unwrap();
        assert!(registered.accepts_mining_policy(true, Some(adopted), None));
        use super::super::exec_registration::{DeferredAwardTerms, HEX64_DEFERRED_AWARD_DOMAIN};
        let digest = crate::Hash64::from_u64_word(99);
        let award = DeferredAwardTerms::from_policy(digest, signed, quote.deadline, 30).unwrap();
        assert_eq!(award.last_award_at(signed, 3), Some(13));
        assert_eq!(award.last_award_at(signed, signed.last_final_daa + 1), None);
        let mut deferred = active.clone();
        deferred[..HEX64_DEFERRED_AWARD_DOMAIN.len()].copy_from_slice(HEX64_DEFERRED_AWARD_DOMAIN);
        let before_quote = quote_start + PostFinalTerms::WIRE_BYTES;
        deferred.splice(before_quote..before_quote, award.wire_bytes());
        assert!(valid_context_size(&deferred));
        let decoded = ExecRegistration::decode(&deferred, registration_key(&deferred)).unwrap();
        assert_eq!(decoded.deferred_award, Some(award));
        assert_ne!(decoded.key, registered.key);
        assert!(!decoded.accepts_mining_policy(true, Some(adopted), None));
        assert!(decoded.accepts_mining_policy(true, Some(adopted), Some(award)));
        assert!(!registered.accepts_mining_policy(true, Some(adopted), Some(award)));
        deferred[before_quote + 71] ^= 1;
        assert!(ExecRegistration::decode(&deferred, registration_key(&deferred)).is_err());
        for policy in [
            super::super::exec_registration::PostFinalPolicy { miner_liability_sompi: 21, ..adopted },
            super::super::exec_registration::PostFinalPolicy { max_reward_sompi: 4, ..adopted },
            super::super::exec_registration::PostFinalPolicy { from_daa: 2, ..adopted },
        ] {
            assert!(!registered.accepts_mining_policy(true, Some(policy), None));
        }
        assert!(!parsed.accepts_mining_policy(true, Some(adopted), None));
        assert!(!registered.accepts_mining_policy(true, None, None));
        post[..HEX64_COURT_CONTEXT_DOMAIN.len()].copy_from_slice(HEX64_COURT_CONTEXT_DOMAIN);
        assert!(!valid_context_size(&post));
        assert!(ExecRegistration::decode(&post, registration_key(&post)).is_err());
        with_split.remove(after_local);
        assert!(ExecRegistration::decode(&with_split, registration_key(&with_split)).is_err());
        new[at] ^= 1;
        assert!(ExecRegistration::decode(&new, registration_key(&new)).is_err());
    }

    fn quoted_context(domain: &[u8]) -> Vec<u8> {
        let mut context = domain.to_vec();
        context.resize(context.len() + 15 * 64 + 2592 + 32, 0);
        let mut target = [0u8; 33];
        target[32] = 1;
        context.extend(target);
        for n in [1u32, crate::palw_qf1::VOCAB, crate::palw_qf1::CONTEXT, 1] {
            context.extend(n.to_be_bytes());
        }
        for n in [1u64, 1, 2] {
            context.extend(n.to_be_bytes());
        }
        context.extend_from_slice(MOE2_QUOTE_DOMAIN);
        context.resize(context.len() + QUOTE_BYTES, 0);
        context
    }

    #[test]
    fn ballot_intent_close_requires_exact_context_and_authorized_genesis() {
        use super::*;
        use crate::{
            config::params::{ForkActivation, palw_t12_shipped_params},
            palw_g14_gates_v1::{palw_private_mad2_exec_intent_genesis, palw_private_mad2_generation_genesis},
            palw_tb1::{
                bootstrap::Tb1BootstrapPlan,
                exec_registration::{ExecRegistrationProfile, QF1_BALLOT_CONTEXT_DOMAIN},
                freeze::Tb1MiningRound,
            },
        };

        let context = quoted_context(QF1_BALLOT_CONTEXT_DOMAIN);
        assert_eq!(context.len(), BALLOT_CONTEXT_BYTES);
        assert!(context.len() > LEGACY_CONTEXT_LIMIT);
        assert!(valid_close_context_size(&context));
        assert!(!valid_context_size(&context));
        assert!(!valid_close_context_size(&context[..context.len() - 1]));
        let mut wrong_domain = context.clone();
        wrong_domain[0] ^= 1;
        assert!(!valid_close_context_size(&wrong_domain));

        let mut wrapped = crate::palw_gc2::registration::CONTEXT_DOMAIN.to_vec();
        wrapped.extend_from_slice(&(context.len() as u32).to_le_bytes());
        wrapped.extend_from_slice(&context);
        wrapped.resize(wrapped.len() + crate::palw_gc2::registration::RegistrationTerms::WIRE_BYTES, 0);
        assert!(!valid_close_context_size(&wrapped));

        let closure = Tb1MiningClosure {
            round: Tb1MiningRound {
                chain_id: [0; 64], roster_root: [0; 64], role_epoch: 1, logical_round: 1,
                purpose: Tb1MiningPurpose::Exec, schedule_id: [0; 64], close_blue_score: 12,
                release_from_daa: 10, deadline_exclusive_daa: 15,
            },
            qual_root: [0; 64], consumer_set_root: [0; 64], policy_root: [0; 64],
        };
        let signature = MLDSA87Signature::new([0; OWNER_SIGNATURE_BYTES]);
        let ballot = SignedExecRegistration {
            context: &context, owner_signature: &signature, slot: 0,
            funding_ref: [0; 64], quote_consent: Some(&signature),
        };
        let hex64 = quoted_context(HEX64_PAID_CONTEXT_DOMAIN);
        let ordinary_paid = SignedExecRegistration {
            context: &hex64, owner_signature: &signature, slot: 1,
            funding_ref: [0; 64], quote_consent: Some(&signature),
        };
        let prepare = Hash64::default();
        let qualified = Hash64::default();
        let encode = |rows: &[SignedExecRegistration<'_>]| ExecCloseCarrier::encode(&closure, prepare, qualified, rows, 2, 100_000);
        let no_consent = SignedExecRegistration { quote_consent: None, ..ballot };
        assert_eq!(encode(&[no_consent]), Err(ExecCloseCarrierError::Limit));
        let rows = [ballot, ordinary_paid];
        let bytes = encode(&rows[..1]).unwrap();
        let mixed_bytes = encode(&rows).unwrap();
        let decoded = ExecCloseCarrier::decode(&bytes, 2, 100_000).unwrap();
        let mixed = ExecCloseCarrier::decode(&mixed_bytes, 2, 100_000).unwrap();
        assert!(matches!(
            decoded.proposed_registration(0).unwrap().1.profile, ExecRegistrationProfile::Qf1BallotIntent { .. }
        ));

        let mut public = palw_t12_shipped_params();
        public.palw_current_protocol_v1 = Some(ForkActivation::new(20));
        public.palw_model_market = Some(ForkActivation::new(1));
        public.palw_model_tier_v1 = Some(crate::palw_model_tier_v1::PalwModelTierFenceV1::at(ForkActivation::new(1)));
        assert!(!decoded.supports_contexts_at(&public, 20));
        let base = public.genesis.clone();
        let plan = Tb1BootstrapPlan {
            isolation: Hash64::from_u64_word(3),
            holder_keys: [[0; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN]; 4],
            exchange_blue: 1, complaint_blue: 3, reveal_blue: 4, consistent_blue: 6, ready_blue: 9,
            rounds: [[12, 10, 15], [20, 21, 30]],
        };
        let panel = Hash64::from_u64_word(4);
        let mut private = public;
        private.genesis = palw_private_mad2_generation_genesis(&base, &plan, panel).unwrap();
        assert!(private.private_mad2_generations());
        assert!(!decoded.supports_contexts_at(&private, 20));
        private.genesis = palw_private_mad2_exec_intent_genesis(&base, &plan, panel).unwrap();
        assert!(private.private_mad2_exec_intent());
        assert!(decoded.supports_contexts_at(&private, 12));
        assert!(!mixed.supports_contexts_at(&private, 12));
        assert!(mixed.supports_contexts_at(&private, 20));
    }

    #[test]
    fn signed_registration_distinguishes_policy_at_identical_target() {
        let mut keys = Vec::new();
        for (domain, early_check) in [(HEX64_PAID_CONTEXT_DOMAIN, false), (HEX64_TICKET_QUALIFIED_DOMAIN, true), (QF1_PRIVATE_PAID_CONTEXT_DOMAIN, false)] {
            let context = quoted_context(domain);
            assert!(valid_context_size(&context));
            let key = registration_key(&context);
            let row = ExecRegistration::decode(&context, key).unwrap();
            assert_eq!(row.ticket_qualified_panel, early_check);
            assert!(row.accepts_mining_policy(early_check, None, None));
            assert!(!row.accepts_mining_policy(!early_check, None, None));
            assert!(row.ticket_qualifies(&[0; 32]).unwrap());
            assert!(!row.ticket_qualifies(row.target[1..].try_into().unwrap()).unwrap());
            assert!(!row.ticket_qualifies(&[255; 32]).unwrap());
            keys.push(key);
        }
        assert_ne!(keys[0], keys[1]);
    }
}
