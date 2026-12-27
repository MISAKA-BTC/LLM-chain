//! The local mailbox has one owner. Numerical preparation does not
//! replace its signed notification, send it again, or release its inputs.
use super::*;
use misaka_palw_remote::tb1_exposure::minimal_producer;

// The cursor is an ordering hint only. A same-tip virtual update must
// invalidate a negative lookup as well as a successful source check.
pub(super) fn current_view(
    native: &dyn ConsensusApi, tip: Hash64, epoch: u64, generation: Option<u64>,
) -> io::Result<()> {
    handover_votes::current(native, tip, epoch)?;
    if native.is_consensus_in_transitional_ibd_state() || native.palw_producer_read_generation_v1() != generation {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(())
}

// Only native, read-only checks may yield a second offer. No journal,
// policy check, reservation, model task or signature is retried here.
pub(super) fn source<T>(
    result: io::Result<Option<T>>, generation: Option<u64>, current: impl FnOnce() -> io::Result<()>,
) -> io::Result<Option<T>> {
    let value = match result {
        Err(e) if generation.is_some() && matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::NotFound) => {
            kaspa_core::debug!("[palw-tb1-holder] Original source unavailable: {e}");
            None
        }
        other => other?,
    };
    current()?;
    Ok(value)
}

// A missing successor edge during the native read is not a grant. Yield
// only this offer, and only on a stable publication. Configuration, payer
// signatures, archives and spend journals are never evaluated by this helper.
fn lease_ready(
    permitted: io::Result<bool>, generation: Option<u64>, current: impl FnOnce() -> io::Result<()>,
) -> io::Result<bool> {
    let selected = permitted.map(|yes| yes.then_some(())).map_err(final_source_error);
    Ok(source(selected, generation, current)?.is_some())
}

// A completed model gets one priority probe. If it cannot start, resume
// from the original rotation cursor, skipping only the probe just attempted.
fn next_probe<'a, T>(
    after: Option<Hash64>, prepared: Option<Hash64>, tried: Option<Hash64>, owner: &[u8],
    rows: impl Iterator<Item = (Hash64, T, &'a [u8])>, fixed: impl Fn(Hash64) -> bool,
) -> io::Result<Option<(Hash64, T)>> {
    let hint = if tried.is_none() { prepared } else { None };
    next_owned_offer(after, hint, owner, rows.filter(|(id, _, _)| Some(*id) != tried), fixed)
}

fn original_window_open(daa: u64, clock_ms: u64, until_daa: u64, until_ms: u64) -> bool {
    daa < until_daa && clock_ms < until_ms
}

impl Worker {
    fn original_intake_open(&self) -> bool {
        self.groups.len() < self.settings.maximum_groups as usize && self.retained < self.settings.maximum_retained_bytes
    }

    pub(super) fn preparation_due(&mut self, group: Hash64, tip: Hash64) -> bool {
        if !self.allows(3) || !self.original_intake_open() {
            return false;
        }
        // As in normal rotation, spend at most one turn in five on
        // Original. The first pass after restart always checks publication.
        let next = match self.active_turn {
            Some((prior, parent, phase)) if (prior, parent) == (group, tip) => (phase + 1) % 5,
            _ => 1,
        };
        self.active_turn = Some((group, tip, next));
        next == 0
    }

