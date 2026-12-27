//! A pending opening may belong to a different provider, or its source
//! may be temporarily unavailable. Never spend an independent Claim's turn
//! waiting for it. Only the selected pair proceeds to funding.
use super::*;

const PAGE: u32 = 2;

fn select<T>(
    claims: &[Hash64],
    mut preview: impl FnMut(Hash64) -> io::Result<Option<T>>,
    replay_ready: impl Fn(&T) -> io::Result<bool>,
    current: impl Fn() -> io::Result<()>,
) -> io::Result<(Option<Hash64>, Option<T>)> {
    if claims.len() > PAGE as usize || claims.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(invalid("invalid pending supply page"));
    }
    let mut unavailable = None;
    for &claim in claims {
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
        let mut page = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if page.is_some() || state.last_point().is_none_or(|point| point.block != tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let mut claims = state.minimal_pending_supply_after(self.supply_cursor, PAGE)?;
            if claims.is_empty() && self.supply_cursor.is_some() {
                claims = state.minimal_pending_supply_after(None, PAGE)?;
            }
            page = Some(claims);
            Ok(())
        })?;
        let claims = page.ok_or(io::ErrorKind::WouldBlock)?;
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
            || handover_votes::current(native, tip, epoch),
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
