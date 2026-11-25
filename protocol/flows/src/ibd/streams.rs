//!
//! Logical stream abstractions used throughout the IBD negotiation protocols
//!

use kaspa_consensus_core::{
    BlockHash,
    header::Header,
    tx::{TransactionOutpoint, UtxoEntry},
};
use kaspa_core::{debug, info};
use kaspa_p2p_lib::{
    IncomingRoute, Router,
    common::{DEFAULT_TIMEOUT, ProtocolError},
    convert::{header::HeaderFormat, header::Versioned, model::trusted::TrustedDataEntry},
    make_message,
    pb::{
        RequestNextHeadersMessage, RequestNextPruningPointAndItsAnticoneBlocksMessage, RequestNextPruningPointUtxoSetChunkMessage,
        kaspad_message::Payload,
    },
};
use std::sync::Arc;
use tokio::time::timeout;

pub const IBD_BATCH_SIZE: usize = 99;

/// Upper bound on the number of hashes a peer may put in a SINGLE inbound block/body
/// request (RequestRelayBlocks / RequestIbdBlocks / RequestBlockBodies). Honest senders
/// ask for 1 (block relay, flow.rs) or chunk at [`IBD_BATCH_SIZE`] (99); a larger count
/// is a malicious amplification attempt (one frame → N DB reads + N responses), so the
/// receiver rejects it with a `ProtocolError` (which disconnects the peer). Kept a margin
/// above `IBD_BATCH_SIZE` for cross-version batching variance.
pub const MAX_REQUEST_HASHES: usize = 128;

pub struct TrustedEntryStream<'a, 'b> {
    router: &'a Router,
    incoming_route: &'b mut IncomingRoute,
    header_format: HeaderFormat,
    i: usize,
}

impl<'a, 'b> TrustedEntryStream<'a, 'b> {
    pub fn new(router: &'a Router, incoming_route: &'b mut IncomingRoute, header_format: HeaderFormat) -> Self {
        Self { router, incoming_route, header_format, i: 0 }
    }

    pub async fn next(&mut self) -> Result<Option<TrustedDataEntry>, ProtocolError> {
        let res = match timeout(DEFAULT_TIMEOUT, self.incoming_route.recv()).await {
            Ok(op) => {
                if let Some(msg) = op {
                    match msg.payload {
                        Some(Payload::BlockWithTrustedDataV4(payload)) => {
                            let entry: TrustedDataEntry = Versioned(self.header_format, payload).try_into()?;
                            if entry.block.is_header_only() {
                                Err(ProtocolError::OtherOwned(format!("trusted entry block {} is header only", entry.block.hash())))
                            } else {
                                // Bridge audit BR-1: the id does not cover the payload bytes.
                                crate::evm_payload_delivery::check_delivered_evm_payload(&entry.block).map(|()| Some(entry))
                            }
                        }
                        Some(Payload::DoneBlocksWithTrustedData(_)) => {
                            debug!("trusted entry stream completed after {} items", self.i);
                            Ok(None)
                        }
                        _ => Err(ProtocolError::UnexpectedMessage(
                            stringify!(Payload::BlockWithTrustedDataV4 | Payload::DoneBlocksWithTrustedData),
                            msg.payload.as_ref().map(|v| v.into()),
                        )),
                    }
                } else {
                    Err(ProtocolError::ConnectionClosed)
                }
            }
            Err(_) => Err(ProtocolError::Timeout(DEFAULT_TIMEOUT)),
        };

        // Request the next batch only if the stream is still live
        if let Ok(Some(_)) = res {
            self.i += 1;
            if self.i.is_multiple_of(IBD_BATCH_SIZE) {
                info!("Downloaded {} blocks from the pruning point anticone", self.i - 1);
                self.router
                    .enqueue(make_message!(
                        Payload::RequestNextPruningPointAndItsAnticoneBlocks,
                        RequestNextPruningPointAndItsAnticoneBlocksMessage {}
                    ))
                    .await?;
            }
        }

        res
    }
}

/// A chunk of headers
pub type HeadersChunk = Vec<Arc<Header>>;

pub struct HeadersChunkStream<'a, 'b> {
    router: &'a Router,
    incoming_route: &'b mut IncomingRoute,
    header_format: HeaderFormat,
    i: usize,
}

impl<'a, 'b> HeadersChunkStream<'a, 'b> {
    pub fn new(router: &'a Router, incoming_route: &'b mut IncomingRoute, header_format: HeaderFormat) -> Self {
        Self { router, incoming_route, header_format, i: 0 }
    }

