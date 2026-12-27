//! Poll outstanding EXEC closes by immutable cycle ID. The live VSS index
//! contains old and new committees, preparatory cycles and PANEL rounds.
//! Rotation can insert or remove rows on either side of the last inspected ID.
use super::*;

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
                if now < row.profile.cycle_start(row.plan.cycle_sequence).map_err(invalid)? {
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
            || handover_votes::current(native, tip, epoch),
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
