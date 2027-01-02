//! RFC-0015 low-activity scheduling. Only offsets survive here. The signed
//! policy, reservations, receipt bytes and live source checks remain mandatory.
use super::*;
use kaspa_consensus_core::palw_autonomous_income::{PAGE_ROWS, allocation_page};
use std::{fs, path::PathBuf};

const LIMIT: usize = 16 << 10;

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
struct Offset {
    version: u16,
    policy: Hash64,
    page_tip: Option<Hash64>,
    after: Option<Hash64>,
    remaining: Vec<Hash64>,
    receipt: Option<(Hash64, u32)>,
    discover_next: bool,
    observation: Option<Hash64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    walk: Option<Walk<Hash64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retained: Option<Walk<(Hash64, u32)>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    spend: Option<Walk<Hash64>>,
}

// Keep scheduling keys only. Never persist partial state, spending rights
// or a reader slot. A cold reader starts again from its own root. At most
// one continuation for every ordinary turn, even on very long replays.
const WALK_TURNS: u8 = 64;

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
struct Walk<K> {
    epoch: u64,
    key: K,
    remaining: u8,
    due: bool,
    next: Option<K>,
}

impl<K: Copy + Ord> Walk<K> {
    fn new(epoch: u64, key: K) -> Self {
        Self { epoch, key, remaining: WALK_TURNS, due: false, next: None }
    }

    fn valid(&self, valid_key: impl Fn(K) -> bool) -> bool {
        valid_key(self.key)
            && self.remaining <= WALK_TURNS
            && !(self.remaining == 0 && self.due)
            && self.next.is_none_or(|id| valid_key(id) && id != self.key)
    }

    fn turn(slot: &mut Option<Self>, epoch: u64) -> Option<K> {
        let walk = slot.as_mut()?;
        if walk.epoch != epoch {
            *slot = None;
            return None;
        }
        if walk.remaining == 0 {
            return None;
        }
        walk.due = !walk.due;
        if walk.due {
            return None;
        }
        walk.remaining -= 1;
        Some(walk.key)
    }

    fn finish(slot: &mut Option<Self>, epoch: u64, id: K, continues: bool) {
        match slot {
            Some(walk) if walk.key == id => {
                if !continues {
                    walk.remaining = 0;
                    walk.due = false;
                }
            }
            Some(walk) if continues => {
                // Claims and allocation blocks sort independently. Select
                // a circular successor across pages, regardless of order.
                let order = |candidate| (candidate <= walk.key, candidate);
                if walk.next.is_none_or(|old| order(id) < order(old)) {
                    walk.next = Some(id);
                }
            }
            None if continues => *slot = Some(Self::new(epoch, id)),
            _ => (),
        }
    }

    fn wrap(slot: &mut Option<Self>) {
        if let Some(walk) = *slot && walk.remaining == 0 {
            *slot = walk.next.map(|id| Self::new(walk.epoch, id));
        }
    }
}

fn path(root: &Path, policy: Hash64) -> PathBuf {
    root.join(format!("autonomous-income-scan-{policy}.cursor"))
}

#[derive(Default)]
pub(super) struct Scan {
    page_tip: Option<Hash64>,
    // A completed idle sweep need not be repeated until there is a new
    // selected tip. An active selection always reopens the source.
    idle_end: Option<Hash64>,
    saved: Option<Hash64>,
    walk: Option<Walk<Hash64>>,
    retained: Option<Walk<(Hash64, u32)>>,
    spend: Option<Walk<Hash64>>,
}

impl Book {
    fn offset(&self, policy: Hash64) -> Offset {
        Offset {
            version: match (self.scan.spend.is_some(), self.scan.walk.is_some() || self.scan.retained.is_some()) {
                (true, _) => 3,
                (false, true) => 2,
                (false, false) => 1,
            },
            spend: self.scan.spend,
            retained: self.scan.retained,
            walk: self.scan.walk,
            policy,
            page_tip: self.scan.page_tip,
            after: self.cursor,
            remaining: self.pending.iter().copied().collect(),
            receipt: self.receipt_cursor,
            discover_next: self.discover_next,
            observation: self.observations.front().copied(),
        }
    }

    pub(super) fn save(&mut self, root: &Path, policy: Hash64) -> io::Result<()> {
        self.persist_offset(root, policy).map_err(journal_error)
    }

