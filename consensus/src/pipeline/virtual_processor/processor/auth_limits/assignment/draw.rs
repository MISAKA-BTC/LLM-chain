//! Reserve a parent-scheduled draw as one system operation. Structural
//! reads here must never invoke bundle(), which itself checks signatures.
use super::*;
use kaspa_consensus_core::palw_positive_certification_v2::{
    undrawn_positive_certification_case_v2, undrawn_positive_certification_subjects_v2,
};
use misaka_palw_positive_contract::assignment::AssignmentId;

// palw_candidate_v3 prepares the archive, then draw_due_positive_cases_v2
// may prepare it again. Each load checks the pin's miner and payer. The
// kernel tick independently reopens the same two in both process_... and
// decide_replayed_... . Each load runs Full on Open, the Case BindResult,
// AND the separate Assignment BindResult at that same accepted position.
fn draw_usage(open: Usage, result: Usage) -> Option<Usage> {
    let pins = Scheme::MlDsa87.cost().times(2 * 2 + 2 * 2).ok()?;
    let used = add(Usage::default(), pins, open, 2)?;
    add(Usage::default(), used, result, 4)
}

// Each walk authenticates the original bundle once and compares every
// prefix against it. Charge actual Full inputs for each retained event.
fn draw_floor(events: u64) -> Option<u64> {
    events.checked_sub(1)?.checked_mul(2)?.checked_add(8 + 2 * (1 + 2))
}

impl VirtualStateProcessor {
    pub(in crate::pipeline::virtual_processor::processor::auth_limits) fn reserve_assignment_draws(
        &self,
        meter: &mut AuthBlock,
        state: &PalwChainStateV2,
        daa: u64,
        algo_id: u8,
    ) -> Result<(), RuleError> {
        let limit =
            || RuleError::BadPalwCarriageAdmission { algo_id, reason: "Assignment system operation exceeds AUTH_LIMITS_V1".into() };
        let live = self
            .palw_positive_assignment_params_v2
            .as_ref()
            .and_then(|p| p.palw_positive_assignment_v2_at(daa))
            .map_or(0, |p| p.policy.live.global as usize);
        meter
            .reserve_assignment_maturities_v2(state, daa, live)
            .map_err(|why| if why.kind() == std::io::ErrorKind::InvalidData { limit() } else { unavailable() })?;
        let read = |key| PositiveRowsV2::new(state).read(key).map_err(|_| unavailable())?.map(|r| r.body).ok_or_else(unavailable);
        for subject in undrawn_positive_certification_subjects_v2(state, daa) {
            use kaspa_consensus_core::{
                palw_native_resource_v1::reserve_native_requests_v1, palw_positive_funding_relay_v2::CaseRelayOpenReplayQuoteV2,
            };
            let _lease = reserve_native_requests_v1(CaseRelayOpenReplayQuoteV2::scratch_bytes())
                .map_err(RuleError::LocalNativeCapacityUnavailable)?
                .ok_or_else(unavailable)?;
            let Some((case, result)) = undrawn_positive_certification_case_v2(state, subject).map_err(|_| unavailable())? else {
                continue;
            };
            let Row::JournalHead(head) = read(Key::JournalHead(case))? else { return Err(unavailable()) };
            let events = head.sequence;
            let floor = draw_floor(events).ok_or_else(limit)?;
            if !Scheme::MlDsa87.cost().times(floor).is_ok_and(|u| u.fits(TX_MAX)) {
                return Err(limit());
            }
            let Row::Result(r) = read(Key::Result(result))? else { return Err(unavailable()) };
            let id = AssignmentId(r.role_assignment.digest);
            let Row::Assignment(a) = read(Key::Assignment(id))? else { return Err(unavailable()) };
            let Row::AssignmentJournalHead(history) = read(Key::AssignmentJournalHead(id))? else { return Err(unavailable()) };
            if a.status != (AssignmentStatusV2::Consumed { case, result })
                || head.case != case
                || (events == 1 && head.history.origin != r.origin)
                || r.result.id() != result
                || history.next_ordinal < 2
            {
                return Err(unavailable());
            }
            if history.next_ordinal > TX_MAX.checks / 2 {
                return Err(limit());
            }
            let (relay, work, limits) = original(self, state, &a)?;
            let open = archived_inputs(self, state, a.origin, work, limit)?;
            let result_inputs = archived_inputs(self, state, r.origin, work, limit)?;
            let used = draw_usage(open, result_inputs).ok_or_else(limit)?;
            // A is checked during both archive loads. Drawing the roster
            // does not run the initial Case checker or reopen C's package.
            let mut usage = poster_reads(Usage::default(), used, live_poster_relay(state, &a, relay)?, 2).ok_or_else(limit)?;
            let mut full = |at| {
                let input = archived_inputs(self, state, at, work, limit)?;
                usage = add(Usage::default(), usage, input, 2).ok_or_else(limit)?;
                Ok(())
            };
            case::controls(state, id, r.origin, history.next_ordinal, limit, |_, at| full(at))?;
            if events > 1 {
                let pin = kaspa_consensus_core::palw_positive_journal_chain_v2::CaseJournalPinV2 {
                    scope: r.result.scope,
                    case,
                    result,
                    head,
                };
                case::draw_inputs(self, pin, r.origin, limits.ok_or_else(unavailable)?, full)?;
            }
            meter.reserve(usage, Declaration::default()).and_then(|e| e.finish()).map_err(|_| limit())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scheduled_draw_charges_both_result_journals_on_each_walk() {
        let ml = Scheme::MlDsa87.cost();
        let base = draw_usage(ml, ml).unwrap();
        assert_eq!(base, ml.times(14).unwrap());
        let full = poster_reads(Usage::default(), base, true, 2).unwrap();
        assert_eq!(full, ml.times(18).unwrap());
        assert!(add(Usage::default(), full, ml, 2).is_none());
        assert!(poster_reads(Usage::default(), draw_usage(ml, ml.times(2).unwrap()).unwrap(), true, 2).is_none());
        assert_eq!(draw_usage(ml, ml.times(2).unwrap()), Some(ml.times(18).unwrap()));
        assert!(draw_usage(ml, ml.times(3).unwrap()).is_none());
        // The second witness is SLH. Even two extra full-width reads
        // already exceed the byte allowance on the Open side.
        let dual = kaspa_consensus_core::pq_accounts::auth_limits::dual();
        assert!(draw_usage(ml, dual).is_none());
        assert!(draw_usage(dual, ml).is_none());
        assert_eq!(draw_floor(1), Some(14));
        assert_eq!(draw_floor(2), Some(16));
        assert_eq!(draw_floor(3), Some(18));
        assert!(!ml.times(draw_floor(4).unwrap()).unwrap().fits(TX_MAX));
        assert_eq!(draw_floor(0), None);
        assert_eq!(draw_floor(u64::MAX), None);
    }
}
