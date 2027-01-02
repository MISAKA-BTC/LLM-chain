use super::IBD_BATCH_SIZE;
use kaspa_consensus_core::{BlockHash, header::Header};
use kaspa_consensusmanager::ConsensusProxy;
use kaspa_p2p_lib::common::ProtocolError;
use std::sync::Arc;

/// Called after enqueue, while the peer can already send the bodies. Only immutable
/// headers from this session's progress bounds are reused. No status or body is cached.
/// Keep the exact request order (including duplicates) and stop at the first local error.
pub(super) async fn compact_headers(
    consensus: &ConsensusProxy,
    chunk: &[BlockHash],
    endpoints: &[Arc<Header>],
) -> Result<Vec<Arc<Header>>, ProtocolError> {
    assert!(chunk.len() <= IBD_BATCH_SIZE);
    let hashes = chunk.to_vec();
    let endpoints = endpoints.to_vec();
    consensus
        .clone()
        .spawn_blocking(move |c| {
            hashes
                .into_iter()
                .map(|hash| {
                    if let Some(header) = endpoints.iter().find(|h| h.hash == hash) {
                        return Ok(header.clone());
                    }
                    let header = c.get_header(hash).map_err(|err| {
                        ProtocolError::OtherOwned(format!("syncee inconsistency: missing block header for {hash}, err: {err}"))
                    })?;
                    if header.hash != hash {
                        return Err(ProtocolError::OtherOwned(format!("syncee inconsistency: wrong block header for {hash}")));
                    }
                    Ok(header)
                })
                .collect()
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        api::ConsensusApi,
        errors::consensus::{ConsensusError, ConsensusResult},
    };
    use kaspa_consensusmanager::{ConsensusInstance, SessionLock};
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Instant,
    };

    struct Headers {
        reads: AtomicUsize,
        missing: Option<BlockHash>,
    }

    impl ConsensusApi for Headers {
        fn get_header(&self, hash: BlockHash) -> ConsensusResult<Arc<Header>> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            if self.missing == Some(hash) {
                return Err(ConsensusError::HeaderNotFound(hash));
            }
            Ok(Arc::new(Header::from_precomputed_hash(hash, vec![])))
        }
    }

    fn session(missing: Option<BlockHash>) -> (ConsensusProxy, Arc<Headers>) {
        let headers = Arc::new(Headers { reads: AtomicUsize::new(0), missing });
        let instance = ConsensusInstance::new(SessionLock::new(), headers.clone());
        (instance.unguarded_session(), headers)
    }

    #[tokio::test]
    async fn preserves_request_order_and_reuses_only_matching_progress_headers() {
        let (proxy, db) = session(None);
        let hashes = [4, 3, 4, 1].map(BlockHash::from_u64_word);
        let endpoints = [proxy.async_get_header(hashes[0]).await.unwrap(), proxy.async_get_header(hashes[3]).await.unwrap()];
        let headers = compact_headers(&proxy, &hashes, &endpoints).await.unwrap();
        assert_eq!(headers.iter().map(|h| h.hash).collect::<Vec<_>>(), hashes);
        assert!(Arc::ptr_eq(&headers[2], &endpoints[0]));
        assert_eq!(db.reads.load(Ordering::Relaxed), 3);
        let trusted = compact_headers(&proxy, &hashes, &[]).await.unwrap();
        assert_eq!(trusted.iter().map(|h| h.hash).collect::<Vec<_>>(), hashes);
        assert_eq!(db.reads.load(Ordering::Relaxed), 7);
    }

    #[tokio::test]
    async fn local_gap_stops_the_batch_without_shifting_body_assignments() {
        let hashes = [5, 2, 6].map(BlockHash::from_u64_word);
        let (proxy, db) = session(Some(hashes[1]));
        let err = compact_headers(&proxy, &hashes, &[]).await.unwrap_err();
        assert!(matches!(err, ProtocolError::OtherOwned(msg) if msg.contains(&hashes[1].to_string())));
        assert_eq!(db.reads.load(Ordering::Relaxed), 2);
    }

    /// Same Tokio dispatcher and session as production, synthetic header source.
    /// Measures scheduling overhead only, excluding RocksDB, the network and validation.
    #[tokio::test]
    #[ignore = "manual compact IBD scheduling benchmark"]
    async fn compare_compact_header_dispatch() {
        let (proxy, db) = session(None);
        let hashes: Vec<_> = (1..=IBD_BATCH_SIZE as u64).map(BlockHash::from_u64_word).collect();
        let mut samples = [Vec::new(), Vec::new()];
        for round in 0..=100 {
            for lane in [round % 2, 1 - round % 2] {
                let batched = lane == 1;
                db.reads.store(0, Ordering::Relaxed);
                let start = Instant::now();
                let headers = if batched {
                    compact_headers(&proxy, &hashes, &[]).await.unwrap()
                } else {
                    let mut headers = Vec::with_capacity(hashes.len());
                    for &hash in &hashes {
                        headers.push(proxy.async_get_header(hash).await.unwrap());
                    }
                    headers
                };
                assert!(headers.iter().map(|h| h.hash).eq(hashes.iter().copied()));
                let elapsed = start.elapsed();
                assert_eq!(db.reads.load(Ordering::Relaxed), hashes.len());
                if round != 0 {
                    samples[lane].push(elapsed.as_nanos());
                }
            }
        }
        for (variant, times) in ["serial", "batched"].into_iter().zip(&mut samples) {
            times.sort_unstable();
            eprintln!(
                "compact_ibd variant={variant} headers={} samples={} p50_ns={} p95_ns={} p99_ns={}",
                hashes.len(),
                times.len(),
                times[49],
                times[94],
                times[98]
            );
        }
    }
}