    pub async fn next(&mut self) -> Result<Option<HeadersChunk>, ProtocolError> {
        let res = match timeout(DEFAULT_TIMEOUT, self.incoming_route.recv()).await {
            Ok(op) => {
                if let Some(msg) = op {
                    match msg.payload {
                        Some(Payload::BlockHeaders(payload)) => {
                            if payload.block_headers.is_empty() {
                                // The syncer should have sent a done message if the search completed, and not an empty list
                                Err(ProtocolError::Other("Received an empty headers message"))
                            } else {
                                Ok(Some(Versioned(self.header_format, payload).try_into()?))
                            }
                        }
                        Some(Payload::DoneHeaders(_)) => {
                            debug!("headers chunk stream completed after {} chunks", self.i);
                            Ok(None)
                        }
                        _ => Err(ProtocolError::UnexpectedMessage(
                            stringify!(Payload::BlockHeaders | Payload::DoneHeaders),
                            msg.payload.as_ref().map(|v| v.into()),
                        )),
                    }
                } else {
                    Err(ProtocolError::ConnectionClosed)
                }
            }
            Err(_) => Err(ProtocolError::Timeout(DEFAULT_TIMEOUT)),
        };

        // Request the next batch only if the stream is still live
        if let Ok(Some(_)) = res {
            self.i += 1;
            self.router.enqueue(make_message!(Payload::RequestNextHeaders, RequestNextHeadersMessage {})).await?;
        }

        res
    }
}

/// A chunk of UTXOs
pub type UtxosetChunk = Vec<(TransactionOutpoint, UtxoEntry)>;

pub struct PruningPointUtxosetChunkStream<'a, 'b> {
    router: &'a Router,
    incoming_route: &'b mut IncomingRoute,
    i: usize, // Chunk index
    utxo_count: usize,
}

impl<'a, 'b> PruningPointUtxosetChunkStream<'a, 'b> {
    pub fn new(router: &'a Router, incoming_route: &'b mut IncomingRoute) -> Self {
        Self { router, incoming_route, i: 0, utxo_count: 0 }
    }

    pub async fn next(&mut self, pruning_point: BlockHash) -> Result<Option<UtxosetChunk>, ProtocolError> {
        let Some(chunk) = receive_utxo_chunk(self.incoming_route, pruning_point).await? else {
            info!("Finished receiving the UTXO set. Total UTXOs: {}", self.utxo_count);
            return Ok(None);
        };
        self.i += 1;
        self.utxo_count += chunk.len();
        if self.i.is_multiple_of(IBD_BATCH_SIZE) {
            info!("Received {} UTXO set chunks so far, totaling in {} UTXOs", self.i, self.utxo_count);
            self.router
                .enqueue(make_message!(Payload::RequestNextPruningPointUtxoSetChunk, RequestNextPruningPointUtxoSetChunkMessage {}))
                .await?;
        }
        Ok(Some(chunk))
    }
}

async fn receive_utxo_chunk(route: &mut IncomingRoute, pruning_point: BlockHash) -> Result<Option<UtxosetChunk>, ProtocolError> {
    let msg = timeout(DEFAULT_TIMEOUT, route.recv())
        .await
        .map_err(|_| ProtocolError::Timeout(DEFAULT_TIMEOUT))?
        .ok_or(ProtocolError::ConnectionClosed)?;
    match msg.payload {
        Some(Payload::PruningPointUtxoSetChunk(payload)) => Ok(Some(payload.try_into()?)),
        Some(Payload::DonePruningPointUtxoSetChunks(_)) => Ok(None),
        Some(Payload::UnexpectedPruningPoint(_)) => {
            // The donor no longer serves this generation. Close this route and
            // apply the same bounded recovery as for an unavailable PALW snapshot.
            Err(ProtocolError::PruningSidecarUnavailable("UTXO set", pruning_point.to_string()))
        }
        other => Err(ProtocolError::UnexpectedMessage(
            stringify!(Payload::PruningPointUtxoSetChunk | Payload::DonePruningPointUtxoSetChunks | Payload::UnexpectedPruningPoint),
            other.as_ref().map(|v| v.into()),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_p2p_lib::pb::{PruningPointUtxoSetChunkMessage, UnexpectedPruningPointMessage};

    #[tokio::test]
    async fn utxo_stream_reports_generation_loss_after_chunk() {
        let point = BlockHash::from_u64_word(42);
        let (tx, rx) = tokio::sync::mpsc::channel(2);
        let mut route = IncomingRoute::new(rx);
        let outpoint = TransactionOutpoint::new(BlockHash::default(), 7);
        let entry = UtxoEntry::new(25, Default::default(), 13, false);
        let chunk = PruningPointUtxoSetChunkMessage { outpoint_and_utxo_entry_pairs: vec![(&outpoint, &entry).into()] };
        tx.send(make_message!(Payload::PruningPointUtxoSetChunk, chunk)).await.unwrap();
        tx.send(make_message!(Payload::UnexpectedPruningPoint, UnexpectedPruningPointMessage {})).await.unwrap();
        assert_eq!(receive_utxo_chunk(&mut route, point).await.unwrap(), Some(vec![(outpoint, entry)]));
        assert!(matches!(receive_utxo_chunk(&mut route, point).await,
            Err(ProtocolError::PruningSidecarUnavailable("UTXO set", hash)) if hash == point.to_string()));
    }
}
