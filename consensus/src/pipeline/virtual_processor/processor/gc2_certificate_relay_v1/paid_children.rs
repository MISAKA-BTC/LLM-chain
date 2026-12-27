//! Legacy CERTs may predate the paid-source locator. A parent can have
//! more raw children than one read slice. A skipped child never authorizes a
//! negative payment result. A full unsuccessful scan only returns pending.
use super::*;
use kaspa_consensus_core::api::ChainHistoryScopeV1;
use std::time::{Duration, Instant};

// The bucket is raw bytes, but CachedDbSetAccess writes the *element*
// with bincode::serialize. Hash64::serialize_bytes includes a u64 length.
const BUCKET: usize = 2 + 64;
const ELEMENT: usize = std::mem::size_of::<u64>() + 64;
type Position = [u8; ELEMENT];
#[derive(Clone, Copy, Eq, PartialEq)]
struct Search {
    // Only stable, session-free historical captures enter this cache.
    view: ChainHistoryScopeV1,
    profile: Hash64,
    original: Hash64,
    cert: Hash64,
}

struct Slot {
    search: Search,
    after: Option<Position>,
    progressed: Instant,
    stalled: bool,
}

type Slots = [Option<Slot>; 4];
const IDLE: Duration = Duration::from_secs(300);

#[derive(Default)]
pub(in super::super) struct PaidSearches {
    // Fixed inline positions in the processor. Never pin a DB iterator,
    // a frame or a historical state between service turns.
    slots: parking_lot::Mutex<Slots>,
}

fn expire(rows: &mut Slots, now: Instant) {
    for row in rows {
        if row.as_ref().is_some_and(|r| now.saturating_duration_since(r.progressed) >= IDLE) {
            *row = None;
        }
    }
}

impl PaidSearches {
    pub(in super::super) fn expire(&self) {
        if let Some(mut slots) = self.slots.try_lock() {
            expire(&mut slots, Instant::now());
        }
    }
}

fn claim(rows: &mut Slots, search: Search, now: Instant) -> io::Result<Option<Position>> {
    expire(rows, now);
    for row in rows.iter_mut() {
        if row.as_ref().is_some_and(|r| r.search.view != search.view || r.search.profile != search.profile) {
            *row = None;
        }
    }
    let index = rows
        .iter()
        .position(|r| r.as_ref().is_some_and(|r| r.search == search))
        .or_else(|| rows.iter().position(Option::is_none))
        .or_else(|| rows.iter().rposition(|r| r.as_ref().is_some_and(|r| r.stalled)))
        .ok_or_else(|| Wait::Memory.error("GC2 paid child search slots occupied"))?;
    rows[..=index].rotate_right(1);
    if rows[0].as_ref().is_none_or(|r| r.search != search) {
        rows[0] = Some(Slot { search, after: None, progressed: now, stalled: false });
    }
    Ok(rows[0].as_ref().expect("claimed paid cursor").after)
}

fn finish<T>(slot: &mut Option<Slot>, after: Option<Position>, page: &io::Result<Page<T>>, now: Instant) {
    let row = slot.as_mut().expect("claimed paid cursor");
    match page {
        Ok(Page::Found(_) | Page::Exhausted) => *slot = None,
        Err(error) if !matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::NotFound) && Wait::classify(error).is_none() => {
            *slot = None
        }
        _ => {
            // A child can itself need many checked history slices before
            // its relation key may be consumed. Protect that work too.
            row.stalled = after == row.after && !page.as_ref().is_err_and(|e| history_continues(e));
            if !row.stalled {
                row.progressed = now;
            }
            row.after = after;
        }
    }
}

enum Page<T> {
    Found(T),
    Continue,
    Exhausted,
}

fn advance<T>(
    after: &mut Option<Position>,
    limit: u32,
    mut read: impl FnMut(Option<Position>) -> io::Result<Option<(Position, BlockHash)>>,
    mut check: impl FnMut(BlockHash) -> io::Result<Option<T>>,
) -> io::Result<Page<T>> {
    if limit == 0 {
        return Err(invalid("empty GC2 paid-child slice"));
    }
    for _ in 0..limit {
        let Some((key, child)) = read(*after)? else { return Ok(Page::Exhausted) };
        if after.is_some_and(|previous| key <= previous) {
            return Err(invalid("GC2 child relation iterator did not advance"));
        }
        if let Some(value) = check(child)? {
            return Ok(Page::Found(value));
        }
        *after = Some(key);
    }
    Ok(Page::Continue)
}

