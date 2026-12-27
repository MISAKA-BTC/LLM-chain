//! Cross-check the immutable receipt times in one forward delta. Undo
//! authenticates this same forward record before removing the child rows.
use super::*;

/// A single pass, constant extra storage. Rows can precede the clock in a
/// journal. A clock may advance without a receipt, never the reverse.
#[derive(Default)]
pub(in crate::palw_state_v2) struct DeltaTime {
    clock: Option<u64>,
    required: Option<u64>,
}

impl DeltaTime {
    pub(in crate::palw_state_v2) fn require(&mut self, ms: u64) -> Result<(), PalwStateV2Error> {
        if self.required.replace(ms).is_some_and(|previous| previous != ms) {
            return Err(bad("different acceptance times in one Court block"));
        }
        Ok(())
    }

    pub(in crate::palw_state_v2) fn observe(
        &mut self,
        point: PalwBlockContextV2,
        k: &[u8],
        raw: &[u8],
    ) -> Result<(), PalwStateV2Error> {
        let (block, ms) = if k == CLOCK {
            let clock: Clock = borsh::from_slice(raw).map_err(bad)?;
            if self.clock.is_some() || clock.version != 1 || clock.block != point.block {
                return Err(bad("ambiguous Court acceptance clock"));
            }
            self.clock = Some(clock.origin_ms.checked_add(clock.elapsed_ms).ok_or_else(|| bad("Court clock overflow"))?);
            return Ok(());
        } else if k.starts_with(NOTICE) {
            borsh::from_slice::<(Hash64, u64)>(raw).map_err(bad)?
        } else if k.starts_with(PUBLIC_WINDOW) {
            let row: PublicWindowReceiptV1 = borsh::from_slice(raw).map_err(bad)?;
            if row.opened != point {
                return Err(bad("public window has a different opening point"));
            }
            (row.opened.block, row.opened_ms)
        } else if k.starts_with(FINAL) {
            let row: Final = borsh::from_slice(raw).map_err(bad)?;
            (row.block, row.accepted_ms)
        } else if k.starts_with(TERMINAL) {
            let row: CourtTerminalReceiptV1 = borsh::from_slice(raw).map_err(bad)?;
            (row.block, row.closed_ms)
        } else if k.starts_with(RELEASE) {
            let row: PayloadReleaseReceiptV1 = borsh::from_slice(raw).map_err(bad)?;
            (row.released_block, row.released_ms)
        } else {
            return Ok(());
        };
        if block != point.block {
            return Err(bad("Court receipt does not name its accepting block"));
        }
        self.require(ms)
    }

    pub(in crate::palw_state_v2) fn finish(self) -> Result<(), PalwStateV2Error> {
        if self.required.is_some() && self.required != self.clock {
            return Err(bad("Court receipt differs from its accepting RateClock"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture;
    use super::*;

    #[test]
    fn notice_binds_clock_and_block_in_both_journal_orders() {
        let (state, c) = fixture(10);
        let p = *state.last_point().unwrap();
        let ms = c.terms.cycle_start_ms + 10;
        let k = key(NOTICE, c.claim);
        let clock = state.kernel_route.as_ref().unwrap().aux.get(&(TABLE, CLOCK.to_vec())).unwrap();
        let check = |block: Hash64, t: u64, count: u8, first: bool| -> Result<(), PalwStateV2Error> {
            let mut check = DeltaTime::default();
            let notice = borsh::to_vec(&(block, t)).unwrap();
            if first {
                check.observe(p, &k, &notice)?;
            }
            for _ in 0..count {
                check.observe(p, CLOCK, clock)?;
            }
            if !first {
                check.observe(p, &k, &notice)?;
            }
            check.finish()
        };
        for first in [true, false] {
            assert!(check(p.block, ms, 1, first).is_ok());
            assert!(check(p.block, ms, 0, first).is_err());
            assert!(check(p.block, ms, 2, first).is_err());
            assert!(check(p.block, ms - 1, 1, first).is_err());
            assert!(check(Hash64::default(), ms, 1, first).is_err());
        }
    }

    #[test]
    fn accepting_clock_controls_preparation_and_both_exclusive_cutoffs() {
        let (state, c) = fixture(0);
        let mut w = state.fast_court_window(c.claim).unwrap().unwrap();
        assert!(w.work_facts_open_at(10, 20, 11, 20));
        assert!(!w.work_facts_open_at(11, 20, 11, 20));
        assert!(!w.work_facts_open_at(10, 21, 11, 20));
        w.opened_ms = Some(20);
        w.notice_end_ms = Some(20 + 21_600_000);
        w.filing_end_ms = Some(20 + 21_601_000);
        let end = w.notice_end_ms.unwrap();
        w.selected_ms = end - 1;
        assert!(!w.work_facts_open_at(19, 30, 11, 20));
        assert!(w.work_facts_open_at(20, 30, 11, 20));
        assert!(w.filing_open());
        assert!(!w.work_facts_open_at(end, 30, 11, 20));
        w.noticed = true;
        w.selected_ms = end + 999;
        assert!(w.filing_open());
        assert!(w.work_facts_open_at(end + 999, 30, 11, 20));
        assert!(!w.work_facts_open_at(end + 1000, 30, 11, 20));
        w.terminal = true;
        assert!(!w.work_facts_open_at(end, 30, 11, 20));
        assert!(w.filing_time_in_range(end));
    }

    #[test]
    fn an_expired_legacy_locator_cannot_hide_an_active_fast_original() {
        let (mut state, c) = fixture(100);
        let legacy = Hash64::from_u64_word(90002);
        // Pass the authenticated DAA deadline without rewriting the
        // admitted receipt. Fast preparation follows the selected clock.
        let (block, deadline) = state.qf1_original_receipt(c.claim).unwrap();
        assert_eq!(block, c.original_block);
        let daa = deadline.checked_add(1).unwrap();
        state.last_point.as_mut().unwrap().daa_score = daa;
        let k = crate::palw_state_v2::qf1_terminal_court::key(b'R', &legacy.as_bytes());
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, k), borsh::to_vec(&(block, 5u64)).unwrap());
        assert!(state.qf1_filing_end(c.claim).unwrap() < daa);
        assert!(state.fast_court_window(c.claim).unwrap().unwrap().opened_ms.is_none());
        let (rows, next) = state.qf1_live_original_page(None).unwrap();
        assert!(rows.contains(&(c.claim, c.original_block)));
        assert!(!rows.iter().any(|(claim, _)| *claim == legacy));
        assert!(next.is_none());
        assert!(!state.qf1_filing_open_at(c.claim, daa));
        let k = crate::palw_state_v2::qf1_terminal_court::key(b'R', &c.claim.as_bytes());
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, k), borsh::to_vec(&(block, 5u64)).unwrap());
        assert_eq!(state.qf1_live_original_page(None).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    }
}
