//! Poll outstanding EXEC closes by immutable cycle ID. The live VSS index
//! contains old and new committees, preparatory cycles and PANEL rounds.
//! Rotation can insert or remove rows on either side of the last inspected ID.
use super::*;
use kaspa_consensus_core::palw_fast_final600::cycle::CyclePlanV1;

// A joint Ready can precede every Job. Never spend the two program
// previews on future preparations when a frozen queue needs its close.
fn pending_close(version: u16, frozen: impl FnOnce() -> io::Result<bool>) -> io::Result<bool> {
    Ok(version != CyclePlanV1::INDEPENDENT || frozen()?)
}

// Match the native close's candidate-dependent refusals before building
// programs. A hold affects the entire frozen set. Do not reconstruct a
// smaller queue, and do not turn a bad receipt into a temporary hold.
fn queue_available(offers: &[Hash64], mut eligibility: impl FnMut(Hash64) -> io::Result<(bool, bool)>) -> io::Result<bool> {
    if offers.is_empty() {
        return Err(invalid("resident EXEC has an empty frozen queue"));
    }
    let mut available = true;
    for &id in offers {
        let (review_open, authorized) = eligibility(id)?;
        available &= review_open && authorized;
    }
    Ok(available)
}

// Bind the unsigned EXEC to the exact retained queue before any fee
// reservation. The current committee's open intake is irrelevant here.
pub(super) struct CloseScope {
    pub(super) lease: Hash64,
    pub(super) deadline: u64,
    round: Hash64,
    offers: Vec<Hash64>,
    slots: u64,
    bytes: u64,
}

impl CloseScope {
    pub(super) fn read(
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        subject: Hash64,
        params: &Params,
        native: &dyn ConsensusApi,
        close_daa: u64,
    ) -> io::Result<Option<Self>> {
        let Some(cycle) = state.fast_vss_cycle(subject)? else { return Ok(None) };
        if !cycle.plan.is_execution() || cycle.ready().is_none() || cycle.reclaimed_at.is_some()
            || state.fast_exec_close_for_cycle(subject)?.is_some() {
            return Ok(None);
        }
        let Some(queue) = state.fast_cycle_queue(cycle.plan.lease, cycle.plan.cycle_sequence)? else { return Ok(None) };
        let lease = state.fast_cycle_lease(cycle.plan.lease)?.ok_or_else(|| invalid("resident EXEC lost original lease"))?;
        // Price the same prospective inclusion as native EXEC, including
        // elapsed time at a quiet parent. Never use the worker's wall clock.
        state.selected_rate_clock_ms()?.ok_or(io::ErrorKind::WouldBlock)?;
        let clock = kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(params, native, state, &cycle.profile)?;
        if lease.closed() || close_daa >= lease.lease.original_service_until_exclusive_daa
            || clock.0 >= cycle.profile.cycle_start(cycle.plan.cycle_sequence).map_err(invalid)? {
            return Ok(None);
        }
        if cycle.plan.version == CyclePlanV1::INDEPENDENT {
            if !lease.lease.independent() || lease.profile != cycle.profile {
                return Err(invalid("resident EXEC lost its independent lease profile"));
            }
            if !queue_available(&queue.inner_offer_ids, |id| {
                use kaspa_consensus_core::palw_state_v2::fast_jobs::JobPhaseV1;
                let accepted = state.fast_cycle_offer(id)?.ok_or_else(|| invalid("resident EXEC lost a frozen offer"))?;
                let offer = &accepted.offer;
                if accepted.id() != id
                    || offer.lease != cycle.plan.lease
                    || offer.cycle_sequence != cycle.plan.cycle_sequence
                    || !matches!(accepted.phase, JobPhaseV1::Queued)
                {
                    return Err(invalid("resident EXEC changed its original queued offer"));
                }
                Ok((
                    lease.review_window_possible(offer, close_daa)?,
                    state.model_mining_authorized_at_cut(offer.job.class_id, close_daa, params.palw_current_protocol_cut()),
                ))
            })? {
                return Ok(None);
            }
        }
        Ok(Some(Self {
            lease: cycle.plan.lease,
            deadline: lease.lease.original_service_until_exclusive_daa,
            round: cycle.round_refs(state)?[0].id(),
            offers: queue.inner_offer_ids,
            slots: cycle.profile.max_jobs_per_cycle,
            bytes: cycle.profile.max_payload_bytes,
        }))
    }

