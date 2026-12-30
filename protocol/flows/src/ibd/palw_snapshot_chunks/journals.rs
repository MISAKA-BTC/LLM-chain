//! A continuation is only accepted on the same primary snapshot, with an
//! explicit root and no additional codec, fees or nested continuation.
use super::*;
use kaspa_p2p_lib::pb::PruningPointPalwStateMessage;

impl IbdFlow {
    pub(super) async fn request_palw_chunk_v2(
        &mut self,
        consensus: &ConsensusProxy,
        request: RequestPruningPointPalwStateMessage,
    ) -> Result<PruningPointPalwStateMessage, ProtocolError> {
        let timeout = Duration::from_secs(if request.chunk_index == 0 && request.snapshot_root.is_empty() { 600 } else { 30 });
        self.checkpoint.ready(consensus)?;
        self.router.enqueue(make_message!(Payload::RequestPruningPointPalwState, request)).await?;
        // A stalled continuation may be retried on another peer while the original
        // immutable receiver is still within its total 600-second lease.
        let payload = match tokio::time::timeout(timeout, self.incoming_route.recv()).await {
            Ok(Some(message)) => message.payload,
            Ok(None) => return Err(ProtocolError::ConnectionClosed),
            Err(_) => return Err(ProtocolError::Timeout(timeout)),
        };
        self.checkpoint.ready(consensus)?;
        let msg = match payload {
            Some(Payload::PruningPointPalwRowStream(_)) => {
                return Err(ProtocolError::Other("row generations require bounded codec2 chunk replies"));
            }
            Some(Payload::PruningPointPalwState(msg)) => msg,
            other => {
                return Err(ProtocolError::UnexpectedMessage(
                    "PruningPointPalwState or PruningPointPalwRowStream",
                    other.as_ref().map(Into::into),
                ));
            }
        };
        Ok(msg)
    }

    pub(super) async fn receive_pruning_journals_v2(
        &mut self,
        consensus: &ConsensusProxy,
        point: BlockHash,
        root: Hash64,
        state_bytes: u64,
        profile: Option<SnapshotCompressionV1>,
        charge_bytes: usize,
    ) -> Result<VerifiedJournals, ProtocolError> {
        let mut spill = Some(SnapshotSpill::new().map_err(|why| ProtocolError::LocalNativeResourceUnavailable(why.to_string()))?);
        let mut receiver: Option<SnapshotReceiver> = None;
        let max_chunks = crate::palw_gossip::PALW_PRUNING_STATE_MAX_BYTES.div_ceil(crate::palw_snapshot_chunks::CHUNK_BYTES);
        for index in 0..max_chunks as u32 {
            let msg = self
                .request_palw_chunk_v2(
                    consensus,
                    RequestPruningPointPalwStateMessage {
                        pruning_point_hash: Some(point.into()),
                        chunked: true,
                        include_journals: true,
                        chunk_index: index,
                        snapshot_root: root.as_byte_slice().to_vec(),
                        ..Default::default()
                    },
                )
                .await?;
            if explicit_chunk_unavailable_v1(&msg) {
                return Err(ProtocolError::PruningSidecarUnavailable("PALW assignment journals", point.to_string()));
            }
            let chunk_hash = journal_chunk(&msg, point, root, index)?;
            let extra = usize::try_from(msg.total_bytes)
                .ok()
                .and_then(|n| n.checked_add(charge_bytes))
                .ok_or(ProtocolError::Other("PALW journal length overflow"))?;
            crate::palw_snapshot_chunks::charge_extent_v2(state_bytes, profile, extra)
                .map_err(|_| ProtocolError::Other("PALW journals exceed shared snapshot limit"))?;
            let mut state = match receiver.take() {
                Some(state) => state,
                None => SnapshotReceiver::new(
                    spill.take().ok_or(ProtocolError::Other("missing journal spill"))?,
                    point,
                    root,
                    msg.total_bytes,
                    msg.chunk_count,
                )
                .map_err(|_| ProtocolError::Other("invalid PALW journal extent"))?,
            };
            let state = kaspa_consensusmanager::spawn_blocking(move || {
                state.accept(point, root, msg.total_bytes, msg.chunk_count, index, chunk_hash, &msg.palw_state)?;
                Ok::<_, NativeSnapshotDecodeErrorV1>(state)
            })
            .await
            .map_err(|e| ProtocolError::LocalNativeResourceUnavailable(e.to_string()))?
            .map_err(snapshot_failure)?;
            if state.complete() {
                return kaspa_consensusmanager::spawn_blocking(move || state.finish_journals_v2())
                    .await
                    .map_err(|e| ProtocolError::LocalNativeResourceUnavailable(e.to_string()))?
                    .map_err(snapshot_failure);
            }
            receiver = Some(state);
        }
        Err(ProtocolError::Other("incomplete PALW journal continuation"))
    }
}

fn journal_chunk(msg: &PruningPointPalwStateMessage, point: BlockHash, root: Hash64, index: u32) -> Result<Hash64, ProtocolError> {
    if !msg.found
        || !msg.chunked
        || msg.chunk_index != index
        || !msg.class_carriages.is_empty()
        || !msg.relay_charges.is_empty()
        || !msg.journal_root.is_empty()
        || msg.snapshot_codec != 0
        || !msg.snapshot_nonce.is_empty()
        || msg.decoded_bytes != 0
        || hash(&msg.snapshot_root)? != root
        || msg.pruning_point_hash.as_ref() != Some(&point.into())
    {
        return Err(ProtocolError::Other("invalid PALW journal continuation"));
    }
    hash(&msg.chunk_hash)
}

#[cfg(test)]
#[test]
fn pruning_journal_chunk_rejects_rebinding_reordering_and_nested_fee_or_root() {
    let point = Hash64::from_u64_word(2);
    let root = Hash64::from_u64_word(3);
    let mut msg = PruningPointPalwStateMessage {
        found: true,
        chunked: true,
        pruning_point_hash: Some(point.into()),
        snapshot_root: root.as_byte_slice().to_vec(),
        chunk_hash: root.as_byte_slice().to_vec(),
        ..Default::default()
    };
    assert_eq!(journal_chunk(&msg, point, root, 0).unwrap(), root);
    assert!(journal_chunk(&msg, root, root, 0).is_err());
    assert!(journal_chunk(&msg, point, point, 0).is_err());
    assert!(journal_chunk(&msg, point, root, 1).is_err());
    msg.journal_root = msg.snapshot_root.clone();
    assert!(journal_chunk(&msg, point, root, 0).is_err());
    msg.relay_charges = std::mem::take(&mut msg.journal_root);
    assert!(journal_chunk(&msg, point, root, 0).is_err());
}
