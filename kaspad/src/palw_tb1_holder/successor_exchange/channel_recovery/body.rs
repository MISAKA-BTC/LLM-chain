use super::{KEY_BYTES, Query};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    errors::consensus::ConsensusError,
    palw_tb1::{common_keys::CommonDutyKeyBinding, rebootstrap::RecoveryPurpose},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use std::io;

/// Recover public bytes only. The caller pins the selected assignment and
/// import epoch across this local read. A present but unusable body is an error.
pub(super) fn read(native: &dyn ConsensusApi, tip: Hash64, query: Query) -> io::Result<Option<[u8; KEY_BYTES]>> {
    let purpose = *RecoveryPurpose::ORDERED.get(usize::from(query.purpose)).ok_or(io::ErrorKind::InvalidData)?;
    let block = match native.get_block(query.block) {
        Ok(block) => block,
        Err(ConsensusError::BlockNotFound(hash)) if hash == query.block && hash != tip => return Ok(None),
        Err(error) => return Err(io::Error::other(error)),
    };
    if block.hash() != query.block {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "TB1 channel registration block hash mismatch"));
    }
    let key = block
        .transactions
        .iter()
        .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE)
        .find_map(|tx| {
            CommonDutyKeyBinding::open_selected_channel(&tx.payload, query.assignment, query.seat, purpose, query.commitment)
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing or invalid selected TB1 channel opening"))?;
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
        fn get_block(&self, hash: Hash64) -> Result<Block, ConsensusError> {
            assert_eq!(hash, query().block);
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

    fn store(hash: Hash64, bytes: Vec<u8>) -> Store {
        let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, bytes);
        Store(Ok(Block::new(Header::from_precomputed_hash(hash, vec![]), vec![tx])))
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
        let q = query();
        let tip = Hash64::from_u64_word(9);
        let valid = store(q.block, payload());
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
        assert!(read(&store(tip, payload()), tip, q).is_err());
        let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_NATIVE, 0, payload());
        let wrong_subnet = Store(Ok(Block::new(Header::from_precomputed_hash(q.block, vec![]), vec![tx])));
        assert!(read(&wrong_subnet, tip, q).is_err());
    }

    #[test]
    fn present_body_without_exact_key_is_never_a_cache_miss() {
        let q = query();
        let tip = Hash64::from_u64_word(9);
        let mut altered = payload();
        altered[PAYLOAD_LEN - 2 * CHANNEL_ROW] ^= 1;
        let mut truncated = payload();
        truncated.pop();
        let mut extended = payload();
        extended.push(0);
        for bytes in [vec![], truncated, extended, altered] {
            assert_eq!(read(&store(q.block, bytes), tip, q).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }
}
