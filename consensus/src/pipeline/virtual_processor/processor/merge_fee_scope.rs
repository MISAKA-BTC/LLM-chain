//! No-input merge sets never consult the TB1 fee exception. Only the
//! complete raw set is eligible for this optimization, never a filtered
//! transaction list, template tag or selected parent's body in isolation.
use kaspa_consensus_core::tx::Transaction;

pub(super) fn has_spend(raw: &[Transaction]) -> bool {
    raw.iter().any(|tx| !tx.inputs.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        subnets::{SUBNETWORK_ID_COINBASE, SUBNETWORK_ID_PALW_LIFECYCLE},
        tx::{TransactionId, TransactionInput, TransactionOutpoint},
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
}
