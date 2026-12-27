//! Only the local duty scheduler supplies observations. Inbound requests
//! remain cache-only, even when the registration body is available.
use super::super::duty_keys;
use super::*;
use kaspa_consensus_core::{palw_fast_worker_v1::FastCycleSnapshotV1, palw_tb1::vss_public::successor_ready::CommonVssEpoch};

fn bindings<'a, const N: usize>(
    assignment: Hash64,
    blocks: &'a [Hash64; 4],
    channels: &'a [[Hash64; N]; 4],
) -> impl Iterator<Item = Query> + 'a {
    channels.iter().enumerate().flat_map(move |(seat, keys)| {
        keys.iter().enumerate().map(move |(purpose, &commitment)| Query {
            assignment,
            seat: seat as u8,
            purpose: purpose as u8,
            commitment,
            block: blocks[seat],
        })
    })
}

impl Settings {
    pub(in super::super) fn observe_common_channels(&self, epoch: &CommonVssEpoch, import: u64, retained: bool) {
        if self.recovers_channels()
            && let Ok(mut queue) = self.queue()
        {
            let rows = bindings(epoch.assignment, &epoch.key_blocks, &epoch.channels);
            queue.prefetch.observe(import, retained, rows.filter(|row| !retained || row.purpose < 2), Instant::now());
        }
    }

    pub(in super::super) fn observe_cycle_channels(&self, snapshot: &FastCycleSnapshotV1) {
        if self.recovers_channels()
            && let Ok(mut queue) = self.queue()
        {
            let rows = bindings(snapshot.lease.lease.role_assignment, &snapshot.key_blocks, &snapshot.channel_commitments);
            queue.prefetch.observe(snapshot.import_epoch, true, rows, Instant::now());
        }
    }
}

impl Worker {
    pub(in super::super) fn prefetch_channel(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        root: &Path,
        settings: &Settings,
        duty: Option<&duty_keys::Worker>,
        additional: Option<&duty_keys::Worker>,
    ) -> io::Result<()> {
        // Never hold the scheduler lock during consensus, disk or journal reads.
        let now = Instant::now();
        let staged = [duty, additional].into_iter().flatten().any(|w| w.prepares_channels());
        let due = staged && settings.queue()?.prefetch.allow_incoming(import, now);
        let incoming = if due {
            self.incoming.select(native, tip, import, [duty, additional], now)
        } else {
            Ok(None)
        };
        // Report a bad successor independently. A fresh ordinary query still
        // verifies its own point, including when this observation was stale.
        let (incoming, observation) = match incoming {
            Ok(query) => (query, Ok(())),
            Err(error) => (None, Err(error)),
        };
        let mut queue = settings.queue()?;
        let next = queue.prefetch.next_with_incoming(import, Instant::now(), incoming);
        drop(queue);
        let Some(query) = next else { return observation };
        let result = fill(
            root,
            query,
            || query.selected(native, tip, import),
            || {
                if let Some(key) = body::read(native, tip, query)? {
                    return Ok(Some(key));
                }
                for worker in duty.into_iter().chain(additional) {
                    if let Some(key) = worker.retained_channel(query)? {
                        return Ok(Some(key));
                    }
                }
                Ok(None)
            },
        );
        settings.queue()?.prefetch.finish(query, matches!(&result, Ok(true)), Instant::now());
        result.and(observation)
    }
}

fn fill(
    root: &Path,
    query: Query,
    selected: impl Fn() -> io::Result<()>,
    source: impl FnOnce() -> io::Result<Option<[u8; KEY_BYTES]>>,
) -> io::Result<bool> {
    // A cache hit only stops speculative work. Every use still requires
    // the consumer's own selected view.
    if cached(root, query)?.is_some() {
        return Ok(true);
    }
    selected()?;
    let Some(bytes) = source()? else { return Ok(false) };
    install(root, query, &bytes, &selected)?;
    selected()?;
    timing::sample("channel_opening_prefetched_count", 1);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_tb1::common_keys::channel_commitment;
    use std::cell::Cell;

    const KEY: [u8; KEY_BYTES] = [17; KEY_BYTES];

    fn query() -> Query {
        Query {
            assignment: Hash64::from_u64_word(1),
            block: Hash64::from_u64_word(2),
            seat: 3,
            purpose: 1,
            commitment: channel_commitment(&KEY),
        }
    }

    #[test]
    fn bindings_keep_each_seats_original_registration_block_and_purpose() {
        let blocks = std::array::from_fn(|i| Hash64::from_u64_word(10 + i as u64));
        let channels: [[Hash64; 3]; 4] =
            std::array::from_fn(|i| std::array::from_fn(|p| Hash64::from_u64_word((3 * i + p + 1) as u64)));
        let rows: Vec<_> = bindings(query().assignment, &blocks, &channels).collect();
        assert_eq!(rows.len(), 12);
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(row.block, blocks[i / 3]);
            assert_eq!((row.seat, row.purpose), ((i / 3) as u8, (i % 3) as u8));
            assert_eq!(row.commitment, channels[i / 3][i % 3]);
        }
    }

    #[test]
    fn changed_view_while_reading_or_wrong_opening_cannot_populate_cache() {
        let dir = tempfile::tempdir().unwrap();
        let changed = Cell::new(false);
        assert!(
            fill(
                dir.path(),
                query(),
                || {
                    if changed.get() {
                        return Err(io::ErrorKind::WouldBlock.into());
                    }
                    Ok(())
                },
                || {
                    changed.set(true);
                    Ok(Some(KEY))
                }
            )
            .is_err()
        );
        assert!(changed.get());
        assert!(fill(dir.path(), query(), || Ok(()), || Ok(Some([1; KEY_BYTES]))).is_err());
        assert!(!fill(dir.path(), query(), || Ok(()), || Ok(None)).unwrap());
        assert_eq!(cached(dir.path(), query()).unwrap(), None);
    }

    #[test]
    fn present_or_corrupt_cache_never_starts_a_body_or_journal_read() {
        let dir = tempfile::tempdir().unwrap();
        assert!(fill(dir.path(), query(), || Ok(()), || Ok(Some(KEY))).unwrap());
        assert!(fill(dir.path(), query(), || panic!(), || panic!()).unwrap());
        let file = dir.path().join(cache_name(query()));
        std::fs::write(&file, [0; KEY_BYTES]).unwrap();
        assert!(fill(dir.path(), query(), || panic!(), || panic!()).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), vec![0; KEY_BYTES]);
    }
}
