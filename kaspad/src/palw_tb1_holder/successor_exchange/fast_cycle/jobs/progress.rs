//! Bounded local scheduling offsets. Nothing here can recreate a trial,
//! reserve funds or make a window eligible. The caller always derives the
//! active ordinal range from the current chain and the original template.
use super::{Hash64, PREPARED_CYCLES_AHEAD, bad, bounded_packet, dispatch::Lane};
use borsh::{BorshDeserialize, BorshSerialize};
use std::{
    fs,
    io::{self, Write},
    ops::Range,
    path::{Path, PathBuf},
};

const WIDTH: usize = PREPARED_CYCLES_AHEAD as usize + 2;
const LIMIT: usize = 512;

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub(super) struct Window {
    start: u64,
    end: u64,
    pub(super) slots: [u64; WIDTH],
    pub(super) next_sequence: u64,
    pub(super) pending: u64,
    pub(super) signed: u64,
    pub(super) lane: Lane,
}

impl Window {
    fn matches(&self, range: &Range<u64>) -> bool {
        (self.start, self.end) == (range.start, range.end)
    }

    fn valid(&self, count: u64, slots: u64) -> bool {
        if slots == 0 || self.start >= self.end || self.end > count || self.start % slots != 0 || self.end % slots != 0 {
            return false;
        }
        let width = (self.end - self.start) / slots;
        width <= WIDTH as u64
            && self.next_sequence < width
            && (self.start..=self.end).contains(&self.pending)
            && (self.start..=self.end).contains(&self.signed)
            && self.slots.iter().enumerate().all(|(i, &n)| if i < width as usize { n < slots } else { n == 0 })
    }
}

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
struct Positions {
    active: Window,
    prior: Option<Window>,
}

#[derive(Default)]
pub(super) struct Progress {
    current: Positions,
    saved: Positions,
    fresh: bool,
    saved_fresh: bool,
    prior_fresh: bool,
    saved_prior_fresh: bool,
}

fn path(root: &Path, template: Hash64) -> PathBuf {
    root.join(format!("resident-job-turns-{template}.cursor"))
}

