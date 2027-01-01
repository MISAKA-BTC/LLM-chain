//! Reconcile the two persisted byte counters against selected native events.
//! A BindResult starts both at zero and Case payments leave them unchanged.
use super::{AcceptedMaterial, AcceptedOrigin, ProverLimits, different};
use crate::palw_positive_court_v2::coordinator::native_body::NativeBodySummaryV2;
use crate::palw_state_v2::positive_assignment_case::ProverUsage;
use misaka_palw_positive_contract::{identity::SIGNATURE_BYTES, rows::AggregateUsage};
use std::io;

// Independent of the global transport countdown. A new Join receives
// its own signed allowance only on its first opening. The original Case
// total still includes rejected packets, retired work and every retry.
pub(super) struct Submissions {
    active: Option<ProverUsage>,
    attempts: u32,
    record_size: u64,
    expected: u64,
}

fn signed(bytes: u64) -> io::Result<u64> {
    bytes.checked_add(SIGNATURE_BYTES as u64).ok_or_else(different)
}

impl Submissions {
    pub(super) fn new(usage: &AggregateUsage, decode: u32) -> io::Result<Self> {
        let attempts = usage.witness_attempts;
        let record_size = misaka_palw_positive_contract::record::wire_size(decode).map_err(|_| different())?;
        let frames = usage.transmitted_bytes.checked_sub(usage.retained_bytes).ok_or_else(different)?;
        let expected = record_size.checked_mul(u64::from(attempts)).and_then(|n| n.checked_add(frames)).ok_or_else(different)?;
        Ok(Self { active: None, attempts, record_size, expected })
    }

    pub(super) fn open(
        &mut self,
        terms: ProverLimits,
        admission: AcceptedMaterial,
        origin: AcceptedOrigin,
        bytes: u64,
        max_frame: u64,
    ) -> io::Result<()> {
        if bytes != self.record_size || terms.packet_limit(max_frame).is_none() {
            return Err(different());
        }
        self.active = Some(ProverUsage::open(self.active, terms, admission, origin, bytes).ok_or_else(different)?);
        Ok(())
    }

    pub(super) fn frame(&mut self, origin: AcceptedOrigin, bytes: u64) -> io::Result<()> {
        let previous = self.active.ok_or_else(different)?;
        self.active = Some(previous.submit(origin, signed(bytes)?).ok_or_else(different)?);
        Ok(())
    }

    pub(super) fn finish(&self) -> io::Result<()> {
        let actual = self.active.map_or(Some((0, 0)), ProverUsage::case_totals);
        if actual != Some((self.attempts, self.expected)) {
            return Err(different());
        }
        Ok(())
    }
}

pub(super) struct Usage {
    transmitted: u64,
    retained: u64,
    record_room: u64,
}

