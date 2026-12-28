use super::{KEY_BYTES, Query};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    errors::consensus::ConsensusError,
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_tb1::{common_keys::CommonDutyKeyBinding, rebootstrap::RecoveryPurpose},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use std::io;

/// A speculative read only opens the commitment already selected by Query.
pub(super) fn read(native: &dyn ConsensusApi, tip: Hash64, query: Query) -> io::Result<Option<[u8; KEY_BYTES]>> {
    registration(native, tip, query, |payload, purpose| {
        CommonDutyKeyBinding::open_selected_channel(payload, query.assignment, query.seat, purpose, query.commitment)
    })
}

/// For a worker also require its original signing key and the entire
/// channel list from the selected lease (two) or full epoch (three).
pub(in super::super) fn read_role(
    native: &dyn ConsensusApi, tip: Hash64, query: Query, signer: &[u8; KEY_BYTES], channels: &[Hash64],
) -> io::Result<Option<[u8; KEY_BYTES]>> {
    if !matches!(channels.len(), 2 | 3) || channels.get(usize::from(query.purpose)) != Some(&query.commitment) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    registration(native, tip, query, |payload, purpose| {
        CommonDutyKeyBinding::open_role_channel(payload, query.assignment, query.seat, purpose, signer, channels)
    })
}

