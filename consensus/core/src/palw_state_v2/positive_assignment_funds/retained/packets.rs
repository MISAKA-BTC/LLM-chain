//! Cold comparison of the selected Case log with immutable packet receipts.
//! Recheck every signature using the key of the original attempt, including
//! charged rejections. Arithmetic and actual duties still require the native checker.
use super::*;
use misaka_palw_positive_contract::{
    identity::{SIGNATURE_BYTES, WitnessId},
    messages::{ClaimStatus, PanelWitnessCommit, WitnessStatus},
    rows::{CoverageRow, CoverageState, PacketReceiptRow},
    wire::EvidenceFrame,
};

// Reuse the selected row as a countdown of charged frames, including a
// final rejected submission. Neither the number nor the size of proofs
// causes an allocation. An attempt must reconcile before its successor.
struct Attempt {
    coverage: CoverageRow,
    witness: PanelWitnessCommit,
    key: [u8; PUBKEY_BYTES],
    submit_before: u64,
    next: u64,
    last: AcceptedOrigin,
    status: WitnessStatus,
}
impl Attempt {
    fn complete(&self) -> bool {
        let c = &self.coverage;
        self.next == c.next_relation
            && c.frame_bytes == 0
            && c.signatures == 0
            && c.last_event == self.last
            && (self.status == WitnessStatus::Checking) == (c.state == CoverageState::Checking)
    }
}

pub(super) struct Packets {
    active: Option<Attempt>,
    before: u64,
    closed: bool,
}

impl Packets {
    pub(super) fn new(before: u64) -> Self {
        Self { active: None, before, closed: false }
    }

    pub(super) fn open(
        &mut self,
        aux: &PositiveAuxRowsV2,
        (w, key, personal): (PanelWitnessCommit, [u8; PUBKEY_BYTES], u64),
        at: AcceptedOrigin,
        work: &mut u64,
    ) -> io::Result<()> {
        let submit_before = self.before.min(personal);
        if self.closed
            || at.accepted_daa >= submit_before
            || self.active.as_ref().is_some_and(|a| a.status != WitnessStatus::Rejected || !a.complete())
        {
            return Err(different());
        }
        *work = work.checked_sub(size_of::<PanelWitnessCommit>() as u64).ok_or_else(unavailable)?;
        let id = w.id();
        let coverage_key = (KERNEL_AUX_TABLE, NativeRowKey::Coverage(id).encode());
        let raw = aux.get(&coverage_key).ok_or_else(different)?;
        *work = work.checked_sub(raw.len() as u64).ok_or_else(unavailable)?;
        let NativeRowBody::Coverage(c) = NativeRowValue::decode(&coverage_key.1, raw).map_err(|_| different())?.body else {
            return Err(different());
        };
        if c.witness != id || (c.case, c.result, c.plan) != (w.case, w.result, w.plan) {
            return Err(different());
        }
        self.active =
            Some(Attempt { coverage: c, witness: w, key, submit_before, next: 0, last: at, status: WitnessStatus::Checking });
        Ok(())
    }

