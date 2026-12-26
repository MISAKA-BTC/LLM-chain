//! No-input merge sets never consult the TB1 fee exception. Only the
//! complete raw set is eligible for this optimization, never a filtered
//! transaction list, template tag or selected parent's body in isolation.
use kaspa_consensus_core::{
    BlockHash,
    block::BlockTransactionsV3,
    palw_lifecycle_objects_v2::palw_lifecycle_objects_from_accepted_txs_v2,
    palw_state_v2::PalwConsensusObjectV2,
    tx::{Transaction, TransactionOutpoint},
};
use std::collections::HashSet;

/// Retain at most one block's body and decoded objects. The height-free
/// extractor skips reserved Positive bodies before decoding. It binds a
/// declaration to its own carrier, independently of the other transactions.
pub(super) fn scan<E>(
    blocks: impl IntoIterator<Item = BlockHash>,
    mut load: impl FnMut(BlockHash) -> Result<BlockTransactionsV3, E>,
) -> Result<(HashSet<TransactionOutpoint>, bool), E> {
    let mut declared = HashSet::new();
    let mut inputs = false;
    for block in blocks {
        let body = load(block)?;
        inputs |= has_spend(&body);
        for carried in palw_lifecycle_objects_from_accepted_txs_v2(&body).objects {
            if let PalwConsensusObjectV2::BondRegistered { bond, .. } = carried.object {
                declared.insert(bond.0);
            }
        }
    }
    Ok((declared, inputs))
}

pub(super) fn has_spend(raw: &[Transaction]) -> bool {
    raw.iter().any(|tx| !tx.inputs.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        subnets::{SUBNETWORK_ID_COINBASE, SUBNETWORK_ID_PALW_LIFECYCLE},
        tx::{TransactionId, TransactionInput, TransactionOutput},
    };

    fn reward() -> Transaction {
        Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_COINBASE, 0, vec![])
    }

    #[test]
    fn no_inputs_never_need_fee_grants() {
        assert!(!has_spend(&[]));
        assert!(!has_spend(&[reward(), reward()]));
    }

    #[test]
    fn spend_in_any_source_including_unrecognized_payload_requires_resolution() {
        let input = TransactionInput::new(TransactionOutpoint::new(TransactionId::default(), 0), vec![], 0, 0);
        let spend = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![0xff]);
        for index in 0..=2 {
            let mut raw = vec![reward(), reward()];
            raw.insert(index, spend.clone());
            assert!(has_spend(&raw));
        }
    }

    #[test]
    fn full_scope_reads_late_bonds_and_propagates_a_missing_sibling() {
        use kaspa_consensus_core::{
            mldsa87_primitives::p2pkh_mldsa87_spk,
            palw_lifecycle_objects_v2::{PALW_LIFECYCLE_TX_VERSION_V2, PalwLifecycleTxPayloadV2},
            palw_state_v2::PalwBondKeyV2,
        };
        let h = BlockHash::from_u64_word;
        let first = h(8);
        let sibling = h(9);
        let payee = h(12);
        let output = TransactionOutput::new(500_000, p2pkh_mldsa87_spk(payee.as_byte_slice()));
        let object = PalwConsensusObjectV2::BondRegistered {
            bond: PalwBondKeyV2(TransactionOutpoint::new(TransactionId::default(), 0)),
            pubkey: vec![7; 4],
            operator_pubkey: vec![21; 8],
            collateral: 500_000,
            payout_payload: payee,
            capable_classes: Default::default(),
            signature: vec![1; 8],
        };
        let payload = borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object }).unwrap();
        let registration = Transaction::new(0, vec![], vec![output], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
        let bond = TransactionOutpoint::new(registration.id(), 0);
        let spend = Transaction::new(
            0,
            vec![TransactionInput::new(bond, vec![], 0, 1)],
            vec![],
            0,
            kaspa_consensus_core::subnets::SUBNETWORK_ID_NATIVE,
            0,
            vec![],
        );
        let load = |id| {
            if id == first {
                Ok(vec![reward(), spend.clone()].into())
            } else if id == sibling {
                Ok(vec![registration.clone()].into())
            } else {
                Err(id)
            }
        };
        for order in [[first, sibling], [sibling, first]] {
            let (locked, inputs) = scan(order, load).unwrap();
            assert_eq!(locked, HashSet::from([bond]));
            assert!(inputs);
        }
        assert_eq!(scan([first, sibling, h(10)], load), Err(h(10)));
        assert_eq!(scan([sibling], load), Ok((HashSet::from([bond]), false)));
    }
}