fn next_paid_child_v1(
    db: &kaspa_database::prelude::DB,
    cert: Hash64,
    after: Option<Position>,
) -> io::Result<Option<(Position, BlockHash)>> {
    let mut seek = [0u8; BUCKET + ELEMENT];
    seek[0] = u8::from(kaspa_database::registry::DatabaseStorePrefixes::RelationsChildren);
    // byte 1 is the native level-zero relation bucket.
    seek[2..BUCKET].copy_from_slice(cert.as_byte_slice());
    let mut rows = db.raw_iterator();
    if let Some(key) = after {
        seek[BUCKET..].copy_from_slice(&key);
        rows.seek(seek);
        if rows.valid() && rows.key() == Some(seek.as_slice()) {
            rows.next();
        }
    } else {
        rows.seek(&seek[..BUCKET]);
    }
    rows.status().map_err(availability::database)?;
    if !rows.valid() {
        return Ok(None);
    }
    let key = rows.key().ok_or_else(|| invalid("missing GC2 child relation key"))?;
    if !key.starts_with(&seek[..BUCKET]) {
        return Ok(None);
    }
    if key.len() != seek.len() || rows.value() != Some(&[][..]) {
        return Err(invalid("GC2 child relation has noncanonical native width"));
    }
    let raw: Position = key[BUCKET..].try_into().map_err(invalid)?;
    let child = bincode::deserialize(&raw).map_err(invalid)?;
    Ok(Some((raw, child)))
}

