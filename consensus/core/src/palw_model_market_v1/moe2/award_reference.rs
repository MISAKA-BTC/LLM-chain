//! A private MOE2 award's lookup keys in its own block body. The carrier
//! points to the winning right and reservation that the block owner must
//! authenticate from branch state before settlement.
use super::settlement::Moe2ExecSlot;
use crate::{
    Hash64,
    palw_bond_budget_v1::{PalwBudgetClaimRowV1, PalwBudgetOriginV1, PalwBudgetVectorV1},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::exec_close_carrier::{ExecCloseCarrier, valid_context_size},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

const TAG: &[u8; 8] = b"MOE2REF1";
const CONTEXT_TAG: &[u8; 8] = b"MOE2REF2";
pub(crate) const LENGTH: usize = 8 + 64 + 32 + 64 + 8 + 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct Moe2AwardReference {
    pub claim: Hash64,
    pub attempt: [u8; 32],
    pub close: Hash64,
    pub slot: u64,
    pub reservation: Hash64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moe2AwardReferenceError {
    Missing,
    Multiple,
    Encoding,
    Context,
}

impl Moe2AwardReferenceError {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Missing => "missing private MOE2 award reference in the candidate",
            Self::Multiple => "multiple private MOE2 award references in the candidate",
            Self::Encoding => "invalid private MOE2 award reference encoding",
            Self::Context => "private MOE2 award context does not open its EXEC reservation",
        }
    }
}

impl Moe2AwardReference {
    pub const ENCODED_LEN: usize = LENGTH;

    pub fn for_slot(claim: Hash64, attempt: [u8; 32], slot: &Moe2ExecSlot) -> Self {
        Self { claim, attempt, close: slot.close, slot: slot.slot, reservation: slot.reservation_key() }
    }

