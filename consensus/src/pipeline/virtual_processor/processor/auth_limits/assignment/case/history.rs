//! Price each retained carrier before any signature check. A Case's
//! aggregate usage does not count all requests or every retired attempt.
use super::*;
use kaspa_consensus_core::{
    palw_native_resource_v1::{positive_journal::POSITIVE_JOURNAL_DECODE_WORKSPACE_BYTES_V1, reserve_native_requests_v1},
    palw_positive_court_v2::coordinator::native_body::{
        MAX_BODY_BYTES_V2, MAX_EXACT_RELATIONS_V2, MAX_OPAQUE_BYTES_V2, MAX_SIGNATURES_V2, NativeBodyLimitsV2, scan_native_body_v2,
    },
    palw_positive_journal_chain_v2::{
        CaseJournalPinV2, CaseJournalVisitErrorV2, CheckedCaseJournalLinksV2, check_case_journal_links_v2,
    },
};
use misaka_palw_positive_contract::{identity::Digest, journal::CaseJournalEventKind};

// One private signature slot per retained opening. Every packet and
// request still authenticates on every mutable Court replay.
pub(super) fn event_checks(kind: u8, passes: u64) -> Option<u64> {
    match kind {
        1 => Some(1),
        2 | 3 => Some(passes),
        4..=7 => Some(0),
        _ => None,
    }
}

impl Quote<'_> {
    pub(super) fn frame_author(&self, raw: &[u8]) -> Result<PrincipalId, RuleError> {
        let mut bytes = raw.get(5..).ok_or_else(unavailable)?;
        let n = u32::deserialize(&mut bytes).map_err(|_| unavailable())? as usize;
        let frame = EvidenceFrame::decode(bytes.get(..n).ok_or_else(unavailable)?, MAX_OPAQUE_BYTES_V2).map_err(|_| unavailable())?;
        let id = frame.header().witness;
        let Row::Witness(w) = self.row(Key::Witness(id))? else { return Err(unavailable()) };
        if w.witness.id() != id {
            return Err(unavailable());
        }
        Ok(w.witness.author)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn history(
        &mut self,
        a: &AssignmentRow,
        pin: CaseJournalPinV2,
        bind: AcceptedOrigin,
        limits: CaseJournalChainLimitsV2,
        work: u64,
        joins: u64,
        relay: bool,
        passes: u64,
    ) -> Result<(), RuleError> {
        let processor = self.processor;
        let store = processor.palw_state_v2_store.read();
        visit_reserved(&*store, pin, bind, limits, |at, checks, actor, frame| {
            self.full(at, work, 1)?;
            let checks = match checks {
                Some(kind) => event_checks(kind, passes).ok_or_else(unavailable)?,
                None if !relay => 0,
                None => {
                    let Row::Funding(f) = self.row(Key::Funding(pin.case)).map_err(|_| unavailable())? else {
                        return Err(unavailable());
                    };
                    // Only the last, exhausting spend has no R2. A later
                    // zero balance cannot remove a prior pair from the quote.
                    successor_checks(f.current_outpoint.is_none(), f.last_settlement.map(|m| m.origin), at)
                        .checked_mul(passes)
                        .ok_or_else(|| self.refuse())?
                }
            };
            self.ml(checks)?;
            let actor = match frame {
                Some(raw) => Some(self.frame_author(raw).map_err(|_| unavailable())?),
                None => actor,
            };
            if let Some(actor) = actor {
                for _ in 0..passes {
                    self.prover(a, Some(actor), joins, relay, Some(at), frame.is_some())?;
                }
            }
            Ok(())
        })
    }
}

fn successor_checks(drained: bool, last: Option<AcceptedOrigin>, at: AcceptedOrigin) -> u64 {
    if drained && last == Some(at) { 0 } else { 2 }
}

pub(in super::super) fn draw_inputs(
    processor: &VirtualStateProcessor,
    pin: CaseJournalPinV2,
    bind: AcceptedOrigin,
    limits: CaseJournalChainLimitsV2,
    mut full: impl FnMut(AcceptedOrigin) -> Result<(), RuleError>,
) -> Result<(), RuleError> {
    // The draw opens both archives, but never starts the Court machine.
    let store = processor.palw_state_v2_store.read();
    visit_reserved(&*store, pin, bind, limits, |at, _, _, _| full(at))
}