/// Only an explicit absence of this historical body authorizes fallback.
/// The caller pins the selected assignment and import epoch across the read.
fn registration(
    native: &dyn ConsensusApi, tip: Hash64, query: Query,
    open: impl FnOnce(&[u8], RecoveryPurpose) -> Option<[u8; KEY_BYTES]>,
) -> io::Result<Option<[u8; KEY_BYTES]>> {
    if !query.valid() || tip == Hash64::default() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let block = match native.get_block(query.block) {
        Ok(block) => block,
        Err(ConsensusError::BlockNotFound(hash)) if hash == query.block && hash != tip => return Ok(None),
        Err(error @ ConsensusError::InvalidBlock(_)) => return Err(io::Error::new(io::ErrorKind::InvalidData, error)),
        Err(error) => return Err(error.into_history_io_v1()),
    };
    kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, query.block).map_err(|error| match error {
        NativeDecodeErrorV1::Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why),
        NativeDecodeErrorV1::Decode(()) => io::Error::new(io::ErrorKind::InvalidData, "TB1 registration body mismatch"),
    })?;
    // Native CommonDutyKeys admission requires exactly one lifecycle carrier.
    let mut carriers = block.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE);
    let tx = carriers.next().ok_or(io::ErrorKind::InvalidData)?;
    if carriers.next().is_some() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let key = open(&tx.payload, RecoveryPurpose::ORDERED[usize::from(query.purpose)])
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid selected TB1 channel opening"))?;
    Ok(Some(key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        block::Block,
        header::Header,
        palw_state_v2::PalwBondKeyV2,
        palw_tb1::common_keys::{CHANNEL_ROW, PAYLOAD_LEN, TAG, channel_commitment},
        subnets::SUBNETWORK_ID_NATIVE,
        tx::{Transaction, TransactionOutpoint},
    };

    struct Store(Result<Block, ConsensusError>);

    impl ConsensusApi for Store {
        fn get_block(&self, _hash: Hash64) -> Result<Block, ConsensusError> {
            self.0.clone()
        }
    }

    const KEY: [u8; KEY_BYTES] = [7; KEY_BYTES];

    fn query() -> Query {
        Query {
            assignment: Hash64::from_u64_word(1),
            block: Hash64::from_u64_word(2),
            seat: 2,
            purpose: 1,
            commitment: channel_commitment(&KEY),
        }
    }

    // Only exercise the opening of an already selected record. No authority
    // or signature validation is derived from this fixture.
    fn payload() -> Vec<u8> {
        let q = query();
        let binding = CommonDutyKeyBinding {
            network: Hash64::from_u64_word(3),
            assignment: q.assignment,
            operator: Hash64::from_u64_word(4),
            bond: PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_u64_word(5), 0)),
            seat: q.seat,
            signing_key: [6; KEY_BYTES],
            channels: [Hash64::from_u64_word(7), q.commitment, Hash64::from_u64_word(8)],
        };
        let mut bytes = TAG.to_vec();
        bytes.extend(borsh::to_vec(&binding).unwrap());
        bytes.resize(PAYLOAD_LEN, 0);
        let start = PAYLOAD_LEN - 2 * CHANNEL_ROW;
        bytes[start..start + KEY_BYTES].copy_from_slice(&KEY);
        bytes
    }

    fn transaction(bytes: Vec<u8>) -> Transaction {
        Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, bytes)
    }

    fn store(txs: Vec<Transaction>) -> (Store, Query) {
        let mut header = Header::from_precomputed_hash(Hash64::default(), vec![]);
        header.hash_merkle_root = kaspa_consensus_core::merkle::calc_hash_merkle_root(txs.iter());
        header.finalize();
        let block = Block::new(header, txs);
        let selected = Query { block: block.hash(), ..query() };
        (Store(Ok(block)), selected)
    }

    #[test]
    fn only_exact_historical_body_absence_is_recoverable() {
        let q = query();
        let tip = Hash64::from_u64_word(9);
        let absent = Store(Err(ConsensusError::BlockNotFound(q.block)));
        assert_eq!(read(&absent, tip, q).unwrap(), None);
        assert!(read(&absent, q.block, q).is_err());
        for error in
            [ConsensusError::BlockNotFound(tip), ConsensusError::MissingData(q.block), ConsensusError::HeaderNotFound(q.block)]
        {
            assert!(read(&Store(Err(error)), tip, q).is_err());
        }
    }

    #[test]
    fn only_selected_registration_in_lifecycle_subnetwork_opens() {
        let tip = Hash64::from_u64_word(9);
        let (valid, q) = store(vec![transaction(payload())]);
        assert_eq!(read(&valid, tip, q).unwrap(), Some(KEY));
        for other in [
            Query { assignment: tip, ..q },
            Query { seat: 1, ..q },
            Query { purpose: 0, ..q },
            Query { purpose: u8::MAX, ..q },
            Query { commitment: tip, ..q },
        ] {
            assert!(read(&valid, tip, other).is_err());
        }
        assert!(read(&valid, tip, Query { block: tip, ..q }).is_err());
        let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_NATIVE, 0, payload());
        let (wrong_subnet, q) = store(vec![tx]);
        assert!(read(&wrong_subnet, tip, q).is_err());
    }

    #[test]
    fn present_body_without_exact_key_is_never_a_cache_miss() {
        let tip = Hash64::from_u64_word(9);
        let mut altered = payload();
        altered[PAYLOAD_LEN - 2 * CHANNEL_ROW] ^= 1;
        let mut truncated = payload();
        truncated.pop();
        let mut extended = payload();
        extended.push(0);
        for bytes in [vec![], truncated, extended, altered] {
            let (invalid, q) = store(vec![transaction(bytes)]);
            assert_eq!(read(&invalid, tip, q).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn role_requires_original_signer_and_every_bound_purpose() {
        let tip = Hash64::from_u64_word(9);
        let (valid, q) = store(vec![transaction(payload())]);
        let channels = [Hash64::from_u64_word(7), q.commitment, Hash64::from_u64_word(8)];
        let key = [6; KEY_BYTES];
        for len in [2, 3] {
            let row = &channels[..len];
            assert_eq!(read_role(&valid, tip, q, &key, row).unwrap(), Some(KEY));
            assert!(read_role(&valid, tip, q, &KEY, row).is_err());
            assert!(read_role(&valid, tip, Query { commitment: tip, ..q }, &key, row).is_err());
            let mut other = channels;
            other[0] = tip;
            assert!(read_role(&valid, tip, q, &key, &other[..len]).is_err());
        }
        assert!(read_role(&valid, tip, q, &key, &channels[..1]).is_err());
        let absent = Store(Err(ConsensusError::BlockNotFound(q.block)));
        assert_eq!(read_role(&absent, tip, q, &key, &channels).unwrap(), None);
        assert!(read_role(&absent, tip, Query { seat: 4, ..q }, &key, &channels).is_err());
        assert!(read_role(&absent, tip, Query { purpose: 2, ..q }, &key, &channels[..2]).is_err());
    }

    #[test]
    fn a_valid_opening_does_not_excuse_a_changed_body_header_or_duplicate_carrier() {
        let tip = Hash64::from_u64_word(9);
        let (source, q) = store(vec![transaction(payload())]);
        let block = source.0.unwrap();
        let mut header = (*block.header).clone();
        let mut changed = payload();
        changed[PAYLOAD_LEN - 1] ^= 1; // outside the opened public key
        let altered = Block::new(header.clone(), vec![transaction(changed)]);
        header.nonce ^= 1; // keep the cached hash from the selected block
        let stale = Block::new(header, vec![transaction(payload())]);
        for bad in [altered, stale] {
            assert_eq!(read(&Store(Ok(bad)), tip, q).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        let (ambiguous, q) = store(vec![transaction(payload()), transaction(vec![])]);
        assert_eq!(read(&ambiguous, tip, q).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn history_failures_preserve_their_kind_and_never_authorize_an_opening_request() {
        use kaspa_consensus_core::errors::consensus::HistoryReadV1 as H;
        let tip = Hash64::from_u64_word(9);
        for (kind, expected) in [
            (H::Unavailable, io::ErrorKind::WouldBlock),
            (H::Memory, io::ErrorKind::WouldBlock),
            (H::Interrupted, io::ErrorKind::Interrupted),
            (H::InvalidData, io::ErrorKind::InvalidData),
        ] {
            let source = Store(Err(ConsensusError::History(kind, "history".into())));
            assert_eq!(read(&source, tip, query()).unwrap_err().kind(), expected);
        }
    }
}