    pub(super) fn check(&self, tip: Hash64, cycle: Hash64, payload: &[u8]) -> io::Result<()> {
        use kaspa_consensus_core::palw_state_v2::fast_jobs::execution::ExecCloseV2;
        let close = ExecCloseV2::decode(payload, self.slots, self.bytes)?;
        if close.parent != tip || close.cycle != cycle || close.round != self.round
            || !close.rows.iter().map(|row| row.offer).eq(self.offers.iter().copied()) {
            return Err(invalid("resident EXEC changed its parent, cycle, round or frozen Job set"));
        }
        Ok(())
    }
}

fn select<T>(
    cycles: &[Hash64],
    after: Option<Hash64>,
    mut preview: impl FnMut(Hash64) -> io::Result<Option<T>>,
    replay_ready: impl Fn(&T) -> io::Result<bool>,
    current: impl Fn() -> io::Result<()>,
) -> io::Result<(Option<Hash64>, Option<T>)> {
    if cycles.len() > 256 || cycles.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(invalid("invalid resident EXEC cycle inventory"));
    }
    let start = after.map_or(0, |id| cycles.partition_point(|key| *key <= id));
    let mut last = None;
    let mut unavailable = None;
    for &cycle in cycles[start..].iter().chain(&cycles[..start]).take(2) {
        current()?;
        last = Some(cycle);
        let Some(plan) = final_preview(preview(cycle), &mut unavailable, &current)? else { continue };
        // A missing send journal is not a missing source block. Propagate it.
        if replay_ready(&plan)? {
            current()?;
            return Ok((last, Some(plan)));
        }
    }
    current()?;
    if let Some(error) = unavailable {
        kaspa_core::debug!("[palw-tb1-holder] EXEC preview deferred: {error}");
    }
    Ok((last, None))
}

impl Worker {
    pub(super) fn next_execution(
        &mut self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
        available: &impl Fn(TransactionOutpoint, Option<&Transaction>, bool) -> bool,
    ) -> io::Result<Option<Plan>> {
        let generation = native.palw_producer_read_generation_v1();
        let current = || original_turn::current_view(native, tip, epoch, generation);
        let mut page = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if page.is_some() || state.last_point().is_none_or(|point| point.block != tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let mut ids = Vec::new();
            let elapsed = state.selected_rate_clock_ms()?;
            for row in state.fast_vss_active()? {
                if !row.plan.is_execution()
                    || row.ready().is_none()
                    || (self.successors.is_none() && !self.settings.leases.contains(&row.plan.lease))
                {
                    continue;
                }
                // Cheap scheduling filter only. The queue, original lease,
                // actual inclusion clock and prior close are re-read by preview.
                let now = row
                    .profile
                    .origin_ms
                    .checked_add(elapsed.ok_or(io::ErrorKind::WouldBlock)?)
                    .ok_or_else(|| invalid("resident EXEC clock overflow"))?;
                if now < row.profile.cycle_start(row.plan.cycle_sequence).map_err(invalid)?
                    && pending_close(row.plan.version, || {
                        Ok(state.fast_exec_close_for_cycle(row.id())?.is_none()
                            && state.fast_cycle_queue(row.plan.lease, row.plan.cycle_sequence)?.is_some())
                    })?
                {
                    ids.push(row.id());
                }
            }
            ids.sort_unstable();
            page = Some(ids);
            Ok(())
        })?;
        let cycles = page.ok_or(io::ErrorKind::WouldBlock)?;
        let (after, plan) = select(
            &cycles,
            self.cycle_cursor,
            |cycle| self.preview(native, params, tip, epoch, 0, cycle),
            |plan| {
                let Some(txs) = self.saved_members(plan)? else { return Ok(true) };
                if !action_journal::group_ready(&self.root, txs, kaspa_core::time::unix_now())? {
                    return Ok(false);
                }
                active_inputs_available(0, txs, available)
            },
            current,
        )?;
        if self.cycle_cursor != after {
            Lane::ExecClose.save(&self.root, self.id, tip, after)?;
            self.cycle_cursor = after;
        }
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn future_preparations_leave_both_previews_for_frozen_independent_cycles() {
        let mut cycles = [1, 2, 3, 4].map(Hash64::from_u64_word);
        cycles.sort();
        let [_, _, old, next] = cycles;
        let due: Vec<_> = cycles
            .into_iter()
            .filter(|id| pending_close(CyclePlanV1::INDEPENDENT, || Ok(*id == old || *id == next)).unwrap())
            .collect();
        assert_eq!(due, [old, next]);
        for blocked in [(false, true), (true, false)] {
            let mut seen = Vec::new();
            let choice = select(
                &due,
                None,
                |cycle| {
                    seen.push(cycle);
                    let open = queue_available(&[cycle], |_| Ok(if cycle == old { blocked } else { (true, true) }))?;
                    Ok(open.then_some(cycle))
                },
                |_| Ok(true),
                || Ok(()),
            )
            .unwrap();
            assert_eq!(seen, [old, next]);
            assert_eq!(choice, (Some(next), Some(next)));
            // A changed selected view can make the original queue eligible.
            let retried = select(&due, choice.0, |cycle| Ok(Some(cycle)), |_| Ok(true), || Ok(())).unwrap();
            assert_eq!(retried, (Some(old), Some(old)));
        }
        assert!(pending_close(1, || panic!("legacy intake is unchanged")).unwrap());
        assert!(pending_close(CyclePlanV1::INDEPENDENT, || Err(io::ErrorKind::InvalidData.into())).is_err());
    }

