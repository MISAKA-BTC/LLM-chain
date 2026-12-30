//! W11 ordinary IBD. Header responses, body responses and DoneHeaders share
//! one route. Delay the page ACK while reopening earlier bodies and the
//! control original. Never submit a control header to the header-only path.
use super::*;
use kaspa_consensus_core::{
    blockstatus::BlockStatus, hashing, header::GC2_HEADER_VERSION, palw_tb1::carriage_block, pow_layer0::POW_ALGO_ID_TB1_CONTROL_V1,
};
use kaspa_p2p_lib::{common::DEFAULT_TIMEOUT, pb::RequestNextHeadersMessage};

fn parent_of_control(header: &Header) -> Result<Option<BlockHash>, ProtocolError> {
    if header.pow_algo_id != POW_ALGO_ID_TB1_CONTROL_V1 {
        return Ok(None);
    }
    let parent = header.gc2_extension.security_parent;
    if header.version != GC2_HEADER_VERSION
        || header.check_gc2_extension_shape().is_err()
        || carriage_block::decode(&header.palw_commitment).is_err()
        || header.direct_parents() != [parent]
        || parent == header.hash
        || hashing::header::hash(header) != header.hash
    {
        return Err(ProtocolError::Other("invalid TB1 control header or security parent"));
    }
    Ok(Some(parent))
}

pub(super) fn check_delivery(header: &Header, block: &Block) -> Result<(), ProtocolError> {
    if block.header.as_ref() != header || !(2..=3).contains(&block.transactions.len()) || !block.evm_payload.is_empty() {
        return Err(ProtocolError::Other("IBD control body does not match the requested TB1 header or frame"));
    }
    Ok(())
}

fn pending(reason: String) -> ProtocolError {
    ConsensusError::History(HistoryReadV1::Unavailable, reason).into()
}

// Native admission can lose a local parent during the full block's
// historical read. Preserve typed history errors and never send a Reject
// for native capacity holds, even if the route cannot be reused.
fn control_error(error: ProtocolError) -> ProtocolError {
    if error.is_local_native_resource_unavailable() && error.can_send_outgoing_message() { pending(error.to_string()) } else { error }
}

fn require_parent(parent: BlockHash, status: Option<BlockStatus>) -> Result<(), ProtocolError> {
    match status {
        Some(BlockStatus::StatusUTXOValid) => Ok(()),
        Some(BlockStatus::StatusInvalid) => Err(ProtocolError::Other("TB1 control has an invalid parent")),
        _ => Err(pending(format!("TB1 control awaits UTXO validation of {parent}"))),
    }
}

async fn verify_endpoint(consensus: &ConsensusProxy, parent: BlockHash) -> Result<(), ProtocolError> {
    require_parent(parent, import_context_status(consensus, parent).await?)?;
    // A zero-edge GC2 read checks the accepted endpoint, including its
    // persisted parent and order. Do not require the local virtual tip.
    consensus
        .clone()
        .spawn_blocking(move |api| {
            let accepted = api
                .palw_gc2_checked_ancestor_v1(parent, parent)
                .map_err(|e| ConsensusError::History(api.history_read_kind_v1(&e), format!("TB1 control parent {parent}: {e}")))?;
            if !accepted {
                return Err(pending(format!("TB1 control awaits accepted GC2 parent {parent}")));
            }
            Ok(())
        })
        .await
}

