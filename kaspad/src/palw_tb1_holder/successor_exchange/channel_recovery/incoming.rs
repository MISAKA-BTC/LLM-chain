//! One read-only observation, only from a locally enabled duty. No
//! historical read, socket, signature or reservation is triggered by a peer.
use super::super::duty_keys;
use super::*;
use kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch;

// A separate successor mandate may still be eligible when the older
// worker has lost its lineage. No error itself authorizes a cache read.
fn candidate<T, W: Copy>(workers: [Option<W>; 2], mut inspect: impl FnMut(W) -> io::Result<Option<T>>) -> io::Result<Option<T>> {
    let mut failure = None;
    for worker in workers.into_iter().flatten() {
        match inspect(worker) {
            Ok(Some(rows)) => {
                if let Some(error) = failure {
                    kaspa_core::debug!("[palw-tb1-holder] previous channel mandate deferred: {error}");
                }
                return Ok(Some(rows));
            }
            Ok(None) => {}
            Err(e) => {
                if failure.as_ref().is_none_or(|old: &io::Error| old.kind() == io::ErrorKind::WouldBlock) {
                    failure = Some(e);
                }
            }
        }
    }
    failure.map_or(Ok(None), Err)
}

#[derive(Default)]
pub(super) struct Preparation {
    // Never cache a roster, credential or grant. A new certificate (even
    // for the same assignment) starts a new pass through the twelve rows.
    last: Option<(u64, [Hash64; 3])>,
    cursor: usize,
    after: Option<Instant>,
}

impl Preparation {
    fn advance(&mut self, import: u64, slot: [Hash64; 3], rows: [Query; 12]) -> Query {
        if self.last != Some((import, slot)) {
            self.cursor = 0;
            self.last = Some((import, slot));
        }
        let query = rows[self.cursor];
        self.cursor = (self.cursor + 1) % rows.len();
        query
    }

    pub(super) fn select(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        workers: [Option<&duty_keys::Worker>; 2],
        now: Instant,
    ) -> io::Result<Option<Query>> {
        if self.after.is_some_and(|at| now < at) {
            return Ok(None);
        }
        self.after = Some(now + RETRY);
        current(native, tip, import)?;
        let mut calls = 0usize;
        let mut snapshot = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            calls += 1;
            if calls != 1 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if state.last_point().is_none_or(|p| p.block != tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let Some(epoch) = CommonVssEpoch::from_state(state)? else { return Ok(()) };
            let Some(authority) = epoch.authority_id else { return Ok(()) };
            let Some(slot) = state.tb1_cohort_successor(authority)? else { return Ok(()) };
            snapshot = candidate(workers, |worker| worker.upcoming_channels(state, &epoch, slot))?.map(|rows| (slot, rows));
            Ok(())
        })?;
        current(native, tip, import)?;
        if calls != 1 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(snapshot.map(|(slot, rows)| self.advance(import, slot, rows)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_separately_verified_mandate_can_resume_after_a_missing_lineage() {
        let both = [Some(0), Some(1)];
        let read = |n| if n == 0 { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(Some(7)) };
        assert_eq!(candidate(both, read).unwrap(), Some(7));
        assert_eq!(candidate([Some(0), None], read).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let denied =
            candidate::<u8, _>(both, |n| Err(if n == 0 { io::ErrorKind::InvalidData } else { io::ErrorKind::WouldBlock }.into()));
        assert_eq!(denied.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(candidate::<u8, _>(both, |_| Ok(None)).unwrap().is_none());
    }

    #[test]
    fn every_opening_gets_a_turn_and_replacement_restarts_from_exec() {
        let h = Hash64::from_u64_word;
        let rows = std::array::from_fn(|i| Query {
            assignment: h(1),
            seat: (i % 4) as u8,
            purpose: (i / 4) as u8,
            commitment: h(10 + i as u64),
            block: h(20 + (i % 4) as u64),
        });
        let mut prep = Preparation::default();
        let slot = [h(1), h(2), h(3)];
        for row in rows {
            assert_eq!(prep.advance(1, slot, rows), row);
        }
        assert_eq!(prep.advance(1, slot, rows), rows[0]);
        assert_eq!(prep.advance(2, slot, rows), rows[0]);
        assert_eq!(prep.advance(2, [h(1), h(2), h(4)], rows), rows[0]);
    }
}
