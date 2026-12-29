//! Re-read the exact payment inputs on the dispatch peer. An intermediate
//! output of a batched wallet transfer can still be pending on that peer.
use super::{DynRpcApi, Error, Live, PoolObservation, Result, State, TransactionOutpoint};
use kaspa_consensus_core::{
    constants::UNACCEPTED_DAA_SCORE,
    tx::{SignableTransaction, UtxoEntry},
};
use kaspa_rpc_core::{GetPalwAcceptanceReadsRequest, RpcPalwOutpointEntry};
use std::collections::HashSet;

const PAGE: usize = 64;

fn name(point: TransactionOutpoint) -> String {
    format!("{}:{}", point.transaction_id, point.index)
}

fn needs_parent(point: TransactionOutpoint, expected: &UtxoEntry, row: &RpcPalwOutpointEntry, daa: u64) -> Result<bool> {
    if row.outpoint != name(point) {
        return Err(Error::StaleUtxoObservation);
    }
    let change = expected.block_daa_score == UNACCEPTED_DAA_SCORE && !expected.is_coinbase;
    if !row.present {
        if change
            && row.amount == 0
            && row.script_version == 0
            && row.script_hex.is_empty()
            && row.block_daa_score == 0
            && !row.is_coinbase
        {
            return Ok(true);
        }
        return Err(Error::PaymentHistoryUnavailable("paymentInputMissing"));
    }
    if row.amount != expected.amount
        || row.script_version != expected.script_public_key.version()
        || row.script_hex != faster_hex::hex_string(expected.script_public_key.script())
        || row.is_coinbase != expected.is_coinbase
        || row.block_daa_score > daa
        || (!change && row.block_daa_score != expected.block_daa_score)
    {
        return Err(Error::PaymentHistoryUnavailable("paymentInputChanged"));
    }
    Ok(false)
}

impl State {
    pub(super) async fn check_funding(&self, rpc: &DynRpcApi, live: &Live, original: &SignableTransaction) -> Result<()> {
        let inputs = &original.tx.inputs;
        let mut points = HashSet::new();
        if inputs.is_empty()
            || inputs.len() != original.entries.len()
            || inputs.iter().any(|i| !points.insert(i.previous_outpoint))
        {
            return Err(Error::PaymentHistoryUnavailable("paymentInputChanged"));
        }
        let mut owners = HashSet::new();
        for (page, entries) in inputs.chunks(PAGE).zip(original.entries.chunks(PAGE)) {
            let request = GetPalwAcceptanceReadsRequest {
                outpoints: page.iter().map(|i| name(i.previous_outpoint)).collect(),
                reserve_blocks: vec![],
            };
            let reply = rpc.get_palw_acceptance_reads(request).await?;
            if !reply.available
                || !reply.reserve_balances.is_empty()
                || reply.outpoints.len() != page.len()
                || reply.sink != live.tip.to_string()
                || reply.virtual_daa != live.daa
            {
                return Err(Error::StaleUtxoObservation);
            }
            for ((input, entry), row) in page.iter().zip(entries).zip(&reply.outpoints) {
                let expected = entry.as_ref().ok_or(Error::PaymentHistoryUnavailable("paymentInputMissing"))?;
                if let Ok(address) =
                    kaspa_txscript::extract_script_pub_key_address(&expected.script_public_key, live.network.into())
                {
                    owners.insert(address);
                }
                let point = input.previous_outpoint;
                if !needs_parent(point, expected, row, live.daa)? {
                    continue;
                }
                let id = point.transaction_id;
                let parent = PoolObservation::checked_packet(id, false, rpc.get_mempool_entry(id, false, false).await?)?;
                if parent.is_coinbase()
                    || parent
                        .outputs
                        .get(point.index as usize)
                        .is_none_or(|o| o.value != expected.amount || o.script_public_key != expected.script_public_key)
                    || self
                        .rows
                        .iter()
                        .find(|p| p.original.id() == id)
                        .is_some_and(|p| p.selected.is_some() || p.original != parent)
                {
                    return Err(Error::PaymentHistoryUnavailable("paymentChangeParentChanged"));
                }
            }
        }
        // These rows identify competing pending spends, never ownership.
        // Scripts without an address still require the outpoint read above.
        for addresses in owners.into_iter().collect::<Vec<_>>().chunks(PAGE) {
            let rows = rpc.get_mempool_entries_by_addresses(addresses.to_vec(), true, false).await?;
            if rows
                .iter()
                .flat_map(|g| g.sending.iter().chain(&g.receiving))
                .flat_map(|entry| &entry.transaction.inputs)
                .any(|input| points.contains(&TransactionOutpoint::from(input.previous_outpoint.clone())))
            {
                return Err(Error::PaymentHistoryUnavailable("paymentInputPending"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::tx::{ScriptPublicKey, TransactionId};

    #[test]
    fn only_unconfirmed_batch_change_can_fall_back_to_a_pending_parent() -> Result<()> {
        let point = TransactionOutpoint::new(TransactionId::from_u64_word(2), 1);
        let mut expected = UtxoEntry::new(50, ScriptPublicKey::from_vec(0, vec![1, 2]), 8, false);
        let mut row = RpcPalwOutpointEntry { outpoint: name(point), ..Default::default() };
        assert!(needs_parent(point, &expected, &row, 9).is_err());
        expected.block_daa_score = UNACCEPTED_DAA_SCORE;
        assert!(needs_parent(point, &expected, &row, 9)?);
        row.amount = 50;
        assert!(needs_parent(point, &expected, &row, 9).is_err());
        row.present = true;
        row.script_hex = "0102".into();
        row.block_daa_score = 9;
        assert!(!needs_parent(point, &expected, &row, 9)?);
        expected.block_daa_score = 8;
        assert!(needs_parent(point, &expected, &row, 9).is_err());
        row.block_daa_score = 8;
        assert!(!needs_parent(point, &expected, &row, 9)?);
        for altered in [
            RpcPalwOutpointEntry { amount: 51, ..row.clone() },
            RpcPalwOutpointEntry { is_coinbase: true, ..row.clone() },
            RpcPalwOutpointEntry { script_hex: "0103".into(), ..row.clone() },
            RpcPalwOutpointEntry { outpoint: name(TransactionOutpoint::new(point.transaction_id, 0)), ..row },
        ] {
            assert!(needs_parent(point, &expected, &altered, 9).is_err());
        }
        Ok(())
    }
}