impl IbdFlow {
    pub(super) async fn sync_control_range(
        &mut self,
        consensus: &ConsensusProxy,
        mut progress: ProgressReporter,
    ) -> Result<(), ProtocolError> {
        self.control_range_open = true;
        let mut order = ParentFirstHeaders::new();
        loop {
            let message = tokio::time::timeout(DEFAULT_TIMEOUT, self.incoming_route.recv())
                .await
                .map_err(|_| ProtocolError::Timeout(DEFAULT_TIMEOUT))?
                .ok_or(ProtocolError::ConnectionClosed)?;
            let chunk: HeadersChunk = match message.payload {
                Some(Payload::BlockHeaders(payload)) if payload.block_headers.is_empty() => {
                    return Err(ProtocolError::Other("Received an empty headers message"));
                }
                Some(Payload::BlockHeaders(payload)) => Versioned(self.header_format, payload).try_into()?,
                Some(Payload::DoneHeaders(_)) => {
                    self.control_range_open = false;
                    let rest = order.drain();
                    let count = rest.len();
                    self.process_control_page(consensus, rest).await?;
                    progress.report_completion(count);
                    return Ok(());
                }
                other => {
                    return Err(ProtocolError::UnexpectedMessage(
                        stringify!(Payload::BlockHeaders | Payload::DoneHeaders),
                        other.as_ref().map(Into::into),
                    ));
                }
            };
            self.checkpoint.ready(consensus)?;
            storage_intake_open()?;
            let last = chunk.last().ok_or(ProtocolError::Other("empty decoded header page"))?;
            let (daa, timestamp) = (last.daa_score, last.timestamp);
            let ordered = order.admit(consensus, chunk).await;
            let count = ordered.len();
            if let Err(error) = self.process_control_page(consensus, ordered).await {
                if error.is_local_native_resource_unavailable() {
                    // Keep the ordinary capacity retry on a clean route. If
                    // replies remain or the bound expires, discard this route
                    // without replacing the original local hold by peer blame.
                    self.control_range_open =
                        !matches!(tokio::time::timeout(DEFAULT_TIMEOUT, self.discard_range_tail()).await, Ok(Ok(())));
                }
                return Err(error);
            }
            progress.report(count, daa, timestamp);
            self.router.enqueue(make_message!(Payload::RequestNextHeaders, RequestNextHeadersMessage {})).await?;
        }
    }

    async fn discard_range_tail(&mut self) -> Result<(), ProtocolError> {
        self.router.enqueue(make_message!(Payload::RequestNextHeaders, RequestNextHeadersMessage {})).await?;
        let mut remaining = crate::ibd::order::MAX_HELD_HEADERS;
        let mut stream = HeadersChunkStream::new(&self.router, &mut self.incoming_route, self.header_format);
        while let Some(chunk) = stream.next().await? {
            remaining = remaining.checked_sub(chunk.len()).ok_or(ProtocolError::ConnectionClosed)?;
        }
        Ok(())
    }

    pub(super) async fn process_control_page(
        &mut self,
        consensus: &ConsensusProxy,
        ordered: HeadersChunk,
    ) -> Result<(), ProtocolError> {
        self.checkpoint.ready(consensus)?;
        storage_intake_open()?;
        let mut headers = Vec::new();
        for header in ordered {
            let Some(parent) = parent_of_control(&header)? else {
                headers.push(consensus.validate_and_insert_block(Block::from_header_arc(header)).virtual_state_task);
                continue;
            };
            try_join_all(std::mem::take(&mut headers)).await?;
            self.checkpoint.ready(consensus)?;
            let status = import_context_status(consensus, parent).await?;
            if status != Some(BlockStatus::StatusHeaderOnly) {
                require_parent(parent, status)?;
            }
            // Do not move the active sink with a prefix that would have
            // failed the ordinary node-side checkpoint checks.
            if !self.ctx.config.ibd_checkpoints.is_empty() {
                let prefix = import_context_header(consensus, parent).await?;
                self.check_synced_chain_against_checkpoints(consensus, parent, &prefix).await?;
            }
            if status == Some(BlockStatus::StatusHeaderOnly) {
                self.sync_missing_block_bodies(consensus, parent).await?;
            }
            self.checkpoint.ready(consensus)?;
            verify_endpoint(consensus, parent).await?;
            self.checkpoint.ready(consensus)?;
            // Even when compact bodies were negotiated, this header is
            // deliberately absent from the header store. Request exactly
            // one full block and compare all announced header fields.
            let batch = self.queue_block_processing_chunk_full_block(consensus, &[header.hash], Some(&header)).await?;
            try_join_all(batch.jobs).await.map_err(ProtocolError::from).map_err(control_error)?;
            self.checkpoint.ready(consensus)?;
        }
        try_join_all(headers).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        api::ConsensusApi,
        palw_tb1::carriage::{Proof, TimeVote},
    };
    use kaspa_consensusmanager::{ConsensusInstance, SessionLock};
    use std::io;

