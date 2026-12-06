//! Input evidence carried by an ordinary lifecycle transaction in an isolated
//! EXEC close block. The transaction does not change the lifecycle state. Its
//! evidence is consumed only with the close's freeze marker and checked rules.
use super::{
    exec_registration::{ExecInputSetBinding, ExecRegistration, ExecRegistrationError, SignedExecRegistration, registration_key},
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

const HEX64_CONTEXT_BYTES: usize = PAID_CONTEXT_BYTES - super::exec_registration::QF1_PRIVATE_PAID_CONTEXT_DOMAIN.len()
    + super::exec_registration::HEX64_PAID_CONTEXT_DOMAIN.len();

const TIMED_CONTEXT_BYTES: usize = HEX64_CONTEXT_BYTES + super::winner_clock::POLICY_BYTES;

const LOCAL_CONTEXT_BYTES: usize = TIMED_CONTEXT_BYTES + super::exec_registration::LOCAL_EVIDENCE_TAG.len() + 24;

const SPLIT_CONTEXT_BYTES: usize = LOCAL_CONTEXT_BYTES + super::exec_registration::SPLIT_FILING_TAG.len() + super::winner_capacity::SplitFilingPolicy::WIRE_BYTES;

const POST_FINAL_CONTEXT_BYTES: usize = SPLIT_CONTEXT_BYTES + super::exec_registration::PostFinalTerms::WIRE_BYTES;

const DEFERRED_AWARD_CONTEXT_BYTES: usize = POST_FINAL_CONTEXT_BYTES + super::exec_registration::DeferredAwardTerms::WIRE_BYTES;

pub(crate) fn valid_context_size(context: &[u8]) -> bool {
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

struct Record<'a> {
    slot: u64,
    funding_ref: [u8; 64],
    context: &'a [u8],
    owner_signature: MLDSA87Signature,
    quote_consent: Option<MLDSA87Signature>,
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

fn carrier_payload(txs: &[Transaction]) -> Result<&[u8], ExecCloseCarrierError> {
    use ExecCloseCarrierError::*;
    let mut found =
        txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG));
    let payload = &found.next().ok_or(Missing)?.payload;
    if found.next().is_some() {
        return Err(Multiple);
    }
    Ok(payload)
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
        if len == 0 || len > PAID_CONTEXT_BYTES.max(DEFERRED_AWARD_CONTEXT_BYTES) {
            return Err(Limit);
        }
        let (context, tail) = bytes.split_at_checked(len).ok_or(Encoding)?;
        if !valid_context_size(context) {
            return Err(Limit);
        }
        *bytes = tail;
        let owner_signature = take_ref(bytes)?;
        let quote_consent = match take::<1>(bytes)? {
            [0] if len <= LEGACY_CONTEXT_LIMIT => None,
            [1] => Some(take_ref(bytes)?),
            _ => return Err(Encoding),
        };
        Ok(Self { slot, funding_ref, context, owner_signature, quote_consent })
    }
}