    pub(super) fn original_turn(
        &mut self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
        fee_payer: &[u8],
        usage: &impl Fn([TransactionOutpoint; 4], u64) -> io::Result<OriginalUse>,
        prepare_only: bool,
    ) -> io::Result<Option<Plan>> {
        if !self.allows(3) {
            return Ok(None);
        }
        if self.resume_job {
            self.job_cursor = Lane::Job.resume(&self.root, self.id, native, tip)?;
            self.resume_job = false;
        }
        use kaspa_consensus_core::palw_fast_worker_v1::producer::pending_producer_slot;
        let generation = native.palw_producer_read_generation_v1();
        let current = || current_view(native, tip, epoch, generation);
        let mut jobs = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if jobs.is_some() {
                return Err(invalid("duplicate pending Job read"));
            }
            if state.last_point().is_none_or(|point| point.block != tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            jobs = Some(state.fast_cycle_pending_jobs()?);
            Ok(())
        })?;
        let jobs = jobs.ok_or(io::ErrorKind::WouldBlock)?;
        let replay_only = !self.original_intake_open();
        if replay_only && prepare_only {
            return Ok(None);
        }
        let published: std::collections::BTreeSet<_> = if prepare_only || replay_only {
            self.groups.iter().filter(|row| row.kind == 3).map(|row| row.subject).collect()
        } else {
            Default::default()
        };
        let mut pending = jobs
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                if pending_producer_slot(row).is_none()
                    || (self.successors.is_none() && !self.settings.leases.contains(&row.offer.lease))
                {
                    return false;
                }
                if replay_only {
                    return published.contains(&row.id());
                }
                !prepare_only || !published.contains(&row.id())
            })
            .map(|(index, row)| (row.id(), index, row.offer.job.owner.as_slice()))
            .peekable();
        if pending.peek().is_none() {
            return Ok(None);
        }
        let prepared = if replay_only {
            None
        } else if prepare_only {
            minimal_producer::prepared_model(&self.root)
        } else {
            minimal_producer::prepared_offer(&self.root)
        };
        let mut chosen = None;
        let mut replay = None;
        let mut saved_legacy = None;
        let inputs = std::cell::Cell::new(None);

        let select = |owner: &[u8], explicit: &[minimal_producer::Job]| {
            let fixed = explicit.iter().map(|j| j.offer).collect::<std::collections::BTreeSet<_>>();
            // One extra source preflight may follow a clean, unsigned
            // refusal. Do not replay, authorize or start two tasks in a turn.
            for _ in 0..2 {
                current()?;
                let Some((id, index)) = next_probe(self.job_cursor, prepared, chosen, owner, pending.clone(), |id| fixed.contains(&id))?
                else { return Ok(None) };
                chosen = Some(id);
                inputs.set(None);
                let lease = jobs[index].offer.lease;
                if !lease_ready(self.permits_lease(native, tip, epoch, lease), generation, current)?
                    || (!self.new_payload_admission && !minimal_producer::has_started_original(params, id, &self.root)?)
                {
                    continue;
                }
                let pending_source = original_pending(native, tip, epoch, id, |state| {
                    let lease = state.fast_cycle_lease(lease)?.ok_or(io::ErrorKind::WouldBlock)?;
                    if !lease.lease.independent() {
                        return Ok(!prepare_only);
                    }
                    // Use the same two exclusive bounds as producer admission.
                    // A still-indexed, expired offer owns no new execution turn.
                    let review = jobs[index].offer.review.as_ref().ok_or_else(|| invalid("missing Original review"))?;
                    state.selected_rate_clock_ms()?.ok_or(io::ErrorKind::WouldBlock)?;
                    let clock = kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(params, native, state, &lease.profile)?;
                    let candidate_daa = native.palw_tb1_candidate_clock(tip)?.1.max(native.get_virtual_daa_score());
                    if !original_window_open(candidate_daa, clock.0, review.original_deadline_daa, review.original_deadline_ms) {
                        return Ok(false);
                    }
                    inputs.set(original_funding::Inputs::read(state, index, &jobs, fee_payer, generation)?);
                    Ok(inputs.get().is_some())
                });
                if source(pending_source.map(|ready| ready.then_some(())), generation, current)?.is_none() {
                    continue;
                }
                if let Some(check) = inputs.get() {
                    match check.check(native, params, tip, epoch, usage)? {
                        OriginalUse::Hold => continue,
                        OriginalUse::Replay(_) if prepare_only => continue,
                        OriginalUse::Replay(action) => {
                            replay = Some((id, action));
                            return Ok(None);
                        }
                        OriginalUse::Fresh if replay_only => continue,
                        OriginalUse::Fresh => (),
                    }
                } else if replay_only {
                    // A legacy offer has no independent funding decision.
                    // Full storage only permits its exact saved packet.
                    saved_legacy = Some(id);
                    return Ok(None);
                }
                handover_votes::current(native, tip, epoch)?;
                return Ok(Some(id));
            }
            Ok(None)
        };
        let admit = |bytes| {
            let Some(gc) = &self.archive_controller else { return Ok(false) };
            let Ok(mut gc) = gc.try_lock() else { return Ok(false) };
            if !gc.admit_original(bytes)? {
                return Ok(false);
            }
            drop(gc);
            // Archive inspection can be slow. Do not reserve a new duty
            // against a stale publication or a now-conflicting spend.
            match inputs.get() {
                Some(check) => Ok(check.check(native, params, tip, epoch, usage)? == OriginalUse::Fresh),
                None => Ok(!prepare_only),
            }
        };
        let packet = if prepare_only {
            minimal_producer::prepare_selected_original(native, params, tip, &self.root, select, admit)
        } else {
            minimal_producer::poll_selected_original(native, params, tip, &self.root, select, admit)
        };
        let packet = original_poll(
            chosen,
            packet,
            |packet| packet.offer,
            current,
            |id| {
                if self.job_cursor != Some(id) {
                    Lane::Job.save(&self.root, self.id, tip, Some(id))?;
                    self.job_cursor = Some(id);
                }
                Ok(())
            },
        )?;
        if prepare_only {
            if packet.is_some() {
                return Err(invalid("preparation cannot publish an Original"));
            }
            return Ok(None);
        }
        if let Some(id) = saved_legacy {
            let Some(plan) = self.preview(native, params, tip, epoch, 3, id)? else { return Ok(None) };
            return Ok(self.saved_members(&plan)?.is_some().then_some(plan));
        }
        if let Some((id, action)) = replay {
            // The payment reservation can outlive a crash before the
            // group's journal write. Re-open the signed outcome only.
            let Some(plan) = self.preview(native, params, tip, epoch, 3, id)? else { return Ok(None) };
            if replay_only && self.saved_members(&plan)?.is_none() {
                return Ok(None);
            }
            let expected = super::super::funding::action_id(params.genesis.hash, self.id, &format!("mining-{}-0", plan.id))?;
            return Ok((action == expected).then_some(plan));
        }
        let Some(packet) = packet else { return Ok(None) };
        return self.preview(native, params, tip, epoch, 3, packet.offer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_original_yields_only_on_a_complete_stable_view() {
        for kind in [io::ErrorKind::NotFound, io::ErrorKind::WouldBlock] {
            let missing = || Err::<Option<u64>, _>(io::Error::from(kind));
            assert_eq!(source(missing(), Some(7), || Ok(())).unwrap(), None);
            assert_eq!(source(missing(), None, || Ok(())).unwrap_err().kind(), kind);
            let changed = || Err(io::ErrorKind::WouldBlock.into());
            assert_eq!(source(missing(), Some(7), changed).unwrap_err().kind(), io::ErrorKind::WouldBlock);
            assert!(source(Ok(Some(42)), Some(7), changed).is_err());
        }
        assert!(source::<()>(Err(io::ErrorKind::InvalidData.into()), Some(7), || Ok(())).is_err());
    }

    #[test]
    fn successor_history_wait_yields_to_a_separately_authorized_incumbent_original() {
        let h = Hash64::from_u64_word;
        let incumbent = (h(1), (h(11), 90), b"owner".as_slice());
        let successor = (h(2), (h(22), 120), b"owner".as_slice());
        let jobs = [incumbent, successor];
        let next = |tried| next_probe(None, Some(successor.0), tried, b"owner", jobs.iter().copied(), |_| false).unwrap().unwrap();
        let (first, (lease, _)) = next(None);
        assert_eq!((first, lease), (successor.0, h(22)));
        for kind in [io::ErrorKind::NotFound, io::ErrorKind::WouldBlock] {
            assert!(!lease_ready(Err(kind.into()), Some(8), || Ok(())).unwrap());
            let (other, (lease, deadline)) = next(Some(first));
            assert_eq!((other, lease, deadline), (incumbent.0, h(11), 90));
            assert!(lease_ready(Ok(lease == h(11)), Some(8), || Ok(())).unwrap());
            assert!(!lease_ready(Ok(false), Some(8), || Ok(())).unwrap());
            assert_eq!(lease_ready(Err(kind.into()), None, || Ok(())).unwrap_err().kind(), kind);
            let moved = || Err(io::ErrorKind::WouldBlock.into());
            assert_eq!(lease_ready(Err(kind.into()), Some(8), moved).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
        for kind in [io::ErrorKind::InvalidData, io::ErrorKind::PermissionDenied, io::ErrorKind::Other] {
            assert_eq!(lease_ready(Err(kind.into()), Some(8), || Ok(())).unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn expired_prepared_offer_keeps_the_other_jobs_turn_on_either_original_clock() {
        let h = Hash64::from_u64_word;
        let jobs = [(h(1), 1, b"a".as_slice()), (h(2), 2, b"a".as_slice()), (h(3), 3, b"a".as_slice())];
        let after = Some(h(1));
        let hint = Some(h(3));
        let probe = |tried| next_probe(after, hint, tried, b"a", jobs.iter().copied(), |_| false).unwrap();
        let (first, _) = probe(None).unwrap();
        assert_eq!(first, h(3));
        assert!(original_window_open(9, 999, 10, 1000));
        for (daa, ms) in [(10, 999), (9, 1000), (11, 1001)] {
            assert!(!original_window_open(daa, ms, 10, 1000));
            assert_eq!(probe(Some(first)), Some((h(2), 2)));
        }
    }
}