impl Usage {
    pub(super) fn new(usage: &AggregateUsage, transport: u64, prover: u64) -> io::Result<Self> {
        let (frames, limit) =
            crate::palw_positive_assignment_funds_v2::prover_submission_window_v2(usage, transport, prover).ok_or_else(different)?;
        Ok(Self {
            transmitted: usage.transmitted_bytes,
            retained: usage.retained_bytes,
            // AssignedSourceJournalReserveV2::protect includes all opened
            // records in the transport limit without persisting them twice.
            record_room: limit.checked_sub(frames).ok_or_else(different)?,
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
            2 => (signed(body.opaque_bytes)?, 0),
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

    use super::super::tests::event;

    #[test]
    fn retained_join_charges_late_rejections_and_retries_to_the_original_personal_budget() {
        let record = misaka_palw_positive_contract::record::wire_size(3).unwrap();
        let packet = signed(400).unwrap();
        let saved =
            AggregateUsage { witness_attempts: 3, transmitted_bytes: 2 * packet + 700, retained_bytes: 700, ..Default::default() };
        let old = ProverLimits { before_daa: 61, max_attempts: 1, max_submitted_bytes: record + packet };
        let new = ProverLimits { max_attempts: 2, max_submitted_bytes: 2 * record + packet, ..old };
        let replay = |first, successor| -> io::Result<()> {
            let mut meter = Submissions::new(&saved, 3)?;
            meter.open(first, event(1), event(2).origin, record, 400)?;
            // Join at 3 cannot change who pays for the rejected packet at 4.
            meter.frame(event(4).origin, 400)?;
            meter.open(successor, event(3), event(5).origin, record, 400)?;
            meter.frame(event(6).origin, 400)?;
            meter.open(successor, event(3), event(7).origin, record, 400)?;
            meter.finish()
        };
        replay(old, new).unwrap();
        // The aggregate never changes. Neither participant can borrow a
        // single byte or an additional opening from the other's allowance.
        assert!(replay(ProverLimits { max_submitted_bytes: old.max_submitted_bytes - 1, ..old }, new).is_err());
        assert!(replay(old, ProverLimits { max_submitted_bytes: new.max_submitted_bytes - 1, ..new }).is_err());
        assert!(replay(old, ProverLimits { max_attempts: 1, ..new }).is_err());
        assert!(replay(ProverLimits { before_daa: 60, ..old }, new).is_err());
    }

    #[test]
    fn retained_personal_cursor_requires_exact_original_bytes_and_drops_detached_attempts() {
        let record = misaka_palw_positive_contract::record::wire_size(5).unwrap();
        let packet = signed(300).unwrap();
        let terms = ProverLimits { before_daa: 61, max_attempts: 3, max_submitted_bytes: 3 * record + packet };
        let saved = AggregateUsage { witness_attempts: 1, transmitted_bytes: packet, ..Default::default() };
        let mut meter = Submissions::new(&saved, 5).unwrap();
        assert!(meter.frame(event(3).origin, 300).is_err());
        assert!(meter.open(terms, event(1), event(2).origin, record - 1, 300).is_err());
        assert!(meter.open(terms, event(1), event(2).origin, record, u64::MAX).is_err());
        meter.open(terms, event(1), event(2).origin, record, 300).unwrap();
        assert!(meter.finish().is_err());
        assert!(meter.frame(event(3).origin, u64::MAX).is_err());
        meter.frame(event(3).origin, 300).unwrap();
        meter.finish().unwrap();
        let changed = ProverLimits { max_attempts: 4, ..terms };
        assert!(meter.open(changed, event(1), event(4).origin, record, 300).is_err());
        meter.open(terms, event(1), event(4).origin, record, 300).unwrap();
        assert!(meter.finish().is_err());

        let mut detached = Submissions::new(&saved, 5).unwrap();
        detached.open(terms, event(1), event(2).origin, record, 300).unwrap();
        detached.frame(event(3).origin, 300).unwrap();
        detached.finish().unwrap();
        Submissions::new(&AggregateUsage::default(), 5).unwrap().finish().unwrap();
    }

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
            let mut usage = Usage::new(&row, u64::MAX, frame.signed_wire_bytes())?;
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
    fn restored_records_and_frames_share_only_their_own_prover_allowance() {
        let source = NativeBodySummaryV2 { kind: 4, canonical_bytes: 1000, ..Default::default() };
        let frame = NativeBodySummaryV2 { kind: 2, opaque_bytes: 120, ..Default::default() };
        let record = NativeBodySummaryV2 { kind: 1, opaque_bytes: 300, ..Default::default() };
        let signed = 120 + SIGNATURE_BYTES as u64;
        let saved = AggregateUsage { transmitted_bytes: 1000 + signed, retained_bytes: 1000, ..Default::default() };
        let replay = |transport, prover| -> io::Result<()> {
            let mut usage = Usage::new(&saved, transport, prover)?;
            for body in [source, record, frame] {
                usage.observe(body)?;
            }
            usage.finish()
        };
        assert!(replay(1300 + signed, 300 + signed).is_ok());
        assert!(replay(1299 + signed, u64::MAX).is_err());
        assert!(replay(u64::MAX, 299 + signed).is_err());
        assert!(Usage::new(&saved, u64::MAX, signed - 1).is_err());
        let invalid = AggregateUsage { transmitted_bytes: 999, ..saved };
        assert!(Usage::new(&invalid, u64::MAX, u64::MAX).is_err());
    }

    #[test]
    fn retained_usage_preserves_record_room_across_charged_rejection_and_retry() {
        let opened = NativeBodySummaryV2 { kind: 1, opaque_bytes: 300, ..Default::default() };
        let rejected = NativeBodySummaryV2 { kind: 2, opaque_bytes: 400, ..Default::default() };
        let transmitted_bytes = 400 + SIGNATURE_BYTES as u64;
        let saved = AggregateUsage { transmitted_bytes, ..Default::default() };
        let mut usage = Usage::new(&saved, transmitted_bytes + 600, u64::MAX).unwrap();
        usage.observe(opened).unwrap();
        assert!(usage.finish().is_err());
        usage.observe(rejected).unwrap();
        usage.observe(opened).unwrap();
        assert!(usage.observe(opened).is_err());
        for kind in 5..=7 {
            usage.observe(NativeBodySummaryV2 { kind, canonical_bytes: 300, ..Default::default() }).unwrap();
        }
        usage.finish().unwrap();
        assert!(Usage::new(&saved, transmitted_bytes - 1, u64::MAX).is_err());
        let mut full = Usage::new(&AggregateUsage::default(), u64::MAX, u64::MAX).unwrap();
        assert!(full.observe(NativeBodySummaryV2 { opaque_bytes: u64::MAX, ..rejected }).is_err());
    }
}