    /// Check every lookup key against the authenticated Original and slot.
    pub fn check_execution_slot(&self, claim: Hash64, attempt: [u8; 32], slot: &Moe2ExecSlot) -> Result<(), &'static str> {
        if *self != Self::for_slot(claim, attempt, slot) {
            return Err("private MOE2 award differs from its candidate reference");
        }
        Ok(())
    }

    /// Check the selected parent's replay indexes before loading archived
    /// evidence. The numerical key is checked once the EXEC input is resolved.
    pub fn check_parent_unspent(&self, parent: &PalwChainStateV2) -> Result<(), &'static str> {
        if parent.private_moe2_exec_settlement(&self.claim).is_some() || parent.moe3_award_receipt(self.claim).is_some() {
            return Err("private MOE2 claim has already settled on this branch");
        }
        let consumed = match parent.gc2_final_attempt_for(*self).map_err(|_| "invalid GC2 Original source")? {
            Some(attempt) => parent.gc2_consumed_attempt_work(attempt).map_err(|_| "invalid GC2 consumed attempt")?.is_some(),
            None => parent.private_moe2_attempt_work(&self.attempt).is_some() || parent.moe3_attempt_consumed(&self.attempt),
        };
        if consumed {
            return Err("private MOE2 attempt has already settled on this branch");
        }
        Ok(())
    }

    /// Resolve the reference against the selected parent's committed reservation.
    /// The reservation admits no claim or winner; Gate C remains a separate read.
    pub fn check_parent_reservation(&self, parent: &PalwChainStateV2, daa: u64) -> Result<(), &'static str> {
        self.parent_reservation(parent, daa).map(|_| ())
    }

    pub(crate) fn parent_reservation<'s>(
        &self,
        parent: &'s PalwChainStateV2,
        daa: u64,
    ) -> Result<&'s PalwBudgetClaimRowV1, &'static str> {
        self.reservation_status(parent, daa).map_err(|(_, reason)| reason)
    }

    pub(crate) fn reservation_status<'s>(
        &self,
        parent: &'s PalwChainStateV2,
        daa: u64,
    ) -> Result<&'s PalwBudgetClaimRowV1, (std::io::ErrorKind, &'static str)> {
        use std::io::ErrorKind::*;
        if parent.moe3_consumed_slot(self.reservation).map_err(|_| (InvalidData, "invalid MOE3 EXEC slot receipt"))?.is_some() {
            return Err((AlreadyExists, "signed EXEC slot was consumed by a MOE3 award"));
        }
        if parent.qf1_expired_award(self.claim).is_some()
            || parent.qf1_deferred_award_window(self.claim).is_some_and(|(_, expires_at)| daa >= expires_at)
        {
            return Err((TimedOut, "signed EXEC right expired without a MOE3 award"));
        }
        let row = parent
            .bond_budget()
            .and_then(|budget| budget.claim_row(&self.reservation))
            .ok_or((NotFound, "private MOE2 reservation is absent from the selected parent"))?;
        let (expires_at, close, slot, fast_offer) = match row.origin {
            PalwBudgetOriginV1::Moe2ExecBound { expires_at, close, slot } => (expires_at, close, slot, None),
            PalwBudgetOriginV1::FastExecBound { expires_at, close, slot, offer, offer_accepted_daa, source_anchor } => {
                let accepted = parent
                    .fast_cycle_offer(offer)
                    .map_err(|_| (InvalidData, "invalid original Fast Job"))?
                    .ok_or((NotFound, "original Fast Job unavailable"))?;
                if accepted.accepted.daa_score != offer_accepted_daa
                    || row.accepted_daa != offer_accepted_daa
                    || accepted.offer.source_anchor != source_anchor
                    || accepted.offer.review.is_none()
                    || accepted.offer.version != 2
                    || accepted.phase
                        != (crate::palw_state_v2::fast_jobs::JobPhaseV1::ExecBound { close, slot, reservation: self.reservation })
                {
                    return Err((InvalidData, "Fast EXEC lost original signed offer reservation"));
                }
                let native = parent
                    .fast_exec_close(close)
                    .map_err(|_| (InvalidData, "invalid native EXEC close"))?
                    .ok_or((NotFound, "native EXEC close unavailable"))?;
                let entry = usize::try_from(slot)
                    .ok()
                    .and_then(|n| native.close.rows.get(n))
                    .filter(|e| e.offer == offer)
                    .ok_or((InvalidData, "Fast EXEC slot changes original offer"))?;
                let parsed = crate::palw_tb1::exec_registration::ExecRegistration::inspect_context(&entry.context)
                    .map_err(|_| (InvalidData, "invalid retained native registration"))?;
                let quote = parsed.quote.ok_or((InvalidData, "native registration lost original quote"))?;
                let exact = Moe2ExecSlot { registration: parsed.key, slot, close, close_daa: native.accepted.daa_score, quote };
                let mut projected = crate::palw_fast_final600::offer::StaticJobV1::from_registration(
                    &parsed,
                    accepted.offer.job.post_final,
                    accepted.offer.job.earliest_open_daa,
                    accepted.offer.job.latest_open_daa,
                )
                .map_err(|_| (InvalidData, "native registration leaves original offer envelope"))?;
                projected.economics = accepted.offer.job.economics;
                if projected != accepted.offer.job
                    || exact.reservation_key() != self.reservation
                    || !exact.matches_budget_origin(row.origin).map_err(|_| (InvalidData, "invalid native reservation origin"))?
                    || !exact.matches_budget_acceptance(row).map_err(|_| (InvalidData, "invalid native offer budget clock"))?
                {
                    return Err((InvalidData, "Fast EXEC reservation differs from actual close and original offer"));
                }
                (expires_at, close, slot, Some(offer))
            }
            _ => return Err((InvalidInput, "private MOE2 reservation has no bound EXEC close and slot")),
        };
        if (close, slot) != (self.close, self.slot) {
            return Err((InvalidInput, "private MOE2 reservation names a different EXEC close or slot"));
        }
        if daa < row.accepted_daa {
            return Err((WouldBlock, "private MOE2 reservation has not opened"));
        }
        if daa >= expires_at {
            return Err((TimedOut, "private MOE2 reservation expired"));
        }
        if row.consumed != PalwBudgetVectorV1::ZERO {
            return Err((AlreadyExists, "private MOE2 reservation already consumed"));
        }
        if !row.open || !row.live || row.reserved.claims != 1 {
            return Err((InvalidInput, "private MOE2 reservation is no longer available at this DAA"));
        }
        if let Some(offer) = fast_offer {
            parent
                .check_fast_job_court_owner(offer, self.reservation, self.claim)
                .map_err(|_| (InvalidInput, "native Court capacity is not owned by this Job or Claim"))?;
        } else {
            parent.check_winner_court_owner(expires_at - 1, self.reservation, self.claim).map_err(|reason| (InvalidInput, reason))?;
        }
        Ok(row)
    }

    pub fn encode(&self) -> [u8; LENGTH] {
        let mut out = [0; LENGTH];
        out[..8].copy_from_slice(TAG);
        out[8..72].copy_from_slice(self.claim.as_byte_slice());
        out[72..104].copy_from_slice(&self.attempt);
        out[104..168].copy_from_slice(self.close.as_byte_slice());
        out[168..176].copy_from_slice(&self.slot.to_be_bytes());
        out[176..].copy_from_slice(self.reservation.as_byte_slice());
        out
    }

    pub fn decode(payload: &[u8]) -> Result<Self, Moe2AwardReferenceError> {
        if payload.len() != LENGTH || !payload.starts_with(TAG) {
            return Err(Moe2AwardReferenceError::Encoding);
        }
        Ok(Self::read_fields(payload))
    }

    fn read_fields(payload: &[u8]) -> Self {
        Self {
            claim: Hash64::from_bytes(payload[8..72].try_into().unwrap()),
            attempt: payload[72..104].try_into().unwrap(),
            close: Hash64::from_bytes(payload[104..168].try_into().unwrap()),
            slot: u64::from_be_bytes(payload[168..176].try_into().unwrap()),
            reservation: Hash64::from_bytes(payload[176..LENGTH].try_into().unwrap()),
        }
    }

    /// The original registration context can come with the candidate when
    /// the close's body is no longer available. V1 keeps its archive lookup.
    pub fn encode_with_registration(&self, context: &[u8]) -> Result<Vec<u8>, Moe2AwardReferenceError> {
        if !valid_context_size(context) {
            return Err(Moe2AwardReferenceError::Encoding);
        }
        let mut payload = self.encode().to_vec();
        payload[..CONTEXT_TAG.len()].copy_from_slice(CONTEXT_TAG);
        payload.extend_from_slice(context);
        Ok(payload)
    }

    pub fn is_carrier(tx: &Transaction) -> bool {
        tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && (tx.payload.starts_with(TAG) || tx.payload.starts_with(CONTEXT_TAG))
    }

    /// Use the candidate's transactions, in isolation from mergeset carriers.
    pub fn from_transactions<'a>(txs: impl IntoIterator<Item = &'a Transaction>) -> Result<Self, Moe2AwardReferenceError> {
        Ok(Moe2AwardSource::from_transactions(txs)?.reference)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moe2AwardSource<'a> {
    pub reference: Moe2AwardReference,
    context: Option<&'a [u8]>,
}