fn visit_reserved(
    store: &impl kaspa_consensus_core::palw_positive_journal_chain_v2::CaseJournalSourceV2,
    pin: CaseJournalPinV2,
    bind: AcceptedOrigin,
    mut limits: CaseJournalChainLimitsV2,
    visit: impl FnMut(AcceptedOrigin, Option<u8>, Option<PrincipalId>, Option<&[u8]>) -> Result<(), RuleError>,
) -> Result<(), RuleError> {
    let index = pin.head.sequence.checked_mul(size_of::<Digest>() as u64).ok_or_else(unavailable)?;
    limits.max_index_bytes = limits.max_index_bytes.min(index);
    let scratch = index
        .checked_add(size_of::<CheckedCaseJournalLinksV2>() as u64)
        .and_then(|n| n.checked_add(POSITIVE_JOURNAL_DECODE_WORKSPACE_BYTES_V1 as u64))
        .ok_or_else(unavailable)?;
    let _scratch = reserve_native_requests_v1(scratch).map_err(RuleError::LocalNativeCapacityUnavailable)?.ok_or_else(unavailable)?;
    walk(store, pin, bind, limits, visit)
}

fn walk(
    store: &impl kaspa_consensus_core::palw_positive_journal_chain_v2::CaseJournalSourceV2,
    pin: CaseJournalPinV2,
    bind: AcceptedOrigin,
    limits: CaseJournalChainLimitsV2,
    mut visit: impl FnMut(AcceptedOrigin, Option<u8>, Option<PrincipalId>, Option<&[u8]>) -> Result<(), RuleError>,
) -> Result<(), RuleError> {
    let links = check_case_journal_links_v2(store, pin, limits).map_err(|_| unavailable())?;
    links
        .visit_forward(store, |record| {
            let h = record.header();
            if h.sequence == 1 {
                // Already charged in initial_usage, once per journal.
                return (h.origin == bind && h.kind == CaseJournalEventKind::NativeTransaction).then_some(()).ok_or_else(unavailable);
            }
            if h.kind == CaseJournalEventKind::NativeTransaction {
                // replay_case_source_payment reopens the pending successor pair.
                return visit(h.origin, None, None, None);
            }
            let raw = record.payload();
            let kind = scan_native_body_v2(
                raw,
                NativeBodyLimitsV2 {
                    max_body_bytes: MAX_BODY_BYTES_V2,
                    max_opaque_bytes: MAX_OPAQUE_BYTES_V2,
                    max_exact_relations: MAX_EXACT_RELATIONS_V2,
                    max_signatures: MAX_SIGNATURES_V2,
                },
            )
            .map_err(|_| unavailable())?
            .kind;
            let target = target(kind, raw.get(5..).ok_or_else(unavailable)?).ok_or_else(unavailable)?;
            if target.case != pin.case || target.result.is_some_and(|id| id != pin.result) {
                return Err(unavailable());
            }
            visit(h.origin, Some(kind), target.actor, (kind == 2).then_some(raw))
        })
        .map_err(|why| match why {
            CaseJournalVisitErrorV2::Chain(_) => unavailable(),
            CaseJournalVisitErrorV2::Visitor(e) => e,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_positive_journal_chain_v2::CaseJournalSourceV2;
    use misaka_palw_positive_contract::{
        identity::ChainScope,
        journal::{CaseJournalHeader, CaseJournalLimits, CaseJournalRecord, CaseJournalRecordView},
        rows::JournalHeadRow,
    };
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct History(BTreeMap<Digest, Vec<u8>>);
    impl CaseJournalSourceV2 for History {
        type Error = ();
        fn with_record<T>(&self, head: Digest, max: u64, f: impl FnOnce(&[u8]) -> T) -> Result<T, ()> {
            self.0.get(&head).filter(|raw| raw.len() as u64 <= max).map(|raw| f(raw)).ok_or(())
        }
    }

    #[test]
    fn source_reply_prices_every_request_and_full_input_against_the_same_selected_head() {
        let limits = CaseJournalChainLimitsV2 {
            record_limits: CaseJournalLimits {
                max_record_bytes: 8192,
                max_payload_bytes: 8192,
                max_aux_entries: 2,
                max_aux_preimage_bytes: 8192,
                max_total_preimage_bytes: 8192,
                max_logical_heap_bytes: 8192,
            },
            max_events: 4,
            max_total_record_bytes: 65536,
            max_hash_bytes: 131072,
            max_index_bytes: 256,
        };
        let digest = |v| Digest([v; 64]);
        let case = CaseId(digest(3));
        let result = ResultId(digest(4));
        let scope = ChainScope { network: digest(1), ruleset: digest(2), branch: digest(3) };
        let origin = |n: u8| AcceptedOrigin {
            accepting_block: NativeHash64([1; 64]),
            carrier_block: NativeHash64([2; 64]),
            carrier_transaction: NativeHash64([n; 64]),
            accepted_tx_ordinal: u32::from(n),
            event_ordinal: 0,
            accepted_daa: 12,
            accepted_blue_score: 9,
        };
        // Identity and shape only. This quote does not admit the synthetic
        // Bind or its requests and does not stand in for Full verification.
        assert_eq!(successor_checks(true, Some(origin(3)), origin(2)), 2);
        assert_eq!(successor_checks(true, Some(origin(3)), origin(3)), 0);
        assert_eq!(successor_checks(false, Some(origin(3)), origin(3)), 2);
        let mut store = History::default();
        let mut append = |n: u8, previous, kind, payload| {
            let header = CaseJournalHeader {
                version: 2,
                revision: 1,
                scope,
                case,
                result,
                sequence: u64::from(n),
                previous,
                origin: origin(n),
                kind,
            };
            let raw = CaseJournalRecord { header, payload, aux: Vec::new() }.encode(limits.record_limits).unwrap();
            let record = CaseJournalRecordView::decode(&raw, limits.record_limits).unwrap();
            let head = JournalHeadRow { case, head: record.head(), previous, history: record.history(), sequence: u64::from(n) };
            store.0.insert(head.head, raw);
            CaseJournalPinV2 { scope, case, result, head }
        };
        let bind = append(1, digest(0), CaseJournalEventKind::NativeTransaction, vec![9]);
        let mut request = vec![2, 0, 1, 0, 3, 2, 0, 1, 0];
        request.extend([3; 64]);
        request.extend([4; 128]);
        request.push(0);
        request.extend(0u64.to_le_bytes());
        request.extend(1u64.to_le_bytes());
        request.extend([5; 64]);
        request.extend([6; SIGNATURE_BYTES]);
        let one = append(2, bind.head.head, CaseJournalEventKind::NativeBody, request.clone());
        let two = append(3, one.head.head, CaseJournalEventKind::NativeBody, request);
        let mut response = vec![2, 0, 1, 0, 4];
        response.extend([3; 64]);
        response.extend([4; 64]);
        response.extend(1u32.to_le_bytes());
        response.push(8);
        let answered = append(3, one.head.head, CaseJournalEventKind::NativeBody, response);
        let ml = Scheme::MlDsa87.cost();
        let price = |db: &History, pin, inputs: u64, relay| {
            let base = initial_usage(ml, relay, ml, ml).unwrap();
            let mut usage = poster_reads(ml, base, relay, 1).unwrap();
            walk(db, pin, origin(1), limits, |at, checks, actor, frame| {
                let checks = event_checks(checks.unwrap(), CASE_PASSES).unwrap();
                assert!(frame.is_none());
                assert_eq!(actor, (checks == CASE_PASSES).then_some(PrincipalId(digest(5))));
                usage = add(ml, usage, ml, if at == origin(2) { inputs } else { 1 }).ok_or_else(unavailable)?;
                usage = add(ml, usage, ml, checks).ok_or_else(unavailable)?;
                Ok(())
            })?;
            Ok::<_, RuleError>(usage.add_checked(ml).unwrap())
        };
        assert_eq!(price(&store, one, 1, false).unwrap(), ml.times(13).unwrap());
        assert_eq!(price(&store, one, 1, true).unwrap(), ml.times(17).unwrap());
        assert_eq!(price(&store, one, 2, true).unwrap(), ml.times(18).unwrap());
        assert!(price(&store, one, 3, true).is_err());
        assert_eq!(price(&store, two, 1, false).unwrap(), ml.times(16).unwrap());
        assert!(price(&store, two, 1, true).is_err());
        assert_eq!(price(&store, answered, 1, false).unwrap(), ml.times(14).unwrap());
        assert_eq!(price(&store, answered, 1, true).unwrap(), ml.times(18).unwrap());
        // Include the separate fee input in both current Full checks.
        // Re-verify the literal request three times, comparing the role
        // with the exact signed Open at each historical prefix.
        let direct = ml.times(2).unwrap();
        let settlement = |pin, inputs| {
            let mut used = initial_usage(direct, false, ml, ml).unwrap();
            walk(&store, pin, origin(1), limits, |at, checks, actor, _| {
                let count = event_checks(checks.unwrap(), PAYMENT_PASSES).unwrap();
                assert_eq!(actor, (count == PAYMENT_PASSES).then_some(PrincipalId(digest(5))));
                used = add(direct, used, ml, if at == origin(2) { inputs } else { 1 }).ok_or_else(unavailable)?;
                used = add(direct, used, ml, count).ok_or_else(unavailable)?;
                Ok(())
            })?;
            Ok::<_, RuleError>(used.add_checked(direct).unwrap())
        };
        assert_eq!(settlement(answered, 1).unwrap(), ml.times(17).unwrap());
        assert_eq!(settlement(answered, 2).unwrap(), ml.times(18).unwrap());
        assert!(settlement(answered, 3).is_err());
        assert!(settlement(two, 1).is_err());
        let mut altered = one;
        altered.head.history.digest = digest(12);
        assert!(price(&store, altered, 1, true).is_err());
        assert!(walk(&store, one, origin(2), limits, |_, _, _, _| Ok(())).is_err());
        let saved = store.0.remove(&bind.head.head).unwrap();
        assert!(price(&store, one, 1, true).is_err());
        store.0.insert(bind.head.head, saved);
        assert_eq!(price(&store, one, 1, true).unwrap(), ml.times(17).unwrap());
    }
}