impl Progress {
    pub(super) fn open(root: &Path, template: Hash64, count: u64, slots: u64) -> io::Result<Self> {
        let location = path(root, template);
        match fs::symlink_metadata(&location) {
            Ok(m) if !m.is_file() => return Err(bad("invalid Job cursor path")),
            Ok(m) if m.len() > LIMIT as u64 => return Ok(Self::default()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
            _ => (),
        }
        if let Some(raw) = bounded_packet(&location, LIMIT)?
            && let Some((id, current, fresh, prior_fresh)) = match raw.first() {
                Some(1) => borsh::from_slice::<(u8, Hash64, Positions)>(&raw).ok().map(|(_, id, pos)| (id, pos, false, false)),
                Some(2) => {
                    borsh::from_slice::<(u8, Hash64, Positions, bool)>(&raw).ok().map(|(_, id, pos, fresh)| (id, pos, fresh, false))
                }
                Some(3) => borsh::from_slice::<(u8, Hash64, Positions, bool, bool)>(&raw)
                    .ok()
                    .map(|(_, id, pos, fresh, prior)| (id, pos, fresh, prior)),
                _ => None,
            }
            && id == template
            && current.active.valid(count, slots)
            && current
                .prior
                .is_none_or(|prior| prior.valid(count, slots) && !prior.matches(&(current.active.start..current.active.end)))
        {
            return Ok(Self { current, saved: current, fresh, saved_fresh: fresh, prior_fresh, saved_prior_fresh: prior_fresh });
        }
        Ok(Self::default())
    }

    // This bit changes probe order only. Even on a fresh-first turn,
    // next_draft excludes every ordinal with a retained intent.
    pub(super) fn take_fresh(&mut self, enabled: bool) -> bool {
        enabled && std::mem::take(&mut self.fresh)
    }

    /// An I/O fault is terminal for this publication, exactly like an
    /// ambiguous response. Persist only the next turn, never permission to
    /// replace the failed ordinal or charge its reservation a second time.
    pub(super) fn after_retained<T>(&mut self, compete: bool, fresh_tried: bool, result: &io::Result<Option<T>>) {
        if compete && !fresh_tried && !matches!(result, Ok(None)) {
            self.yield_to_fresh();
        }
    }

    fn yield_to_fresh(&mut self) {
        self.fresh = true;
    }

    pub(super) fn active(&mut self) -> &mut Window {
        &mut self.current.active
    }

    // On A -> B -> A reuse A's turn. If windows overlap, the most recent
    // per-sequence offset wins, even when that sequence changed index.
    pub(super) fn select(&mut self, range: Range<u64>, slots: u64) -> io::Result<()> {
        let old = self.current.active;
        if old.matches(&range) && old.valid(range.end, slots) {
            return Ok(());
        }
        let mut next = self.current.prior.filter(|w| w.matches(&range)).unwrap_or(Window {
            start: range.start,
            end: range.end,
            pending: range.start,
            signed: range.start,
            ..Window::default()
        });
        if !next.valid(range.end, slots) {
            return Err(bad("invalid Job cursor window"));
        }
        let step = usize::try_from(slots).map_err(|_| bad("Job cursor slot width exceeds local index"))?;
        for start in (old.start.max(range.start)..old.end.min(range.end)).step_by(step) {
            next.slots[((start - range.start) / slots) as usize] = old.slots[((start - old.start) / slots) as usize];
        }
        // Keep independent rotation for each selected window. A branch
        // switch must not spend another window's fresh-first turn.
        let prior_fresh = self.fresh;
        self.fresh = self.current.prior.is_some_and(|w| w.matches(&range)) && self.prior_fresh;
        self.prior_fresh = old.start < old.end && prior_fresh;
        self.current = Positions { active: next, prior: (old.start < old.end).then_some(old) };
        Ok(())
    }

    fn save(&mut self, root: &Path, template: Hash64) -> io::Result<()> {
        if self.current == self.saved && self.fresh == self.saved_fresh && self.prior_fresh == self.saved_prior_fresh {
            return Ok(());
        }
        let location = path(root, template);
        match fs::symlink_metadata(&location) {
            Ok(m) if !m.is_file() => return Err(bad("invalid Job cursor path")),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => (),
        }
        let bytes = borsh::to_vec(&(3u8, template, self.current, self.fresh, self.prior_fresh))?;
        if bytes.len() > LIMIT {
            return Err(bad("Job cursor exceeds storage bound"));
        }
        let mut file = tempfile::NamedTempFile::new_in(root)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        file.persist(location).map_err(|e| e.error)?;
        fs::File::open(root)?.sync_all()?;
        self.saved = self.current;
        self.saved_fresh = self.fresh;
        self.saved_prior_fresh = self.prior_fresh;
        Ok(())
    }

    // An error can follow a durable intent. Preserve it and never retry
    // another signature in this pass, even if writing the hint also fails.
    pub(super) fn finish<T>(&mut self, root: &Path, template: Hash64, result: io::Result<T>) -> io::Result<T> {
        if let Err(error) = self.save(root, template) {
            if result.is_ok() {
                return Err(error);
            }
            kaspa_core::warn!("[palw-tb1-holder] Job cursor: {error}");
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::super::{pending_pass, rotate, source_slots};
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn sparse_funding_reaches_late_slots_after_restarts_and_return_to_prior_window() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let template = Hash64::from_u64_word(97);
        let mut seen = BTreeSet::new();
        for visit in 0..3 {
            let mut scan = Progress::open(root, template, 262, 131).unwrap();
            scan.select(0..131, 131).unwrap();
            let slots = source_slots(scan.active().slots[0], 131).collect::<Vec<_>>();
            assert_eq!(slots.len(), 64);
            assert_eq!(slots[0], visit * 64);
            for slot in slots {
                scan.active().slots[0] = (slot + 1) % 131;
                seen.insert(slot);
            }
            if visit == 1 {
                let error = scan.finish::<()>(root, template, Err(io::ErrorKind::WouldBlock.into())).unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
            } else {
                scan.finish(root, template, Ok(None::<u64>)).unwrap();
            }
            let mut other = Progress::open(root, template, 262, 131).unwrap();
            other.select(131..262, 131).unwrap();
            assert_eq!(other.active().slots[0], visit);
            other.active().slots[0] += 1;
            other.finish(root, template, Ok(())).unwrap();
        }
        assert_eq!(seen.len(), 131);
    }

    #[test]
    fn two_held_quotes_and_retained_lanes_resume_at_independent_positions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let id = Hash64::from_u64_word(99);
        let mut progress = Progress::default();
        progress.select(100..300, 100).unwrap();
        let turn = progress.active();
        for refused in source_slots(turn.slots[0], 100).take(2) {
            turn.slots[0] = refused + 1;
        }
        turn.slots[1] = 77;
        turn.next_sequence = 1;
        turn.signed = 164;
        turn.pending = 108;
        turn.lane = Lane::Signed;
        progress.finish(root, id, Ok(())).unwrap();
        let mut reopened = Progress::open(root, id, 400, 100).unwrap();
        reopened.select(100..300, 100).unwrap();
        let restored = *reopened.active();
        assert_eq!(source_slots(restored.slots[0], 100).next(), Some(2));
        assert_eq!(restored.next_sequence, 1);
        assert_eq!(restored.lane, Lane::Signed);
        assert_eq!(rotate(100..300, restored.signed)[0].start, 164);
        let pending: BTreeSet<_> = (0..400).collect();
        assert_eq!(pending_pass(&pending, 100..300, restored.pending), (108..116).collect::<Vec<_>>());

        // The same sequence has moved from the second to the first position.
        reopened.select(200..400, 100).unwrap();
        assert_eq!(reopened.active().slots[0], 77);
        reopened.active().slots[0] = 81;
        reopened.select(100..300, 100).unwrap();
        assert_eq!(reopened.active().slots[0], 2);
        assert_eq!(reopened.active().slots[1], 81);
        assert_eq!(reopened.active().pending, 108);
        reopened.select(0..100, 100).unwrap();
        reopened.select(300..400, 100).unwrap();
        reopened.select(100..300, 100).unwrap();
        assert_eq!(reopened.active().slots[0], 0);
        assert_eq!(reopened.active().pending, 100);
    }

    #[test]
    fn repeated_signed_offer_yields_one_unsigned_probe_across_restart_and_intake_pause() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let id = Hash64::from_u64_word(17);
        let mut p = Progress::default();
        p.select(0..3, 3).unwrap();
        p.active().signed = 2;
        fs::write(path(root, id), borsh::to_vec(&(1u8, id, p.current)).unwrap()).unwrap();
        let mut p = Progress::open(root, id, 3, 3).unwrap();
        assert!(!p.take_fresh(true));
        p.yield_to_fresh();
        p.finish(root, id, Ok(())).unwrap();
        let mut p = Progress::open(root, id, 3, 3).unwrap();
        assert!(!p.take_fresh(false));
        assert!(p.take_fresh(true));
        assert_eq!(p.active().signed, 2);
        p.finish::<()>(root, id, Err(io::ErrorKind::WouldBlock.into())).unwrap_err();
        let mut p = Progress::open(root, id, 3, 3).unwrap();
        assert!(!p.take_fresh(true));
        assert_eq!(p.active().signed, 2);
    }