    fn persist_offset(&mut self, root: &Path, policy: Hash64) -> io::Result<()> {
        let bytes = serde_json::to_vec(&self.offset(policy))?;
        if bytes.len() > LIMIT || self.pending.len() > PAGE_ROWS {
            return Err(invalid("income traversal exceeds page bound"));
        }
        let sum = digest(&bytes);
        if self.scan.saved == Some(sum) {
            return Ok(());
        }
        let destination = path(root, policy);
        match fs::symlink_metadata(&destination) {
            Ok(m) if !m.is_file() => return Err(invalid("invalid income cursor path")),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => (),
        }
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new_in(root)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        file.persist(destination).map_err(|e| e.error)?;
        fs::File::open(root)?.sync_all()?;
        self.scan.saved = Some(sum);
        Ok(())
    }

    // Restore only after all authoritative journals were opened and checked.
    // A malformed offset cannot drop an action or add a receipt.
    fn restore(&mut self, root: &Path, policy: Hash64) -> io::Result<()> {
        let location = path(root, policy);
        match fs::symlink_metadata(&location) {
            Ok(m) if !m.is_file() => return Err(invalid("invalid income cursor path")),
            Ok(m) if m.len() > LIMIT as u64 => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
            _ => (),
        }
        let Some(bytes) = bounded_packet(&location, LIMIT)? else { return Ok(()) };
        let Ok(offset) = serde_json::from_slice::<Offset>(&bytes) else { return Ok(()) };
        let has_walk = offset.walk.is_some() || offset.retained.is_some();
        if !matches!((offset.version, has_walk, offset.spend.is_some()), (1, false, false) | (2, true, false) | (3, _, true))
            || offset.walk.is_some_and(|walk| !walk.valid(|id| id != Hash64::default()) || offset.page_tip.is_none())
            || offset.retained.is_some_and(|walk| !walk.valid(|key| self.receipts.contains_key(&key)))
            || offset.policy != policy
            || offset.remaining.len() > PAGE_ROWS
            || offset.remaining.windows(2).any(|pair| pair[0] >= pair[1])
            || offset.remaining.contains(&Hash64::default())
            || offset.page_tip == Some(Hash64::default())
            || offset.after == Some(Hash64::default())
            || (offset.page_tip.is_none() && (offset.after.is_some() || !offset.remaining.is_empty()))
        {
            return Ok(());
        }
        self.scan.saved = Some(digest(&bytes));
        self.scan.page_tip = offset.page_tip;
        self.scan.walk = offset.walk;
        self.scan.retained = offset.retained;
        // A stale spend hint cannot rewind independent discovery. Restore
        // neither key unless both are in the reconstructed work list.
        self.scan.spend = offset.spend.filter(|walk| !walk.due && walk.valid(|id| self.observations.contains(&id)));
        self.cursor = offset.after;
        self.pending = offset.remaining.into();
        self.receipt_cursor = offset.receipt.filter(|key| self.receipts.contains_key(key));
        self.discover_next = offset.discover_next;
        if let Some(index) = offset.observation.and_then(|id| self.observations.iter().position(|&action| action == id)) {
            self.observations.rotate_left(index);
        }
        Ok(())
    }

    fn rebase_page(&mut self, tip: Hash64, ancestor: impl FnOnce(Hash64, Hash64) -> io::Result<bool>) -> io::Result<()> {
        if let Some(head) = self.scan.page_tip
            && head != tip
        {
            match ancestor(head, tip) {
                Ok(true) => self.scan.page_tip = Some(tip),
                // The claim key is an exclusive lexical bound, not a block
                // reference. Forgetting it on every history miss starves the
                // tail under continuous tip changes. Keep the old page tag:
                // the unverified IDs are never re-labelled as selected.
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                other => {
                    self.cursor = None;
                    self.pending.clear();
                    self.scan.page_tip = None;
                    self.scan.idle_end = None;
                    self.idle_checked = None;
                    self.scan.walk = None;
                    other?;
                }
            }
        }
        Ok(())
    }

    // Called only when a new action would otherwise consume a discovery
    // row. Preserve the regular page cursor across a continuation turn.
    pub(super) fn walk_turn(&mut self, epoch: u64) -> Option<Hash64> {
        Walk::turn(&mut self.scan.walk, epoch)
    }

    pub(super) fn finish_walk(&mut self, epoch: u64, id: Hash64, continues: bool) {
        Walk::finish(&mut self.scan.walk, epoch, id, continues);
    }