impl<'a> Moe2AwardSource<'a> {
    pub fn archived(reference: Moe2AwardReference) -> Self {
        Self { reference, context: None }
    }

    pub fn from_transactions(txs: impl IntoIterator<Item = &'a Transaction>) -> Result<Self, Moe2AwardReferenceError> {
        Self::from_transactions_with_carrier(txs).map(|(source, _)| source)
    }

    pub fn from_transactions_with_carrier(
        txs: impl IntoIterator<Item = &'a Transaction>,
    ) -> Result<(Self, &'a Transaction), Moe2AwardReferenceError> {
        use Moe2AwardReferenceError::*;
        let mut candidates = txs.into_iter().filter(|tx| {
            tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && (tx.payload.starts_with(TAG) || tx.payload.starts_with(CONTEXT_TAG))
        });
        let carrier = candidates.next().ok_or(Missing)?;
        let payload = &carrier.payload;
        if candidates.next().is_some() {
            return Err(Multiple);
        }
        if payload.starts_with(TAG) {
            return Ok((Self::archived(Moe2AwardReference::decode(payload)?), carrier));
        }
        let context = payload.get(LENGTH..).filter(|bytes| valid_context_size(bytes)).ok_or(Encoding)?;
        Ok((Self { reference: Moe2AwardReference::read_fields(payload), context: Some(context) }, carrier))
    }

    /// The supplied registration preimage, absent for an archived reference.
    pub fn registration_context(&self) -> Option<&'a [u8]> {
        self.context
    }

    /// Caller first checks the reservation in the selected parent. An invalid
    /// supplied preimage is refused without retrying through the close archive.
    pub fn open_registration(&self, close_daa: u64) -> Result<Option<(Hash64, Moe2ExecSlot)>, Moe2AwardReferenceError> {
        let r = self.reference;
        self.context
            .map(|context| {
                ExecCloseCarrier::open_reserved_context(r.close, close_daa, r.slot, r.reservation, context)
                    .map_err(|_| Moe2AwardReferenceError::Context)
            })
            .transpose()
    }
}