    #[test]
    fn hard_retained_fault_or_lost_submit_cannot_monopolize_a_returning_window() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for (index, result) in [
            Err(io::ErrorKind::WouldBlock.into()),
            Err(io::ErrorKind::InvalidData.into()),
            Err(io::ErrorKind::PermissionDenied.into()),
            Ok(Some(11u64)),
        ]
        .into_iter()
        .enumerate()
        {
            let id = Hash64::from_u64_word(100 + index as u64);
            let mut p = Progress::open(root, id, 12, 6).unwrap();
            p.select(0..6, 6).unwrap();
            p.active().signed = 3;
            p.after_retained(true, false, &result);
            let failure = result.as_ref().err().map(io::Error::kind);
            assert_eq!(p.finish(root, id, result).err().map(|e| e.kind()), failure);
            let mut p = Progress::open(root, id, 12, 6).unwrap();
            p.select(6..12, 6).unwrap();
            assert!(!p.take_fresh(true));
            p.finish(root, id, Ok(())).unwrap();
            let mut p = Progress::open(root, id, 12, 6).unwrap();
            p.select(0..6, 6).unwrap();
            assert_eq!(p.active().signed, 3);
            assert!(!p.take_fresh(false));
            assert!(p.take_fresh(true));
            p.after_retained(true, true, &Ok(Some(12)));
            assert!(!p.take_fresh(true));
        }
    }

    #[test]
    fn version_two_cursor_preserves_next_unsigned_probe() {
        let dir = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word(80);
        let mut p = Progress::default();
        p.select(0..6, 6).unwrap();
        p.active().pending = 2;
        fs::write(path(dir.path(), id), borsh::to_vec(&(2u8, id, p.current, true)).unwrap()).unwrap();
        let mut restored = Progress::open(dir.path(), id, 6, 6).unwrap();
        assert_eq!(restored.active().pending, 2);
        assert!(restored.take_fresh(true));
    }

    #[test]
    fn malformed_or_foreign_hint_cannot_expand_the_live_template() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let id = Hash64::from_u64_word(10);
        let location = path(root, id);
        let mut scan = Progress::default();
        scan.select(10..20, 10).unwrap();
        let pos = scan.current;
        let verify = |bytes: Vec<u8>| {
            fs::write(&location, bytes).unwrap();
            assert_eq!(Progress::open(root, id, 30, 10).unwrap().current, Positions::default());
        };
        verify(vec![0; LIMIT + 1]);
        verify(vec![1, 2]);
        verify(borsh::to_vec(&(2u8, id, pos)).unwrap());
        verify(borsh::to_vec(&(1u8, Hash64::from_u64_word(11), pos)).unwrap());
        verify(borsh::to_vec(&(1u8, id, Positions { prior: Some(pos.active), ..pos })).unwrap());
        for active in [
            Window { signed: 21, ..pos.active },
            Window { pending: 9, ..pos.active },
            Window { next_sequence: 1, ..pos.active },
            Window { slots: [10; WIDTH], ..pos.active },
            Window { start: 11, ..pos.active },
            Window { end: 40, ..pos.active },
        ] {
            verify(borsh::to_vec(&(1u8, id, Positions { active, ..pos })).unwrap());
        }
        assert!(scan.select(0..10, 0).is_err());
        assert!(scan.select(0..(WIDTH as u64 + 1) * 10, 10).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn linked_hint_cannot_replace_a_journal_or_mask_a_signing_error() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let id = Hash64::from_u64_word(42);
        let journal = root.join("retained");
        fs::write(&journal, b"original").unwrap();
        std::os::unix::fs::symlink(&journal, path(root, id)).unwrap();
        assert!(Progress::open(root, id, 30, 10).is_err());
        let mut scan = Progress::default();
        scan.select(0..10, 10).unwrap();
        let error = scan.finish::<()>(root, id, Err(io::ErrorKind::PermissionDenied.into())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(journal).unwrap(), b"original");
    }
}