    // Always rotate before the first read. Only the second slot can
    // revisit a deep origin, without moving the regular queue's head.
    pub(super) fn spend_turn(&mut self, epoch: u64, first: Option<Hash64>) -> Option<Hash64> {
        if self.scan.spend.is_some_and(|walk| walk.epoch != epoch) {
            self.scan.spend = None;
        }
        if let Some(first) = first
            && let Some(walk) = &mut self.scan.spend
            && walk.key != first && walk.remaining > 0
        {
            walk.remaining -= 1;
            return Some(walk.key);
        }
        // With more actions than retry turns, wait for an ordinary
        // sweep to reach the exhausted action before promoting its
        // circular successor. Include pending peers beyond the first 64.
        if self.scan.spend.is_some_and(|walk| Some(&walk.key) == self.observations.front()) {
            Walk::wrap(&mut self.scan.spend);
        }
        self.next_observation()
    }

    pub(super) fn finish_spend(&mut self, epoch: u64, action: Hash64, read: SpendRead) -> io::Result<()> {
        if matches!(read, SpendRead::Observed) {
            // A continuation can complete in the middle of the queue.
            let index = self.observations.iter().rposition(|&id| id == action)
                .ok_or_else(|| invalid("missing completed income observation"))?;
            self.observations.remove(index);
        }
        let continues = matches!(read, SpendRead::Pending { continues: true });
        let slot = &mut self.scan.spend;
        if !continues && let Some(walk) = slot.as_mut() && walk.next == Some(action) {
            walk.next = None;
        }
        Walk::finish(slot, epoch, action, continues);
        if !continues && slot.is_some_and(|walk| walk.key == action) {
            Walk::wrap(slot);
        }
        Ok(())
    }

    pub(super) fn retained_turn(&mut self, epoch: u64) -> Option<TransactionOutpoint> {
        let (tx, index) = Walk::turn(&mut self.scan.retained, epoch)?;
        Some(TransactionOutpoint::new(tx, index))
    }

    pub(super) fn finish_retained(&mut self, epoch: u64, point: TransactionOutpoint, continues: bool) {
        Walk::finish(&mut self.scan.retained, epoch, (point.transaction_id, point.index), continues);
    }

    pub(super) fn wrap_retained(&mut self) {
        Walk::wrap(&mut self.scan.retained);
    }

    pub(super) fn check_walk_branch(&mut self, native: &dyn ConsensusApi, tip: Hash64) -> io::Result<()> {
        if self.scan.walk.is_some_and(|walk| walk.due) {
            self.rebase_page(tip, |a, b| native.palw_gc2_checked_ancestor_v1(a, b))?;
        }
        Ok(())
    }

    pub(super) fn prepare_page(&mut self, native: &dyn ConsensusApi, tip: Hash64, recipient: Hash64, idle: bool) -> io::Result<()> {
        self.prepare_page_with(
            tip,
            idle,
            |a, b| native.palw_gc2_checked_ancestor_v1(a, b),
            |after| allocation_page(native, tip, recipient, after),
        )
    }

    fn prepare_page_with(
        &mut self,
        tip: Hash64,
        idle: bool,
        ancestor: impl FnOnce(Hash64, Hash64) -> io::Result<bool>,
        read: impl FnOnce(Option<Hash64>) -> io::Result<(Vec<Hash64>, Option<Hash64>)>,
    ) -> io::Result<()> {
        self.rebase_page(tip, ancestor)?;
        if !self.pending.is_empty() || (idle && self.scan.idle_end == Some(tip)) {
            return Ok(());
        }
        let (allocations, next) = read(self.cursor)?;
        if self.cursor.is_none() {
            Walk::wrap(&mut self.scan.walk);
        }
        self.cursor = next;
        self.pending.extend(allocations);
        self.scan.page_tip = Some(tip);
        self.scan.idle_end = next.is_none().then_some(tip);
        Ok(())
    }
}

impl Policy {
    pub(in super::super) fn restore_income_scan(&mut self, root: &Path) -> io::Result<()> {
        if self.permits_income() {
            self.income.restore(root, self.id)?;
        }
        Ok(())
    }

