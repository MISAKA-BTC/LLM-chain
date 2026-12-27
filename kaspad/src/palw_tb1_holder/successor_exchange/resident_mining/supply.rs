//! A pending opening may belong to a different provider, or its source
//! may be temporarily unavailable. Never spend an independent Claim's turn
//! waiting for it. Only the selected pair proceeds to funding.
use super::*;

const PAGE: u32 = 2;

// The native index is exclusive and ascending. At the end of the index
// use any spare preview slot for an earlier Claim on this same snapshot.
// A deleted prefix can make the head read overlap the suffix.
fn supply_page(
    after: Option<Hash64>,
    mut read: impl FnMut(Option<Hash64>, u32) -> io::Result<Vec<Hash64>>,
) -> io::Result<Vec<Hash64>> {
    let mut fetch = |cursor: Option<Hash64>, limit: u32| {
        let ids = read(cursor, limit)?;
        if ids.len() > limit as usize
            || ids.windows(2).any(|pair| pair[0] >= pair[1])
            || cursor.is_some_and(|start| ids.first().is_some_and(|first| *first <= start))
        {
            return Err(invalid("invalid native pending supply page"));
        }
        Ok(ids)
    };
    let mut ids = fetch(after, PAGE)?;
    if let Some(start) = after
        && ids.len() < PAGE as usize
    {
        let head = fetch(None, PAGE - ids.len() as u32)?;
        ids.extend(head.into_iter().take_while(|id| *id <= start));
    }
    Ok(ids)
}

fn select<T>(
    claims: &[Hash64],
    mut preview: impl FnMut(Hash64) -> io::Result<Option<T>>,
    replay_ready: impl Fn(&T) -> io::Result<bool>,
    current: impl Fn() -> io::Result<()>,
) -> io::Result<(Option<Hash64>, Option<T>)> {
    // Each native segment is ordered, but the joined page may wrap.
    if claims.len() > PAGE as usize || claims.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(invalid("invalid pending supply page"));
    }
    let mut unavailable = None;
    for &claim in claims {
        current()?;
        let Some(plan) = final_preview(preview(claim), &mut unavailable, &current)? else { continue };
        // A missing signed send journal is not an absent opening. Never
        // downgrade a journal failure to a deferrable disclosure.
        if replay_ready(&plan)? {
            current()?;
            return Ok((Some(claim), Some(plan)));
        }
    }
    current()?;
    if let Some(error) = unavailable {
        kaspa_core::debug!("[palw-tb1-holder] supply preview deferred: {error}");
    }
    Ok((claims.last().copied(), None))
}

impl Worker {
    pub(super) fn next_supply(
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
            page = Some(supply_page(self.supply_cursor, |cursor, limit| state.minimal_pending_supply_after(cursor, limit))?);
            Ok(())
        })?;
        let claims = page.ok_or(io::ErrorKind::WouldBlock)?;
        current()?;
        let (after, plan) = select(
            &claims,
            |claim| self.preview(native, params, tip, epoch, 2, claim),
            |plan| {
                let Some(txs) = self.saved_members(plan)? else { return Ok(true) };
                if !action_journal::group_ready(&self.root, txs, kaspa_core::time::unix_now())? {
                    return Ok(false);
                }
                active_inputs_available(2, txs, available)
            },
            current,
        )?;
        // Commit only through the chosen Claim, never past an unvisited row.
        Lane::Supply.save(&self.root, self.id, tip, after)?;
        self.supply_cursor = after;
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_supply_tail_yields_to_recovered_head_without_repeating_or_skipping_a_claim() {
        let mut ids = [Hash64::from_u64_word(1), Hash64::from_u64_word(2)];
        ids.sort();
        let [a, b] = ids;
        let page = supply_page(Some(a), |cursor, limit| {
            if cursor == Some(a) {
                assert_eq!(limit, PAGE);
                Ok(vec![b])
            } else {
                assert_eq!((cursor, limit), (None, 1));
                Ok(vec![a])
            }
        })
        .unwrap();
        assert_eq!(page, [b, a]);
        let choice = select(&page, |id| Ok(Some(id)), |id| Ok(*id == a), || Ok(())).unwrap();
        assert_eq!(choice, (Some(a), Some(a)));
        let first = select(
            &page,
            |id| {
                assert_eq!(id, b);
                Ok(Some(id))
            },
            |_| Ok(true),
            || Ok(()),
        )
        .unwrap();
        assert_eq!(first, (Some(b), Some(b)));
        // A disappeared after the previous turn. The only live row is B.
        assert_eq!(supply_page(Some(a), |_, _| Ok(vec![b])).unwrap(), [b]);
        assert_eq!(supply_page(Some(b), |cursor, _| Ok(if cursor.is_some() { vec![] } else { ids.to_vec() })).unwrap(), ids);
    }

    #[test]
    fn supply_segments_reject_invalid_native_results_before_any_preview() {
        let mut ids = [Hash64::from_u64_word(1), Hash64::from_u64_word(2)];
        ids.sort();
        let [a, b] = ids;
        assert!(supply_page(None, |_, _| Ok(vec![b, a])).is_err());
        assert!(supply_page(Some(a), |_, _| Ok(vec![a])).is_err());
        assert!(supply_page(Some(a), |cursor, _| Ok(if cursor.is_some() { vec![b] } else { vec![a, b] })).is_err());
        let failed =
            supply_page(Some(a), |cursor, _| if cursor.is_some() { Ok(vec![b]) } else { Err(io::ErrorKind::InvalidData.into()) });
        assert_eq!(failed.unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn unavailable_or_throttled_supply_yields_to_one_independent_pair() {
        let mut ids = [Hash64::from_u64_word(1), Hash64::from_u64_word(2)];
        ids.sort();
        let [a, b] = ids;
        for failure in [Some(io::ErrorKind::NotFound), Some(io::ErrorKind::WouldBlock), None] {
            let choice = select(
                &ids,
                |id| match failure {
                    Some(kind) if id == a => Err(kind.into()),
                    _ => Ok(Some(id)),
                },
                |id| Ok(*id != a),
                || Ok(()),
            )
            .unwrap();
            assert_eq!(choice, (Some(b), Some(b)));
        }
        let choice = select(
            &ids,
            |id| {
                assert_eq!(id, a, "must not read a second opening after a usable pair");
                Ok(Some(id))
            },
            |_| Ok(true),
            || Ok(()),
        )
        .unwrap();
        assert_eq!(choice, (Some(a), Some(a)));
        assert_eq!(
            select::<()>(&ids, |_| Err(io::ErrorKind::NotFound.into()), |_| unreachable!(), || Ok(())).unwrap(),
            (Some(b), None)
        );
    }

    #[test]
    fn supply_stops_on_reorg_corruption_and_unreadable_send_journals() {
        let mut ids = [Hash64::from_u64_word(1), Hash64::from_u64_word(2)];
        ids.sort();
        let stale = select::<()>(
            &ids,
            |id| {
                assert_eq!(id, ids[0]);
                Err(io::ErrorKind::NotFound.into())
            },
            |_| unreachable!(),
            || Err(io::ErrorKind::WouldBlock.into()),
        );
        assert_eq!(stale.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(
            select::<()>(&ids, |_| Err(io::ErrorKind::InvalidData.into()), |_| unreachable!(), || Ok(())).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(
            select(&ids, |id| Ok(Some(id)), |_| Err(io::ErrorKind::NotFound.into()), || Ok(())).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert!(select(&[ids[0]; 3], |id| Ok(Some(id)), |_| Ok(true), || Ok(())).is_err());
    }
}