    fn h(id: u64) -> BlockHash {
        BlockHash::from_u64_word(id)
    }

    fn announcement() -> Header {
        let mut header = Header::from_precomputed_hash(h(2), vec![h(1)]);
        header.pow_algo_id = POW_ALGO_ID_TB1_CONTROL_V1;
        header.version = GC2_HEADER_VERSION;
        header.gc2_extension.security_parent = h(1);
        header.gc2_extension.contract_id = h(3);
        header.gc2_extension.ordered_acceptance_root = h(4);
        let proof = Proof {
            votes: std::array::from_fn(|i| TimeVote { seat: i as u8, time_ms: 100, signature: [1; 4627] }),
            signature: [2; 4627],
        };
        header.palw_commitment = [carriage_block::MAGIC.as_slice(), &borsh::to_vec(&proof).unwrap()].concat();
        header.try_finalize().unwrap();
        header
    }

    #[test]
    fn only_the_announced_single_parent_can_trigger_control_download() {
        let ordinary = Header::from_precomputed_hash(h(2), vec![h(1)]);
        assert_eq!(parent_of_control(&ordinary).unwrap(), None);
        let mut header = announcement();
        assert_eq!(parent_of_control(&header).unwrap(), Some(h(1)));
        header.gc2_extension.security_parent = h(7);
        header.try_finalize().unwrap();
        assert!(parent_of_control(&header).is_err());
        let mut header = announcement();
        header.palw_commitment.pop();
        header.try_finalize().unwrap();
        assert!(parent_of_control(&header).is_err());
        let mut header = announcement();
        header.hash = h(5);
        assert!(parent_of_control(&header).is_err());
    }

    #[test]
    fn control_delivery_checks_the_entire_header_and_body_shape_before_consensus() {
        let header = announcement();
        let body = |n| Block::new(header.clone(), vec![Transaction::default(); n]);
        for n in 0..=4 {
            assert_eq!(check_delivery(&header, &body(n)).is_ok(), (2..=3).contains(&n));
        }
        let mut changed = header.clone();
        changed.nonce += 1;
        assert!(check_delivery(&changed, &body(2)).is_err());
    }

    #[test]
    fn pending_is_local_not_a_reject() {
        use BlockStatus::*;
        for status in [None, Some(StatusHeaderOnly), Some(StatusUTXOPendingVerification), Some(StatusDisqualifiedFromChain)] {
            let error = require_parent(h(1), status).unwrap_err();
            assert!(error.is_local_native_resource_unavailable());
            assert!(!error.can_send_outgoing_message());
        }
        assert!(!require_parent(h(1), Some(StatusInvalid)).unwrap_err().is_local_native_resource_unavailable());
    }

    struct Endpoint(Result<bool, io::ErrorKind>);

    impl ConsensusApi for Endpoint {
        fn get_block_status(&self, hash: BlockHash) -> Option<BlockStatus> {
            assert_eq!(hash, h(1));
            Some(BlockStatus::StatusUTXOValid)
        }
        fn palw_gc2_checked_ancestor_v1(&self, low: BlockHash, high: BlockHash) -> io::Result<bool> {
            assert_eq!((low, high), (h(1), h(1)));
            self.0.map_err(io::Error::from)
        }
    }

    #[tokio::test]
    async fn a_valid_utxo_status_alone_never_proves_an_accepted_gc2_parent() {
        let session = |result| ConsensusInstance::new(SessionLock::new(), Arc::new(Endpoint(result))).unguarded_session();
        verify_endpoint(&session(Ok(true)), h(1)).await.unwrap();
        for result in [Ok(false), Err(io::ErrorKind::WouldBlock)] {
            let error = verify_endpoint(&session(result), h(1)).await.unwrap_err();
            assert!(error.is_local_native_resource_unavailable());
            assert!(!error.can_send_outgoing_message());
        }
        let error = verify_endpoint(&session(Err(io::ErrorKind::InvalidData)), h(1)).await.unwrap_err();
        assert_eq!(local_history(&error), Some(HistoryReadV1::InvalidData));
    }
}
