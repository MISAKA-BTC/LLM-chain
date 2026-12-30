//! Reconcile the two persisted byte counters against selected native events.
//! A BindResult starts both at zero and Case payments leave them unchanged.
use super::different;
use crate::palw_positive_court_v2::coordinator::native_body::NativeBodySummaryV2;
use misaka_palw_positive_contract::{identity::SIGNATURE_BYTES, rows::AggregateUsage};
use std::io;

pub(super) struct Usage {
    transmitted: u64,
    retained: u64,
    record_room: u64,
}

impl Usage {
    pub(super) fn new(usage: &AggregateUsage, limit: u64) -> io::Result<Self> {
        Ok(Self {
            transmitted: usage.transmitted_bytes,
            retained: usage.retained_bytes,
            // AssignedSourceJournalReserveV2::protect includes all opened
            // records in the transport limit without persisting them twice.
            record_room: limit.checked_sub(usage.transmitted_bytes).ok_or_else(different)?,
        })
    }

    // Consume the existing bounded scan only after matching the original
    // event. Retransmissions without a journal entry incur no second charge.
    pub(super) fn observe(&mut self, body: NativeBodySummaryV2) -> io::Result<()> {
        let (wire, kept) = match body.kind {
            1 => {
                self.record_room = self.record_room.checked_sub(body.opaque_bytes).ok_or_else(different)?;
                return Ok(());
            }
            // exact_frame_rows_v2 charges the signed frame even when a
            // rejected attempt did not create a PacketReceipt.
            2 => (body.opaque_bytes.checked_add(SIGNATURE_BYTES as u64).ok_or_else(different)?, 0),
            // SourceEventCostV2 has zero outer carrier bytes for assignments.
            3 | 4 => (body.canonical_bytes, body.canonical_bytes),
            5..=7 => return Ok(()),
            _ => return Err(different()),
        };
        let transmitted = self.transmitted.checked_sub(wire).ok_or_else(different)?;
        self.retained = self.retained.checked_sub(kept).ok_or_else(different)?;
        self.transmitted = transmitted;
        Ok(())
    }

    pub(super) fn finish(&self) -> io::Result<()> {
        if self.transmitted != 0 || self.retained != 0 {
            return Err(different());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_court_v2::coordinator::native_body::{
        NativeBodyLimitsV2, PositiveNativeBodyV2, PositiveNativeOperationV2 as Op, scan_native_body_v2,
    };
    use misaka_palw_positive_contract::{
        identity::{CaseId, Digest, PlanId, PrincipalId, ResultId, WitnessId},
        messages::{SourceKind, SourceRequest},
        wire::{EvidenceFrame, EvidenceHeader},
    };

    #[test]
    fn retained_usage_reconciles_signed_frames_and_complete_source_bodies() {
        let id = Digest([1; 64]);
        let header = EvidenceHeader {
            case: CaseId(id),
            result: ResultId(id),
            witness: WitnessId(id),
            plan: PlanId(id),
            first_relation: 0,
            relation_count: 1,
            payload_bytes: 2,
        };
        let frame = EvidenceFrame::new(header, &[3, 4], 2048).unwrap();
        let encode = |operation| borsh::to_vec(&PositiveNativeBodyV2 { version: 2, revision: 1, operation }).unwrap();
        let raw = encode(Op::ExactFrame { frame: frame.encode(2048).unwrap(), panel_signature: [0; SIGNATURE_BYTES] });
        let request = SourceRequest {
            version: 2,
            revision: 1,
            case: header.case,
            contract: id,
            source: id,
            kind: SourceKind::Input,
            first: 0,
            end: 1,
        };
        let asked = encode(Op::SourceRequest { request, requester: PrincipalId(id), signature: [0; SIGNATURE_BYTES] });
        let answered = encode(Op::SourceResponse { case: header.case, request: request.id(), response: vec![1; 20] });
        let limits = NativeBodyLimitsV2 { max_body_bytes: 16384, max_opaque_bytes: 2048, max_exact_relations: 1, max_signatures: 1 };
        let events = [&asked, &raw, &answered].map(|bytes| scan_native_body_v2(bytes, limits).unwrap());
        let retained_bytes = (asked.len() + answered.len()) as u64;
        let saved =
            AggregateUsage { transmitted_bytes: retained_bytes + frame.signed_wire_bytes(), retained_bytes, ..Default::default() };
        let replay = |row: AggregateUsage| -> io::Result<()> {
            let mut usage = Usage::new(&row, u64::MAX)?;
            for body in events {
                usage.observe(body)?;
            }
            usage.finish()
        };
        replay(saved).unwrap();
        for n in [saved.transmitted_bytes - 1, saved.transmitted_bytes + 1] {
            assert!(replay(AggregateUsage { transmitted_bytes: n, ..saved }).is_err());
        }
        for n in [saved.retained_bytes - 1, saved.retained_bytes + 1] {
            assert!(replay(AggregateUsage { retained_bytes: n, ..saved }).is_err());
        }
    }

    #[test]
    fn retained_usage_preserves_record_room_across_charged_rejection_and_retry() {
        let opened = NativeBodySummaryV2 { kind: 1, opaque_bytes: 300, ..Default::default() };
        let rejected = NativeBodySummaryV2 { kind: 2, opaque_bytes: 400, ..Default::default() };
        let transmitted_bytes = 400 + SIGNATURE_BYTES as u64;
        let saved = AggregateUsage { transmitted_bytes, ..Default::default() };
        let mut usage = Usage::new(&saved, transmitted_bytes + 600).unwrap();
        usage.observe(opened).unwrap();
        assert!(usage.finish().is_err());
        usage.observe(rejected).unwrap();
        usage.observe(opened).unwrap();
        assert!(usage.observe(opened).is_err());
        for kind in 5..=7 {
            usage.observe(NativeBodySummaryV2 { kind, canonical_bytes: 300, ..Default::default() }).unwrap();
        }
        usage.finish().unwrap();
        assert!(Usage::new(&saved, transmitted_bytes - 1).is_err());
        let mut full = Usage::new(&AggregateUsage::default(), u64::MAX).unwrap();
        assert!(full.observe(NativeBodySummaryV2 { opaque_bytes: u64::MAX, ..rejected }).is_err());
    }
}