    #[test]
    fn a_hold_never_splits_a_frozen_set_or_hides_a_bad_row() {
        let ids = [1, 2].map(Hash64::from_u64_word);
        assert!(!queue_available(&ids, |id| Ok((id != ids[0], true))).unwrap());
        let bad = queue_available(&ids, |id| if id == ids[0] { Ok((true, false)) } else { Err(invalid("missing frozen offer")) });
        assert_eq!(bad.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(queue_available(&[], |_| unreachable!()).is_err());
    }

    #[test]
    fn accepted_exec_rejects_a_successor_round_or_any_changed_job_before_funding() {
        use kaspa_consensus_core::palw_state_v2::fast_jobs::execution::{ExecCloseV2, ExecRowV2};
        let h = Hash64::from_u64_word;
        let mut offers = vec![h(4), h(5)];
        offers.sort();
        let close = ExecCloseV2 {
            version: 2, parent: h(1), cycle: h(2), round: h(3),
            rows: offers.iter().map(|&offer| ExecRowV2 { offer, context: vec![1] }).collect(),
        };
        let wire = close.encode().unwrap();
        let mut scope = CloseScope {
            lease: h(6), deadline: 42, round: close.round, offers, slots: 2, bytes: wire.len() as u64,
        };
        scope.check(close.parent, close.cycle, &wire).unwrap();
        let mut replaced = close.clone();
        replaced.rows[0].offer = h(9);
        replaced.rows.sort_by_key(|row| row.offer);
        for other in [
            ExecCloseV2 { parent: h(10), ..close.clone() },
            ExecCloseV2 { cycle: h(11), ..close.clone() },
            ExecCloseV2 { round: h(12), ..close.clone() },
            ExecCloseV2 { rows: close.rows[..1].to_vec(), ..close.clone() },
            replaced,
        ] {
            assert_eq!(scope.check(close.parent, close.cycle, &other.encode().unwrap()).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        scope.slots = 1;
        assert!(scope.check(close.parent, close.cycle, &wire).is_err());
        scope.slots = 2;
        scope.bytes -= 1;
        assert!(scope.check(close.parent, close.cycle, &wire).is_err());
    }

    #[test]
    fn rotation_resumes_after_removed_id_and_wraps_without_repeating_a_single_cycle() {
        let mut ids = [1, 2, 3, 4].map(Hash64::from_u64_word);
        ids.sort();
        let [a, removed, old, new] = ids;
        let ready = |id| Ok(Some(id));
        let choose = |after| select(&[a, old, new], Some(after), ready, |_| Ok(true), || Ok(())).unwrap();
        assert_eq!(choose(removed), (Some(old), Some(old)));
        assert_eq!(choose(new), (Some(a), Some(a)));
        let mut calls = 0;
        let held = select(
            &[old],
            Some(old),
            |id| {
                calls += 1;
                ready(id)
            },
            |_| Ok(false),
            || Ok(()),
        )
        .unwrap();
        assert_eq!(held, (Some(old), None));
        assert_eq!(calls, 1);
        assert_eq!(select(&[], Some(old), ready, |_| unreachable!(), || Ok(())).unwrap(), (None, None));
    }

    #[test]
    fn unavailable_or_throttled_close_yields_to_an_independent_cycle_on_the_same_view() {
        let mut ids = [1, 2, 3].map(Hash64::from_u64_word);
        ids.sort();
        let [a, b, _] = ids;
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::NotFound] {
            let result =
                select(&ids, None, |id| if id == a { Err(kind.into()) } else { Ok(Some(id)) }, |_| Ok(true), || Ok(())).unwrap();
            assert_eq!(result, (Some(b), Some(b)));
        }
        let mut visited = Vec::new();
        let result = select(
            &ids,
            None,
            |id| {
                visited.push(id);
                Ok(Some(id))
            },
            |_| Ok(false),
            || Ok(()),
        )
        .unwrap();
        assert_eq!(visited, [a, b]);
        assert_eq!(result, (Some(b), None));
    }

    #[test]
    fn same_tip_republication_during_a_close_cannot_skip_the_older_committee() {
        use kaspa_consensus_core::{errors::pruning::PruningImportResult, pruning::PruningImportSessionStateV1};
        use std::sync::atomic::{AtomicU64, Ordering};
        struct View(AtomicU64);
        impl ConsensusApi for View {
            fn get_sink(&self) -> Hash64 { Hash64::from_u64_word(42) }
            fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
                Ok((Default::default(), true))
            }
            fn is_consensus_in_transitional_ibd_state(&self) -> bool { false }
            fn palw_producer_read_generation_v1(&self) -> Option<u64> { Some(self.0.load(Ordering::SeqCst)) }
        }
        let mut cycles = [1, 2].map(Hash64::from_u64_word);
        cycles.sort();
        for available in [false, true] {
            let view = View(AtomicU64::new(7));
            let generation = view.palw_producer_read_generation_v1();
            let stale = select(
                &cycles, None,
                |id| {
                    assert_eq!(id, cycles[0]);
                    view.0.store(8, Ordering::SeqCst);
                    if available { Ok(Some(id)) } else { Err(io::ErrorKind::WouldBlock.into()) }
                },
                |_| Ok(true),
                || original_turn::current_view(&view, view.get_sink(), 0, generation),
            );
            assert_eq!(stale.unwrap_err().kind(), io::ErrorKind::WouldBlock);
            let fresh = select(
                &cycles, None, |id| Ok(Some(id)), |_| Ok(true),
                || original_turn::current_view(&view, view.get_sink(), 0, Some(8)),
            ).unwrap();
            assert_eq!(fresh, (Some(cycles[0]), Some(cycles[0])));
        }
    }

    #[test]
    fn stale_epoch_or_bad_journal_does_not_advance_or_select_another_close() {
        let mut ids = [1, 2].map(Hash64::from_u64_word);
        ids.sort();
        let ready = |id| Ok(Some(id));
        let stale = std::cell::Cell::new(false);
        let result = select(
            &ids,
            None,
            |id| {
                assert_eq!(id, ids[0]);
                stale.set(true);
                ready(id)
            },
            |_| Ok(true),
            || if stale.get() { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(()) },
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let journal = select(&ids, None, ready, |_| Err(io::ErrorKind::NotFound.into()), || Ok(()));
        assert_eq!(journal.unwrap_err().kind(), io::ErrorKind::NotFound);
        let bad = select::<()>(&ids, None, |_| Err(io::ErrorKind::InvalidData.into()), |_| unreachable!(), || Ok(()));
        assert_eq!(bad.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(select(&[ids[0]; 2], None, ready, |_| Ok(true), || Ok(())).is_err());
    }
}