    // Prepare at most one page. Only the tail of an unused funding turn
    // can probe a queued ID, never admit, reserve, spend or charge it.
    pub(super) fn prepare_income(&mut self, native: &dyn ConsensusApi, tip: Hash64) -> io::Result<()> {
        self.income.idle_candidate = None;
        let Some(authority) = self.terms.service_income else { return Ok(()) };
        if self.income.receipts.len() >= authority.maximum_outputs as usize
            || self.income.total >= authority.maximum_sompi
            || self.usage(None).actions >= self.terms.maximum_actions as usize
            || !(self.terms.not_before_daa..self.terms.expires_daa).contains(&native.get_virtual_daa_score())
        {
            return Ok(());
        }
        self.income.prepare_page(native, tip, self.terms.payer, true)?;
        self.income.idle_candidate = self.income.pending.front().copied();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_write_contention_is_not_a_pending_ledger_read() {
        let pending = journal_error(io::Error::new(io::ErrorKind::WouldBlock, "cursor busy"));
        assert_eq!(pending.kind(), io::ErrorKind::Other);
        assert_eq!(pending.get_ref().unwrap().downcast_ref::<io::Error>().unwrap().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(journal_error(io::ErrorKind::PermissionDenied.into()).kind(), io::ErrorKind::PermissionDenied);
    }

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    #[test]
    fn spent_walk_survives_restart_without_renewing_its_budget_or_crossing_epoch() {
        let tmp = tempfile::tempdir().unwrap();
        let mut ids: Vec<_> = (1..=u64::from(WALK_TURNS) + 8).map(h).collect();
        ids.sort();
        // Put the lexical successor beyond the retry budget.
        let key = ids[0];
        let other = ids[1];
        ids[1..].rotate_left(1);
        let make = || Book { observations: ids.iter().copied().collect(), ..Book::default() };
        let mut book = make();
        book.scan.page_tip = Some(h(100));
        book.pending.push_back(h(101));
        let pending = || SpendRead::Pending { continues: true };
        assert_eq!(book.spend_turn(5, None), Some(key));
        book.finish_spend(5, key, pending()).unwrap();
        let second = book.spend_turn(5, Some(key)).unwrap();
        assert_eq!(second, ids[1]);
        book.finish_spend(5, second, pending()).unwrap();
        for left in (0..WALK_TURNS).rev() {
            let first = book.spend_turn(5, None).unwrap();
            assert_ne!(first, key);
            book.finish_spend(5, first, pending()).unwrap();
            assert_eq!(book.spend_turn(5, Some(first)), Some(key));
            book.finish_spend(5, key, pending()).unwrap();
            if left <= 1 {
                book.save(tmp.path(), h(99)).unwrap();
                let mut restored = make();
                restored.restore(tmp.path(), h(99)).unwrap();
                assert_eq!(restored.observations, book.observations);
                assert_eq!(restored.scan.spend.unwrap().remaining, left);
                book = restored;
            }
        }
        for pair in ids[usize::from(WALK_TURNS) + 2..].chunks_exact(2) {
            assert_eq!(book.spend_turn(5, None), Some(pair[0]));
            book.finish_spend(5, pair[0], pending()).unwrap();
            assert_eq!(book.spend_turn(5, Some(pair[0])), Some(pair[1]));
            book.finish_spend(5, pair[1], pending()).unwrap();
        }
        assert_eq!(book.spend_turn(5, None), Some(key));
        book.finish_spend(5, key, pending()).unwrap();
        assert_eq!(book.spend_turn(5, Some(key)), Some(other));
        book.finish_spend(5, other, pending()).unwrap();
        assert!(book.spend_turn(6, None).is_some());
        assert!(book.scan.spend.is_none());
        let mut missing = Book::default();
        missing.restore(tmp.path(), h(99)).unwrap();
        assert!(missing.scan.spend.is_none() && missing.observations.is_empty());
        assert_eq!(missing.pending.front(), Some(&h(101)));
        let mut malformed = book.offset(h(99));
        malformed.spend = Some(Walk { remaining: WALK_TURNS + 1, ..Walk::new(6, key) });
        malformed.version = 3;
        fs::write(path(tmp.path(), h(99)), serde_json::to_vec(&malformed).unwrap()).unwrap();
        let mut recovered = make();
        recovered.restore(tmp.path(), h(99)).unwrap();
        assert!(recovered.scan.spend.is_none());
        assert_eq!(recovered.pending.front(), Some(&h(101)));
    }

    #[test]
    fn typed_walk_keeps_progress_beyond_four_readers_and_does_not_stop_discovery() {
        // Model a four-slot reader, with enough distinct origins to evict
        // every partial walk if we only revisit each ID once per sweep.
        let mut book = Book::default();
        let mut active: VecDeque<(Hash64, usize)> = VecDeque::new();
        let mut completed = std::collections::BTreeSet::new();
        let mut fresh = Vec::new();
        let mut continuations = 0;
        let mut ids: Vec<_> = (1..=9).map(h).collect();
        ids.sort();
        for _ in 0..400 {
            let id = if let Some(id) = book.walk_turn(5) {
                continuations += 1;
                assert!(continuations <= fresh.len());
                id
            } else {
                book.prepare_page_with(h(99), false, |_, _| unreachable!(), |after| {
                    assert!(after.is_none());
                    Ok((ids.clone(), None))
                }).unwrap();
                let id = book.pending.pop_front().unwrap();
                assert_eq!(id, ids[fresh.len() % ids.len()]);
                fresh.push(id);
                id
            };
            if completed.contains(&id) {
                book.finish_walk(5, id, false);
                continue;
            }
            let read = active.iter().position(|(block, _)| *block == id)
                .and_then(|index| active.remove(index)).map_or(1, |(_, n)| n + 1);
            if read == 6 {
                completed.insert(id);
            } else {
                if active.len() == 4 { active.pop_front(); }
                active.push_back((id, read));
            }
            book.finish_walk(5, id, read < 6);
            if completed.len() == ids.len() { break; }
        }
        assert_eq!(completed.into_iter().collect::<Vec<_>>(), ids);
        assert!(fresh.len() >= 9 && continuations > 0);
        assert!(book.receipts.is_empty() && book.previews.is_empty() && book.total == 0);
    }

    #[test]
    fn walk_yields_at_its_bound_and_rotates_by_allocation_across_pages() {
        let mut book = Book::default();
        let mut ids: Vec<_> = (1..=4).map(h).collect();
        ids.sort();
        book.scan.page_tip = Some(h(99));
        book.finish_walk(3, ids[1], true);
        for n in 0..WALK_TURNS {
            assert!(book.walk_turn(3).is_none());
            book.finish_walk(3, ids[[0, 3, 2][usize::from(n) % 3]], true);
            assert_eq!(book.walk_turn(3), Some(ids[1]));
            book.finish_walk(3, ids[1], true);
        }
        assert!(book.walk_turn(3).is_none());
        book.cursor = Some(h(200));
        book.prepare_page_with(h(99), false, |_, _| unreachable!(), |after| {
            assert_eq!(after, Some(h(200)));
            Ok((Vec::new(), None))
        }).unwrap();
        assert_eq!(book.walk_turn(3), None);
        book.prepare_page_with(h(99), false, |_, _| unreachable!(), |_| Ok((ids.clone(), None))).unwrap();
        assert_eq!(book.walk_turn(3), None);
        assert_eq!(book.walk_turn(3), Some(ids[2]));
        // An ordinary wait or terminal result relinquishes the turn.
        book.finish_walk(3, ids[2], false);
        assert!(book.walk_turn(3).is_none() && book.walk_turn(3).is_none());
        assert_eq!(book.pending.len(), ids.len());
    }

    #[test]
    fn restart_restores_only_scoped_walk_ids_and_never_a_spend() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut book = Book::default();
        book.scan.page_tip = Some(h(10));
        book.cursor = Some(h(21));
        book.pending = (1..=PAGE_ROWS as u64).map(h).collect();
        book.pending.make_contiguous().sort();
        book.finish_walk(7, h(71), true);
        assert_eq!(book.walk_turn(7), None);
        book.finish_walk(7, h(72), true);
        book.save(root, h(5)).unwrap();
        let restore = || {
            let mut restored = Book::default();
            restored.restore(root, h(5)).unwrap();
            restored
        };
        let mut live = restore();
        assert_eq!(live.walk_turn(7), Some(h(71)));
        assert_eq!(live.pending, book.pending);
        assert!(live.receipts.is_empty() && live.actions.is_empty() && live.previews.is_empty());
        assert_eq!(live.total, 0);
        let mut imported = restore();
        assert_eq!(imported.walk_turn(8), None);
        assert!(imported.scan.walk.is_none());
        let mut detached = restore();
        detached.rebase_page(h(11), |_, _| Ok(false)).unwrap();
        assert!(detached.scan.walk.is_none() && detached.pending.is_empty());
        let mut offset = book.offset(h(5));
        offset.walk.as_mut().unwrap().remaining = WALK_TURNS + 1;
        fs::write(path(root, h(5)), serde_json::to_vec(&offset).unwrap()).unwrap();
        let invalid = restore();
        assert!(invalid.scan.walk.is_none() && invalid.pending.is_empty());
    }

    #[test]
    fn repeated_restarts_visit_the_entire_page_and_preserve_observation_order() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let policy = h(10);
        let mut book = Book::default();
        book.scan.page_tip = Some(h(20));
        book.cursor = Some(h(21));
        let mut sorted: Vec<_> = (1..=PAGE_ROWS as u64).map(h).collect();
        sorted.sort();
        book.pending = sorted.clone().into();
        book.observations = VecDeque::from([h(90), h(91), h(92)]);
        book.discover_next = true;
        book.save(root, policy).unwrap();
        for (n, expected) in sorted.iter().enumerate() {
            let mut reopened = Book::default();
            reopened.observations = VecDeque::from([h(90), h(91), h(92)]);
            reopened.restore(root, policy).unwrap();
            assert_eq!(reopened.cursor, Some(h(21)));
            assert!(reopened.discover_next);
            assert_eq!(reopened.next_observation(), Some(h(90 + n as u64 % 3)));
            assert_eq!(reopened.pending.pop_front(), Some(*expected));
            assert!(reopened.actions.is_empty() && reopened.receipts.is_empty() && reopened.total == 0);
            reopened.save(root, policy).unwrap();
        }
        let mut resumed = Book::default();
        resumed.restore(root, policy).unwrap();
        assert!(resumed.pending.is_empty());
        assert_eq!(resumed.cursor, Some(h(21)));
    }

