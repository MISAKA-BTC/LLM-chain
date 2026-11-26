use kaspa_consensus_core::{Hash64, api::ConsensusApi, palw_model_market_v1::moe2::award_reference::Moe2AwardReference};
use std::io;

pub(super) fn material_reply_reference(
    native: &dyn ConsensusApi,
    request: Hash64,
    original: Hash64,
    attempt: [u8; 32],
    original_block: impl FnOnce() -> io::Result<Option<Hash64>>,
) -> io::Result<Moe2AwardReference> {
    // Request admission checked the complete reference against the accepted Original.
    // Only absence of the request body permits reading that second authenticated source.
    let source = match native.get_block(request) {
        Ok(block) => verify_accepted_block(block, request)?,
        Err(
            kaspa_consensus_core::errors::consensus::ConsensusError::BlockNotFound(_)
            | kaspa_consensus_core::errors::consensus::ConsensusError::MissingData(_),
        ) => {
            let block = original_block()?.ok_or(io::ErrorKind::WouldBlock)?;
            read_accepted_block(native, block)?
        }
        Err(e) => return Err(io::Error::other(e)),
    };
    let reference = Moe2AwardReference::from_transactions(source.transactions.iter())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.reason()))?;
    if reference.claim != original || reference.attempt != attempt {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "QF1 request reference differs from its selected material case"));
    }
    Ok(reference)
}

pub(crate) fn read_accepted_block(native: &dyn ConsensusApi, hash: Hash64) -> io::Result<kaspa_consensus_core::block::Block> {
    use kaspa_consensus_core::errors::consensus::ConsensusError;
    let block = native.get_block(hash).map_err(|e| match e {
        ConsensusError::BlockNotFound(_) | ConsensusError::MissingData(_) => io::Error::new(io::ErrorKind::WouldBlock, e),
        other => io::Error::other(other),
    })?;
    verify_accepted_block(block, hash)
}

fn verify_accepted_block(block: kaspa_consensus_core::block::Block, hash: Hash64) -> io::Result<kaspa_consensus_core::block::Block> {
    use kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::{Decode, Resource};
    kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, hash).map_err(|error| match error {
        Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why),
        Decode(()) => io::Error::new(io::ErrorKind::InvalidData, "QF1 retained history differs from the accepted block"),
    })?;
    Ok(block)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        block::Block,
        errors::consensus::{ConsensusError, ConsensusResult},
        header::Header,
        merkle::calc_hash_merkle_root,
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::Transaction,
    };
    struct Bodies(Vec<Block>);
    impl ConsensusApi for Bodies {
        fn get_block(&self, hash: Hash64) -> ConsensusResult<Block> {
            self.0.iter().find(|b| b.hash() == hash).cloned().ok_or(ConsensusError::BlockNotFound(hash))
        }
    }
    fn block(parent: Hash64, reference: Moe2AwardReference) -> Block {
        let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, reference.encode().to_vec());
        let mut header = Header::from_precomputed_hash(Default::default(), vec![parent]);
        header.hash_merkle_root = calc_hash_merkle_root([&tx].into_iter());
        header.finalize();
        Block::new(header, vec![tx])
    }
    #[test]
    fn recovers_only_from_the_indexed_accepted_original_after_request_pruning() {
        let id = Hash64::from_u64_word;
        let reference = Moe2AwardReference { claim: id(1), attempt: [2; 32], close: id(3), slot: 4, reservation: id(5) };
        let original = block(id(6), reference);
        let request = block(original.hash(), reference);
        let indexed = original.hash();
        let selected = || Ok(Some(indexed));
        let read = |source: &Bodies| material_reply_reference(source, request.hash(), reference.claim, reference.attempt, selected);
        assert_eq!(read(&Bodies(vec![original.clone()])).unwrap(), reference);
        assert_eq!(read(&Bodies(vec![])).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(
            material_reply_reference(&Bodies(vec![request.clone()]), request.hash(), reference.claim, reference.attempt, || panic!(
                "request was sufficient"
            ))
            .unwrap(),
            reference
        );
        let mut corrupt = request.clone();
        corrupt.transactions = Default::default();
        assert_eq!(read(&Bodies(vec![corrupt, original.clone()])).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(
            material_reply_reference(&Bodies(vec![original]), request.hash(), reference.claim, [0; 32], selected).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