impl VirtualStateProcessor {
    pub(super) fn gc2_paid_child_v1<'a>(
        &self,
        profile: Gc2Profile,
        original: Hash64,
        cert: Hash64,
        frame: &CertificateEnvelope<'a>,
        restore: Option<PalwHistoricalViewV1>,
    ) -> io::Result<(VerifiedObservedEnvelope<'a>, Hash64)> {
        let view = self.palw_historical_view_checked_v1()?;
        if restore.is_some_and(|expected| expected != view) {
            return Err(pending("GC2 paid source capture changed"));
        }
        let search = Search { view: view.chain_history_scope_v1(), profile: profile.id(), original, cert };
        let limits = profile.manifest().history;
        let mut guard = if restore.is_none() {
            Some(self.palw_history_replays.paid.slots.try_lock().ok_or_else(|| pending("GC2 paid search busy"))?)
        } else {
            None
        };
        let mut after = if let Some(rows) = guard.as_mut() { claim(rows, search, Instant::now())? } else { None };
        loop {
            if restore.is_some() {
                self.gc2_recovery_guard_v1(view)?;
            }
            let page = advance(
                &mut after,
                limits.max_parent_reads.min(limits.max_parent_edges),
                |cursor| {
                    if self.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
                        return Err(ErrorKind::Interrupted.into());
                    }
                    next_paid_child_v1(&self.db, cert, cursor)
                },
                |child| {
                    let status = self
                        .statuses_store
                        .try_read()
                        .ok_or_else(|| pending("GC2 status changing"))?
                        .get(child)
                        .optional()
                        .map_err(reader_store_io_error)?;
                    if status != Some(StatusUTXOValid) {
                        return Ok(None);
                    }
                    let link = self.gc2_accepted_link_inner_checked_v1(child)?;
                    if link.parent() != cert {
                        return Ok(None);
                    }
                    let owner = self.palw_certificate_state_v1(child, restore)?;
                    let source = owner.state().gc2_retained_gate_c_release(cert)?;
                    let found = if source.is_some() {
                        Some((self.gc2_observed_from_state_v1(owner.state(), profile, original, frame)?, child))
                    } else {
                        None
                    };
                    self.check_palw_historical_state_v1(&owner)?;
                    Ok(found)
                },
            );
            let page = self.check_palw_historical_view_v1(&view).and(page);
            if let Some(rows) = guard.as_mut() {
                finish(&mut rows[0], after, &page, Instant::now());
            }
            match page? {
                Page::Found(value) => return Ok(value),
                Page::Exhausted => {
                    return Err(pending("GC2 paid certificate acceptance not available on retained native branches"));
                }
                Page::Continue if restore.is_some() => std::thread::yield_now(),
                Page::Continue => {
                    self.request_gc2_resolution();
                    return Err(Error::new(ErrorKind::WouldBlock, super::super::gc2_history_checked_v1::HistoricalPathTooLong));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn search(id: u64) -> Search {
        let h = Hash64::from_u64_word;
        Search { view: ChainHistoryScopeV1 { import_epoch: 8, pruning_point: h(4) }, profile: h(5), original: h(6), cert: h(10 + id) }
    }

    #[test]
    fn gc2_paid_five_rotating_searches_preserve_every_checked_child_and_release_on_completion() {
        let mut rows: Slots = Default::default();
        let now = Instant::now();
        let mut visits = [0u8; 5];
        let mut deferred = 0;
        for _ in 0..20 {
            for (id, count) in visits.iter_mut().enumerate() {
                if *count == 9 {
                    continue;
                }
                let mut after = match claim(&mut rows, search(id as u64), now) {
                    Ok(cursor) => cursor,
                    Err(error) => {
                        assert_eq!(Wait::classify(&error), Some(Wait::Memory));
                        assert!(!history_continues(&error));
                        deferred += 1;
                        continue;
                    }
                };
                let page = advance(
                    &mut after,
                    1,
                    |at| {
                        let n = at.map_or(1, |key| key[0] + 1);
                        assert_eq!(n, *count + 1);
                        *count = n;
                        Ok(Some(([n; ELEMENT], Hash64::from_u64_word(n.into()))))
                    },
                    |child| Ok((child == Hash64::from_u64_word(9)).then_some(())),
                );
                finish(&mut rows[0], after, &page, now);
                assert_eq!(rows[0].is_none(), *count == 9);
            }
        }
        assert!(deferred > 0);
        assert_eq!(visits, [9; 5]);
        assert!(rows.iter().all(Option::is_none));
    }

    #[test]
    fn gc2_paid_nested_replay_renews_only_verified_work_and_resets_changed_scope() {
        let mut rows: Slots = Default::default();
        let now = Instant::now();
        let key = search(1);
        let at = Some([4; ELEMENT]);
        assert_eq!(claim(&mut rows, key, now).unwrap(), None);
        finish(&mut rows[0], at, &Ok(Page::<()>::Continue), now);
        let later = now + Duration::from_secs(1);
        let pending_child = Error::new(ErrorKind::WouldBlock, super::super::super::gc2_history_checked_v1::HistoricalPathTooLong);
        assert_eq!(claim(&mut rows, key, later).unwrap(), at);
        finish::<()>(&mut rows[0], at, &Err(pending_child), later);
        assert!(!rows[0].as_ref().unwrap().stalled);
        for kind in [ErrorKind::StorageFull, ErrorKind::OutOfMemory] {
            finish::<()>(&mut rows[0], at, &Err(Error::from(kind)), later);
            assert_eq!(claim(&mut rows, key, later).unwrap(), at);
        }
        assert_eq!(claim(&mut rows, key, now + IDLE).unwrap(), at);
        finish::<()>(&mut rows[0], at, &Err(pending("missing child")), now + IDLE);
        assert!(rows[0].as_ref().unwrap().stalled);
        assert_eq!(claim(&mut rows, key, later + IDLE).unwrap(), None);
        let mut prior = key;
        let mut epoch = key;
        epoch.view.import_epoch += 1;
        let mut pruning = epoch;
        pruning.view.pruning_point = Hash64::from_u64_word(8);
        for next in [epoch, pruning, Search { profile: Hash64::from_u64_word(99), ..pruning }] {
            finish(&mut rows[0], at, &Ok(Page::<()>::Continue), later + IDLE);
            assert_eq!(claim(&mut rows, next, later + IDLE).unwrap(), None);
            assert!(rows.iter().flatten().all(|r| r.search != prior));
            prior = next;
        }
        finish(&mut rows[0], None, &Ok(Page::<()>::Exhausted), later + IDLE);
        assert!(rows.iter().all(Option::is_none));
    }

    #[test]
    fn gc2_paid_child_pages_revisit_only_the_blocked_child_before_late_payment() {
        let mut after = None;
        let mut blocked = true;
        let mut visits = Vec::new();
        let read = |at: Option<Position>| {
            let next = at.map_or(1, |key| key[0] + 1);
            Ok((next <= 12).then_some(([next; ELEMENT], Hash64::from_u64_word(u64::from(next)))))
        };
        for _ in 0..16 {
            let page = advance(&mut after, 1, read, |child| {
                let n = child.to_le_u64()[7];
                visits.push(n);
                if n == 7 && blocked {
                    blocked = false;
                    return Err(pending("waiting for child state"));
                }
                Ok((n == 11).then_some(n))
            });
            match page {
                Ok(Page::Found(11)) => break,
                Ok(Page::Continue) => (),
                Err(error) if error.kind() == ErrorKind::WouldBlock => assert_eq!(after, Some([6; ELEMENT])),
                _ => panic!("lost paid child after page boundary"),
            }
        }
        assert_eq!(visits, [1, 2, 3, 4, 5, 6, 7, 7, 8, 9, 10, 11]);
        assert!(matches!(advance(&mut after, 3, read, |_| Ok(None::<()>)), Ok(Page::Exhausted)));
    }

    #[test]
    fn gc2_paid_children_page_actual_level_zero_set_keys_and_reject_raw_hash_suffixes() {
        use crate::model::stores::children::DbChildrenStore;
        use kaspa_database::{
            create_temp_db,
            prelude::{CachePolicy, ConnBuilder, DbKey},
        };
        use rocksdb::WriteBatch;
        let h = Hash64::from_u64_word;
        let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
        let store = DbChildrenStore::new(db.clone(), 0, CachePolicy::Count(4));
        let mut batch = WriteBatch::default();
        for (parent, child) in [(1, 4), (1, 2), (2, 7), (1, 3)] {
            store.insert_batch(&mut batch, h(parent), h(child)).unwrap();
        }
        db.write(batch).unwrap();
        let mut after = None;
        for n in 2..=4 {
            let (position, child) = next_paid_child_v1(&db, h(1), after).unwrap().unwrap();
            assert_eq!(child, h(n));
            assert_eq!(bincode::serialize(&child).unwrap(), position.as_slice());
            after = Some(position);
        }
        assert!(next_paid_child_v1(&db, h(1), after).unwrap().is_none());
        let bad_key = DbKey::new_with_bucket(store.prefix(), h(3), h(9));
        db.put(bad_key.as_ref(), []).unwrap();
        assert_eq!(next_paid_child_v1(&db, h(3), None).unwrap_err().kind(), ErrorKind::InvalidData);
    }
}