    #[test]
    fn detached_page_rewinds_without_changing_the_payment_queue() {
        let mut book = Book::default();
        book.scan.page_tip = Some(h(20));
        book.cursor = Some(h(21));
        book.pending.push_back(h(24));
        book.observations.push_back(h(30));
        book.rebase_page(h(22), |a, b| Ok((a, b) == (h(20), h(22)))).unwrap();
        assert_eq!(book.scan.page_tip, Some(h(22)));
        assert_eq!(book.pending.front(), Some(&h(24)));
        book.rebase_page(h(23), |_, _| Ok(false)).unwrap();
        assert!(book.cursor.is_none() && book.pending.is_empty());
        assert_eq!(book.next_observation(), Some(h(30)));
        book.scan.page_tip = Some(h(25));
        book.cursor = Some(h(26));
        let hard = book.rebase_page(h(27), |_, _| Err(io::ErrorKind::InvalidData.into())).unwrap_err();
        assert_eq!(hard.kind(), io::ErrorKind::InvalidData);
        assert!(book.cursor.is_none() && book.scan.page_tip.is_none());
    }

    #[test]
    fn missing_old_headers_and_restarts_do_not_starve_later_claim_pages() {
        let dir = tempfile::tempdir().unwrap();
        let policy = h(501);
        let mut rows: Vec<_> = (1..=PAGE_ROWS as u64).map(h).collect();
        rows.sort();
        let after = h(505); // Last claim key, not the last allocation ID.
        let tail = h(506);
        let mut reads = Vec::new();
        for (n, expected) in rows.iter().copied().chain([tail]).enumerate() {
            let mut book = Book::default();
            book.restore(dir.path(), policy).unwrap();
            let tip = h(1000 + n as u64);
            book.prepare_page_with(
                tip,
                false,
                |old, new| {
                    assert_eq!((old, new), (h(1000), tip));
                    Err(io::ErrorKind::WouldBlock.into())
                },
                |key| {
                    reads.push(key);
                    if let Some(key) = key {
                        assert_eq!(key, after);
                        Ok((vec![tail], None))
                    } else {
                        Ok((rows.clone(), Some(after)))
                    }
                },
            )
            .unwrap();
            assert_eq!(book.pending.pop_front(), Some(expected));
            assert_eq!(book.scan.page_tip, Some(if expected == tail { tip } else { h(1000) }));
            assert!(book.receipts.is_empty() && book.total == 0 && book.actions.is_empty() && book.previews.is_empty());
            book.save(dir.path(), policy).unwrap();
        }
        assert_eq!(reads, [None, Some(after)]);
        // An allocation inserted before the old bound is visible next sweep.
        let mut book = Book::default();
        book.restore(dir.path(), policy).unwrap();
        book.prepare_page_with(
            h(2000),
            false,
            |_, _| Err(io::ErrorKind::WouldBlock.into()),
            |key| {
                assert!(key.is_none());
                Ok((vec![h(7)], None))
            },
        )
        .unwrap();
        assert_eq!(book.pending.pop_front(), Some(h(7)));
    }

