//! Reserve a parent-scheduled draw as one system operation. Structural
//! reads here must never invoke bundle(), which itself checks signatures.
use super::*;
use kaspa_consensus_core::palw_positive_certification_v2::{
    undrawn_positive_certification_case_v2, undrawn_positive_certification_subjects_v2,
};
use misaka_palw_positive_contract::assignment::AssignmentId;

// The kernel and the due sweep share one parent archive. Open and
// both literal BindResult journals still run independent Full checks.
fn draw_usage(open: Usage, result: Usage) -> Option<Usage> {
    let pins = Scheme::MlDsa87.cost().times(2).ok()?;
    let used = add(Usage::default(), pins, open, 1)?;
    add(Usage::default(), used, result, 2)
}

fn draw_floor(events: u64) -> Option<u64> {
    events.checked_sub(1)?.checked_add(2 + 1 + 2)
}

impl VirtualStateProcessor {
    pub(in crate::pipeline::virtual_processor::processor::auth_limits) fn reserve_assignment_draws(
        &self,
        meter: &mut AuthBlock,
        state: &PalwChainStateV2,
        daa: u64,
        algo_id: u8,
    ) -> Result<(), RuleError> {
        let carrier = Carrier::Scheduled(algo_id);
        let limit = || carrier.refuse();
        let live = self
            .palw_positive_assignment_params_v2
            .as_ref()
            .and_then(|p| p.palw_positive_assignment_v2_at(daa))
            .map_or(0, |p| p.policy.live.global as usize);
        let mut trial = meter.clone();
        AuthBlock::visit_assignment_maturities_v2(
            state,
            daa,
            live,
            |why| if why.kind() == std::io::ErrorKind::InvalidData { limit() } else { unavailable() },
            |case, result, release, mature| {
                let usage = if mature {
                    use kaspa_consensus_core::{
                        palw_native_resource_v1::reserve_native_requests_v1,
                        palw_positive_funding_relay_v2::CaseRelayOpenReplayQuoteV2,
                    };
                    let _lease = reserve_native_requests_v1(CaseRelayOpenReplayQuoteV2::scratch_bytes())
                        .map_err(RuleError::LocalNativeCapacityUnavailable)?
                        .ok_or_else(unavailable)?;
                    let mut q = Quote {
                        processor: self,
                        state,
                        carrier,
                        daa,
                        direct: Usage::default(),
                        extra: Usage::default(),
                        strict_checks: 0,
                        append: None,
                    };
                    q.scheduled(case, result, release, &trial)?;
                    q.extra
                } else {
                    Scheme::MlDsa87.cost().times(case::scheduled_probes(release)).map_err(|_| limit())?
                };
                trial.reserve(usage, Declaration::default()).and_then(|e| e.finish()).map(drop).map_err(|_| limit())
            },
        )?;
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
            if history.next_ordinal > TX_MAX.checks {
                return Err(limit());
            }
            let (relay, work, limits) = original(self, state, &a)?;
            let open = archived_inputs(self, state, a.origin, work, limit)?;
            let result_inputs = archived_inputs(self, state, r.origin, work, limit)?;
            let used = draw_usage(open, result_inputs).ok_or_else(limit)?;
            // A is checked during the archive load. Drawing the roster
            // does not run the initial Case checker or reopen C's package.
            let mut usage = poster_reads(Usage::default(), used, live_poster_relay(state, &a, relay)?, 1).ok_or_else(limit)?;
            let mut full = |at| {
                let input = archived_inputs(self, state, at, work, limit)?;
                usage = add(Usage::default(), usage, input, 1).ok_or_else(limit)?;
                Ok(())
            };
            case::controls(state, id, a.origin, r.origin, history.next_ordinal, limit, |_, at| full(at))?;
            if events > 1 {
                let pin = kaspa_consensus_core::palw_positive_journal_chain_v2::CaseJournalPinV2 {
                    scope: r.result.scope,
                    case,
                    result,
                    head,
                };
                case::draw_inputs(self, pin, r.origin, limits.ok_or_else(unavailable)?, full)?;
            }
            trial.reserve(usage, Declaration::default()).and_then(|e| e.finish()).map_err(|_| limit())?;
        }
        *meter = trial;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scheduled_case_probes_share_block_space_and_mature_replay_exceeds_one_operation() {
        let ml = Scheme::MlDsa87.cost();
        let mut meter = AuthBlock::default();
        for release in [false, true, false] {
            meter.reserve(ml.times(case::scheduled_probes(release)).unwrap(), Declaration::default()).unwrap().finish().unwrap();
        }
        let prior = meter.used();
        assert_eq!(prior, ml.times(10).unwrap());
        // A larger witness, vote or script count cannot move work out of
        // one mature operation into a separate block-only reservation.
        let full = case::initial_usage(Usage::default(), false, ml, ml).unwrap();
        let events = add(Usage::default(), full, ml, 7).unwrap();
        assert!(add(Usage::default(), events, ml, case::scheduled_probes(false)).is_none());
        assert!(meter.reserve(ml.times(19).unwrap(), Declaration::default()).is_err());
        assert_eq!(meter.used(), prior);
    }

    #[test]
    fn scheduled_draw_charges_both_result_journals_on_each_walk() {
        let ml = Scheme::MlDsa87.cost();
        let base = draw_usage(ml, ml).unwrap();
        assert_eq!(base, ml.times(5).unwrap());
        let full = poster_reads(Usage::default(), base, true, 1).unwrap();
        assert_eq!(full, ml.times(7).unwrap());
        assert!(add(Usage::default(), full, ml, 11).is_some());
        assert!(add(Usage::default(), full, ml, 12).is_none());
        assert_eq!(draw_usage(ml, ml.times(7).unwrap()), Some(ml.times(17).unwrap()));
        assert!(draw_usage(ml, ml.times(8).unwrap()).is_none());
        let dual = kaspa_consensus_core::pq_accounts::auth_limits::dual();
        assert_eq!(draw_usage(ml, dual).unwrap().checks, 7);
        assert_eq!(draw_usage(dual, ml).unwrap().checks, 6);
        assert!(draw_usage(dual, dual.times(2).unwrap()).is_none());
        assert_eq!(draw_floor(1), Some(5));
        assert_eq!(draw_floor(14), Some(18));
        assert!(!ml.times(draw_floor(15).unwrap()).unwrap().fits(TX_MAX));
        assert_eq!(draw_floor(0), None);
        assert_eq!(draw_floor(u64::MAX), None);
    }
}
