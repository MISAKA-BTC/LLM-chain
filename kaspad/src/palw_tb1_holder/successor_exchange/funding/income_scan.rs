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
}

impl Book {
    fn offset(&self, policy: Hash64) -> Offset {
        Offset {
            version: 1,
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
        if offset.version != 1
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
                    other?;
                }
            }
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

    // Never admit, reserve, spend, or charge a service-income slot while
    // idle. Stop after one page or once a candidate awaits a priced request.
    pub(super) fn prepare_income(&mut self, native: &dyn ConsensusApi, tip: Hash64) -> io::Result<()> {
        let Some(authority) = self.terms.service_income else { return Ok(()) };
        if self.income.receipts.len() >= authority.maximum_outputs as usize
            || self.income.total >= authority.maximum_sompi
            || self.usage(None).actions >= self.terms.maximum_actions as usize
            || !(self.terms.not_before_daa..self.terms.expires_daa).contains(&native.get_virtual_daa_score())
        {
            return Ok(());
        }
        self.income.prepare_page(native, tip, self.terms.payer, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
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
                read(&PalwChainStateV2::genesis())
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