    #[test]
    fn missing_page_ancestry_does_not_hide_a_later_detach_or_page_error() {
        let mut book = Book::default();
        book.scan.page_tip = Some(h(20));
        book.cursor = Some(h(21));
        book.pending.push_back(h(22));
        book.prepare_page_with(h(23), true, |_, _| Err(io::ErrorKind::WouldBlock.into()), |_| unreachable!()).unwrap();
        assert_eq!(book.pending.front(), Some(&h(22)));
        assert_eq!(book.scan.page_tip, Some(h(20)));
        let error = book.prepare_page_with(
            h(24),
            false,
            |old, new| {
                assert_eq!((old, new), (h(20), h(24)));
                Ok(false)
            },
            |key| {
                assert!(key.is_none());
                Err(io::ErrorKind::WouldBlock.into())
            },
        ).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(book.cursor.is_none() && book.pending.is_empty() && book.scan.page_tip.is_none());
    }

    #[test]
    fn offsets_are_optional_scoped_bounded_and_never_own_funds() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let p = path(root, h(1));
        let mut original = Book::default();
        original.scan.page_tip = Some(h(2));
        original.cursor = Some(h(3));
        original.pending.push_back(h(4));
        original.observations.push_back(h(5));
        original.receipt_cursor = Some((h(6), 0));
        let mut out = original.offset(h(1));
        out.remaining = vec![h(4); PAGE_ROWS + 1];
        for bytes in [
            b"{bad".to_vec(),
            vec![0; LIMIT + 1],
            serde_json::to_vec(&original.offset(h(7))).unwrap(),
            serde_json::to_vec(&out).unwrap(),
        ] {
            fs::write(&p, bytes).unwrap();
            let mut book = Book::default();
            book.restore(root, h(1)).unwrap();
            assert!(book.observations.is_empty() && book.pending.is_empty() && book.cursor.is_none());
        }
        original.save(root, h(1)).unwrap();
        let mut clean = Book::default();
        clean.restore(root, h(1)).unwrap();
        assert_eq!(clean.pending.pop_front(), Some(h(4)));
        assert!(clean.receipt_cursor.is_none() && clean.observations.is_empty());
        assert!(clean.receipts.is_empty() && clean.actions.is_empty() && clean.total == 0);
    }

    struct IncomeReader {
        receipt: NativeServiceIncomeV1,
        reads: std::sync::atomic::AtomicUsize,
        generation: std::sync::atomic::AtomicU64,
        move_during_read: bool,
        error: Option<io::ErrorKind>,
    }

    impl ConsensusApi for IncomeReader {
        fn get_sink(&self) -> Hash64 { h(99) }
        fn get_virtual_daa_score(&self) -> u64 { 15 }
        fn is_consensus_in_transitional_ibd_state(&self) -> bool { false }
        fn pruning_import_status(&self) -> Result<
            (kaspa_consensus_core::pruning::PruningImportSessionStateV1, bool),
            kaspa_consensus_core::errors::pruning::PruningImportError,
        > {
            Ok((Default::default(), true))
        }
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            Some(self.generation.load(std::sync::atomic::Ordering::SeqCst))
        }
        fn palw_gc2_checked_ancestor_v1(&self, anchor: Hash64, _: Hash64) -> io::Result<bool> {
            assert_eq!(anchor, h(10));
            Ok(true)
        }
        fn palw_autonomous_service_income_v1(
            &self, tip: Hash64, id: Hash64, recipient: Hash64,
        ) -> io::Result<Option<NativeServiceIncomeV1>> {
            use std::sync::atomic::Ordering::SeqCst;
            assert_eq!((tip, recipient), (h(99), self.receipt.recipient));
            self.reads.fetch_add(1, SeqCst);
            if self.move_during_read { self.generation.fetch_add(1, SeqCst); }
            if let Some(kind) = self.error { return Err(kind.into()); }
            Ok((id == self.receipt.allocation_block).then(|| self.receipt.clone()))
        }
    }

    fn idle_pair(root: &Path) -> (Policy, IncomeReader) {
        let mut policy = super::super::tests::open(root, 1, 2000).unwrap();
        let mut ids = [h(21), h(31)];
        ids.sort();
        policy.income.prepare_page_with(h(99), true, |_, _| panic!(), |_| Ok((ids.to_vec(), Some(h(41))))).unwrap();
        let number = if ids[1] == h(31) { 30 } else { 20 };
        let receipt = super::super::tests::proof(&policy, number, 1000);
        (policy, IncomeReader {
            receipt, reads: Default::default(), generation: Default::default(), move_during_read: false, error: None,
        })
    }

    #[test]
    fn idle_origin_skips_one_miss_and_keeps_a_revalidated_id_across_restart() {
        use std::sync::atomic::Ordering::SeqCst;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (mut policy, native) = idle_pair(root);
        let idle = |policy: &mut Policy| {
            policy.prepare_income(&native, h(99)).unwrap();
            policy.prime_idle_income(root, &native, h(99), 0).unwrap();
        };
        idle(&mut policy);
        assert_eq!(native.reads.load(SeqCst), 1);
        assert_eq!(policy.income.pending, VecDeque::from([native.receipt.allocation_block]));
        let mut restored = super::super::tests::open(root, 1, 2000).unwrap();
        assert_eq!(restored.income.pending, policy.income.pending);
        assert_eq!(restored.income.cursor, Some(h(41)));
        idle(&mut restored);
        idle(&mut restored);
        assert_eq!(native.reads.load(SeqCst), 2);
        native.generation.fetch_add(1, SeqCst);
        idle(&mut restored);
        assert_eq!(native.reads.load(SeqCst), 3);
        assert!(restored.income.previews.is_empty() && restored.income.receipts.is_empty());
        assert!(restored.reservations.is_empty() && restored.income.total == 0);
        assert_eq!(restored.income.pending, VecDeque::from([native.receipt.allocation_block]));
    }

    #[test]
    fn an_idle_read_cannot_advance_on_error_or_a_changed_publication() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (mut policy, mut native) = idle_pair(root);
        let initial = policy.income.pending.clone();
        for error in [Some(io::ErrorKind::WouldBlock), Some(io::ErrorKind::InvalidData), None] {
            native.error = error;
            native.move_during_read = error.is_none();
            policy.prepare_income(&native, h(99)).unwrap();
            let result = policy.prime_idle_income(root, &native, h(99), 0);
            assert_eq!(result.unwrap_err().kind(), error.unwrap_or(io::ErrorKind::WouldBlock));
            assert_eq!(policy.income.pending, initial);
            assert!(policy.income.idle_candidate.is_none() && policy.income.idle_checked.is_none());
        }
    }

    #[test]
    fn idle_discovery_stops_at_wrap_and_never_charges_an_income_slot() {
        use kaspa_consensus_core::{
            errors::pruning::PruningImportError, palw_state_v2::PalwChainStateV2, pruning::PruningImportSessionStateV1,
        };
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Idle(AtomicUsize);
        impl ConsensusApi for Idle {
            fn get_sink(&self) -> Hash64 {
                h(99)
            }
            fn palw_gc2_checked_ancestor_v1(&self, old: Hash64, new: Hash64) -> io::Result<bool> {
                assert_eq!((old, new), (h(98), h(99)));
                Ok(false)
            }
            fn palw_producer_read_generation_v1(&self) -> Option<u64> {
                Some(9)
            }
            fn pruning_import_status(&self) -> Result<(PruningImportSessionStateV1, bool), PruningImportError> {
                Ok((PruningImportSessionStateV1::default(), true))
            }
            fn is_consensus_in_transitional_ibd_state(&self) -> bool {
                false
            }
            fn palw_tb1_read_schedule_state(
                &self,
                tip: Hash64,
                block: Hash64,
                read: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
            ) -> io::Result<()> {
                assert_eq!((tip, block), (h(99), h(99)));
                self.0.fetch_add(1, Ordering::SeqCst);
                use kaspa_consensus_core::palw_state_v2::{PalwBlockContextV2, PalwStateParamsV2, apply_palw_transition_v2};
                let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
                let ctx = PalwBlockContextV2 { block, daa_score: 100, blue_score: 1, subsidy: 0 };
                let (state, _) = apply_palw_transition_v2(&PalwChainStateV2::genesis(), &params, &ctx, &[], None).unwrap();
                read(&state)
            }
        }
        let api = Idle(AtomicUsize::new(0));
        let mut book = Book::default();
        // A detached pending allocation must not suppress idle discovery.
        book.scan.page_tip = Some(h(98));
        book.pending.push_back(h(11));
        book.cursor = Some(h(12));
        for _ in 0..5 {
            book.prepare_page(&api, h(99), h(12), true).unwrap();
        }
        assert_eq!(api.0.load(Ordering::SeqCst), 1);
        book.prepare_page(&api, h(99), h(12), false).unwrap();
        assert_eq!(api.0.load(Ordering::SeqCst), 2);
        assert!(book.pending.is_empty() && book.receipts.is_empty() && book.total == 0 && book.actions.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn scan_never_overwrites_a_link_to_a_journal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let record = root.join("funded-action-test.signed");
        fs::write(&record, b"original").unwrap();
        std::os::unix::fs::symlink(&record, path(root, h(1))).unwrap();
        let mut book = Book::default();
        assert!(book.restore(root, h(1)).is_err());
        assert!(book.save(root, h(1)).is_err());
        assert_eq!(fs::read(record).unwrap(), b"original");
    }
}
