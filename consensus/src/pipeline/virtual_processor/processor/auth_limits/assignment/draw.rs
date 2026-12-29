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

// One later Case event needs its own Full and its prefix pin on each
// walk. Even one ML-only input on every original no longer fits. No
// implied permission to admit a longer archive if the table ever changes.
fn draw_floor(events: u64) -> Option<u64> {
    events.checked_sub(1)?.checked_mul(2 * (1 + 2))?.checked_add(8 + 2 * (1 + 2))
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
            if !Scheme::MlDsa87.cost().times(floor).is_ok_and(|u| u.fits(TX_MAX)) || events != 1 {
                return Err(limit());
            }
            let Row::Result(r) = read(Key::Result(result))? else { return Err(unavailable()) };
            let id = AssignmentId(r.role_assignment.digest);
            let Row::Assignment(a) = read(Key::Assignment(id))? else { return Err(unavailable()) };
            let Row::AssignmentJournalHead(history) = read(Key::AssignmentJournalHead(id))? else { return Err(unavailable()) };
            if a.status != (AssignmentStatusV2::Consumed { case, result })
                || head.history.origin != r.origin
                || r.result.id() != result
                || history.next_ordinal < 2
            {
                return Err(unavailable());
            }
            if history.next_ordinal > TX_MAX.checks / 2 {
                return Err(limit());
            }
            let (_, work) = original(self, state, &a)?;
            let open = archived_inputs(self, state, a.origin, work, limit)?;
            let result = archived_inputs(self, state, r.origin, work, limit)?;
            let mut usage = draw_usage(open, result).ok_or_else(limit)?;
            let mut bound = false;
            for ordinal in 1..history.next_ordinal {
                let Row::AssignmentJournalFrame(frame) = read(Key::AssignmentJournalFrame { assignment: id, ordinal })? else {
                    return Err(unavailable());
                };
                if frame.header.assignment != id || frame.header.ordinal != ordinal {
                    return Err(unavailable());
                }
                if frame.header.kind == Kind::BindResult {
                    if bound || frame.header.origin != r.origin {
                        return Err(unavailable());
                    }
                    bound = true;
                } else {
                    // Neither a retained Join nor metadata entails a new
                    // semantic signature check in this archive load.
                    if !matches!(frame.header.kind, Kind::JoinProver | Kind::MetadataReceipt) {
                        return Err(limit());
                    }
                    let input = archived_inputs(self, state, frame.header.origin, work, limit)?;
                    usage = add(Usage::default(), usage, input, 2).ok_or_else(limit)?;
                }
            }
            if !bound {
                return Err(unavailable());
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
        assert_eq!(draw_usage(ml, ml), Some(ml.times(14).unwrap()));
        assert_eq!(draw_usage(ml, ml.times(2).unwrap()), Some(ml.times(18).unwrap()));
        assert!(draw_usage(ml, ml.times(3).unwrap()).is_none());
        // The second witness is SLH. Even two extra full-width reads
        // already exceed the byte allowance on the Open side.
        let dual = kaspa_consensus_core::pq_accounts::auth_limits::dual();
        assert!(draw_usage(ml, dual).is_none());
        assert!(draw_usage(dual, ml).is_none());
        assert_eq!(draw_floor(1), Some(14));
        assert!(!ml.times(draw_floor(2).unwrap()).unwrap().fits(TX_MAX));
        assert_eq!(draw_floor(0), None);
        assert_eq!(draw_floor(u64::MAX), None);
    }
}