    pub(super) fn frame(
        &mut self,
        aux: &PositiveAuxRowsV2,
        at: AcceptedOrigin,
        body: &[u8],
        max: u64,
        work: &mut u64,
    ) -> io::Result<()> {
        let a = self.active.as_mut().ok_or_else(different)?;
        if self.closed || a.status != WitnessStatus::Checking || at.accepted_daa >= a.submit_before {
            return Err(different());
        }
        // The native body scanner has bounded the vector. Borrow exactly
        // that range without copying the opaque payload or its signature.
        *work = work.checked_sub(body.len() as u64).ok_or_else(unavailable)?;
        let raw = body.strip_prefix(&[2, 0, 1, 0, 2]).ok_or_else(different)?;
        let (size, rest) = raw.split_first_chunk::<4>().ok_or_else(different)?;
        let (bytes, signature) = rest.split_at_checked(u32::from_le_bytes(*size) as usize).ok_or_else(different)?;
        let frame = EvidenceFrame::decode(bytes, max).map_err(|_| different())?;
        let h = frame.header();
        let c = &mut a.coverage;
        if h.relation_count != 1
            || h.first_relation != a.next
            || a.next >= c.mandatory_relations
            || (h.witness, h.case, h.result, h.plan) != (c.witness, c.case, c.result, c.plan)
        {
            return Err(different());
        }
        let remaining = c.frame_bytes.checked_sub(frame.wire_bytes()).ok_or_else(different)?;
        let signatures = c.signatures.checked_sub(1).ok_or_else(different)?;
        // Only the old attempt's key can bind even a rejected frame. The
        // signed body has already been charged. Include the second digest,
        // the public key and the witness ID before the shared verifier runs.
        let extra = frame.wire_bytes().checked_add((PUBKEY_BYTES + size_of::<PanelWitnessCommit>()) as u64).ok_or_else(unavailable)?;
        *work = work.checked_sub(extra).ok_or_else(unavailable)?;
        let signed_limit = max.checked_add(SIGNATURE_BYTES as u64).ok_or_else(different)?;
        frame
            .authenticate(&a.witness, &a.key, signature.try_into().map_err(|_| different())?, signed_limit)
            .map_err(|_| different())?;
        let key = (KERNEL_AUX_TABLE, NativeRowKey::PacketReceipt { witness: c.witness, first_relation: a.next }.encode());
        if a.next < c.next_relation {
            let row = aux.get(&key).ok_or_else(different)?;
            *work = work.checked_sub(row.len() as u64).ok_or_else(unavailable)?;
            let expected = PacketReceiptRow {
                witness: c.witness,
                first_relation: a.next,
                frame: frame.id(),
                author: a.witness.author,
                signed_bytes: frame.signed_wire_bytes(),
                origin: at,
            };
            if NativeRowValue::decode(&key.1, row).map_err(|_| different())?.body != NativeRowBody::PacketReceipt(expected) {
                return Err(different());
            }
            a.next = a.next.checked_add(1).ok_or_else(different)?;
        } else {
            // Missing material is never evidence of rejection. The original
            // terminal Coverage must include exactly this last charged frame.
            if aux.contains_key(&key)
                || c.state != CoverageState::EndedUnverified
                || c.last_event != at
                || remaining != 0
                || signatures != 0
            {
                return Err(different());
            }
            a.status = WitnessStatus::Rejected;
        }
        c.frame_bytes = remaining;
        c.signatures = signatures;
        a.last = at;
        Ok(())
    }

    pub(super) fn terminal(&mut self, binding: &AssignmentUseRow, at: AcceptedOrigin, body: &[u8]) -> io::Result<()> {
        if self.closed {
            return Err(different());
        }
        if let Some(bytes) = body.strip_prefix(&[2, 0, 1, 0, 5]) {
            let a = self.active.as_mut().ok_or_else(different)?;
            let c = &a.coverage;
            if a.status != WitnessStatus::Checking
                || at.accepted_daa >= self.before
                || a.next != c.mandatory_relations
                || !matches!(c.state, CoverageState::Matched | CoverageState::Mismatched)
                || c.last_event != at
                || !crate::palw_positive_funding_relay_v2::canonical_equal(&(binding.case, binding.result, c.witness), bytes)
            {
                return Err(different());
            }
            self.closed = c.state == CoverageState::Matched;
            a.last = at;
            a.status = if self.closed { WitnessStatus::Complete } else { WitnessStatus::Rejected };
        } else {
            let bytes = body.strip_prefix(&[2, 0, 1, 0, 6]).ok_or_else(different)?;
            if at.accepted_daa < self.before
                || !crate::palw_positive_funding_relay_v2::canonical_equal(&(binding.case, binding.result), bytes)
            {
                return Err(different());
            }
            // Expiry may also follow a rejected attempt. In that case the
            // writer leaves the retired Coverage and its position untouched.
            if let Some(a) = self.active.as_mut().filter(|a| a.status == WitnessStatus::Checking) {
                if a.coverage.state != CoverageState::EndedUnverified || a.coverage.last_event != at {
                    return Err(different());
                }
                a.status = WitnessStatus::Incomplete;
                a.last = at;
            }
            self.closed = true;
        }
        self.finish()
    }

    pub(super) fn projection(&self) -> (ClaimStatus, WitnessStatus, Option<WitnessId>) {
        let witness = self.active.as_ref().map_or(WitnessStatus::Building, |a| a.status);
        if let Some(a) = self.active.as_ref().filter(|a| a.status == WitnessStatus::Complete) {
            (ClaimStatus::PositivePassed, witness, Some(a.coverage.witness))
        } else if self.closed {
            (ClaimStatus::EndedUnverified, witness, None)
        } else {
            (ClaimStatus::Pending, witness, None)
        }
    }

    pub(super) fn finish(&self) -> io::Result<()> {
        if self.active.as_ref().is_none_or(Attempt::complete) { Ok(()) } else { Err(different()) }
    }
}

#[cfg(test)]
mod tests;