impl<'a> ExecCloseCarrier<'a> {
    pub(super) fn requires_paid_context_support(&self) -> bool {
        self.records.iter().any(|r| r.context.len() > LEGACY_CONTEXT_LIMIT)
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

    fn header_from_block(block: &'a Block, max_bytes: usize) -> Result<Self, ExecCloseCarrierError> {
        let payload = carrier_payload(&block.transactions)?;
        if payload.len() > max_bytes {
            return Err(ExecCloseCarrierError::Limit);
        }
        Ok(Self::read_prefix(payload, usize::from(u16::MAX))?.0)
    }

    /// Locate the single carrier in a body already checked against its header.
    /// Looking at the coinbase alone cannot authenticate the allocation set.
    pub fn from_block(block: &'a Block, max_records: usize, max_bytes: usize) -> Result<Self, ExecCloseCarrierError> {
        Self::decode(carrier_payload(&block.transactions)?, max_records, max_bytes)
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
        let (carrier, row) = Self::read_slot(payload, wanted_slot)?;
        let registration = Self::decode_slot(&carrier, &row)?;
        if row.quote_consent.is_none() || row.funding_ref != Moe2ExecSlot::consent_ref(registration.key, row.slot) {
            return Err(ExecCloseCarrierError::Registration(ExecRegistrationError::FundingReference));
        }
        Self::bind_reserved_registration(close.hash, close.daa_score, row.slot, reservation, registration)
    }

    /// Read the registration from the exact close already authenticated by
    /// the selected branch, including closes that made no mining reservation.
    pub fn read_accepted_registration(
        block: &'a Block,
        receipt: &super::moe2_exec_close::Moe2ExecCloseReceipt,
        slot: u64,
    ) -> Result<(&'a [u8], ExecRegistration<'a>, [u8; 64]), ExecCloseCarrierError> {
        let (carrier, row) = Self::read_slot(carrier_payload(&block.transactions)?, slot)?;
        if receipt.block != block.hash()
            || receipt.preparation != carrier.preparation
            || receipt.freeze_id != carrier.closure.commitment(receipt.selected_parent)
        {
            return Err(ExecCloseCarrierError::Freeze);
        }
        Ok((row.context, Self::decode_slot(&carrier, &row)?, row.funding_ref))
    }

    fn decode_slot(carrier: &Self, row: &RecordBytes<'a>) -> Result<ExecRegistration<'a>, ExecCloseCarrierError> {
        let registration =
            ExecRegistration::decode(row.context, registration_key(row.context)).map_err(ExecCloseCarrierError::Registration)?;
        if (registration.preparation, registration.qualified_rounds) != (carrier.preparation, carrier.qualified_rounds) {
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

    /// Exact carrier size from the verified batch, without copying signatures or job contexts.
    pub fn encoded_len(
        closure: &Tb1MiningClosure, rows: impl ExactSizeIterator<Item = (usize, bool)>,
    ) -> Result<usize, ExecCloseCarrierError> {
        use ExecCloseCarrierError::{Encoding, Limit};
        u16::try_from(rows.len()).map_err(|_| Limit)?;
        let header = EXEC_CLOSE_CARRIER_TAG.len() + borsh::object_length(closure).map_err(|_| Encoding)? + 64 + 64 + 2;
        rows.into_iter().try_fold(header, |size, (context, consent)| {
            if !(1..=LEGACY_CONTEXT_LIMIT).contains(&context) && !(matches!(context, PAID_CONTEXT_BYTES | HEX64_CONTEXT_BYTES | TIMED_CONTEXT_BYTES | LOCAL_CONTEXT_BYTES | SPLIT_CONTEXT_BYTES | POST_FINAL_CONTEXT_BYTES | DEFERRED_AWARD_CONTEXT_BYTES) && consent) {
                return Err(Limit);
            }
            let bytes = 8 + 64 + 2 + context + OWNER_SIGNATURE_BYTES + 1 + usize::from(consent) * FUNDER_SIGNATURE_BYTES;
            size.checked_add(bytes).ok_or(Limit)
        })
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
        if records.len() > max_records || records.iter().any(|row| !valid_context_size(row.context)) {
            return Err(Limit);
        }
        if closure.round.purpose != Tb1MiningPurpose::Exec {
            return Err(Encoding);
        }
        if records.windows(2).any(|pair| pair[0].slot >= pair[1].slot) {
            return Err(SlotOrder);
        }
        let len = Self::encoded_len(closure, records.iter().map(|row| (row.context.len(), row.quote_consent.is_some())))?;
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
            bytes.extend_from_slice(&(row.context.len() as u16).to_be_bytes());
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

    #[test]
    fn signed_registration_distinguishes_policy_at_identical_target() {
        let mut keys = Vec::new();
        for (domain, early_check) in [(HEX64_PAID_CONTEXT_DOMAIN, false), (HEX64_TICKET_QUALIFIED_DOMAIN, true), (QF1_PRIVATE_PAID_CONTEXT_DOMAIN, false)] {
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
            assert!(valid_context_size(&context));
            let key = registration_key(&context);
            let row = ExecRegistration::decode(&context, key).unwrap();
            assert_eq!(row.ticket_qualified_panel, early_check);
            assert!(row.accepts_mining_policy(early_check, None, None));
            assert!(!row.accepts_mining_policy(!early_check, None, None));
            assert!(row.ticket_qualifies(&[0; 32]).unwrap());
            assert!(!row.ticket_qualifies(target[1..].try_into().unwrap()).unwrap());
            assert!(!row.ticket_qualifies(&[255; 32]).unwrap());
            keys.push(key);
        }
        assert_ne!(keys[0], keys[1]);
    }
}
