//! Compare the two acceptance projections before using presence or absence.
//! An identical copy in a different merged block is not the selected source.
use super::{CliError, Hash64, Transaction, carrier_unconfirmed, error, hash, wallet, worker_dag};
use kaspa_rpc_core::{RpcChainBlockAcceptedTransactions, market_position::PositionPublication};

pub(super) async fn publication(node: &wallet::NodeView, sink: Hash64, daa: u64) -> Result<PositionPublication, CliError> {
    let sample = misaka_palw_sdk::resident_job::live_publication(&node.client, &node.params, sink).await.map_err(|e| {
        if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::NotConnected) {
            carrier_unconfirmed("carrier publication changed or disconnected during reconciliation")
        } else {
            error(e)
        }
    })?;
    if let Some(selected) = sample.selected_daa() {
        sample.check_again(&sample, selected, daa).map_err(|e| CliError::rpc(&e, error(&e)))?;
    }
    Ok(sample)
}

pub(super) async fn recheck(node: &wallet::NodeView, before: &PositionPublication, daa: u64) -> Result<(), CliError> {
    let dag = worker_dag(node).await?;
    if dag.sink != before.selected_block() || dag.virtual_daa_score != daa || &publication(node, dag.sink, daa).await? != before {
        return Err(carrier_unconfirmed("carrier publication changed during reconciliation"));
    }
    Ok(())
}

// Called after the page-wide member, parent, and chained ID root checks.
// The group is small and only the matching block is retained across pages.
pub(super) fn origin(
    groups: &[RpcChainBlockAcceptedTransactions],
    expected: &[Transaction],
) -> Result<Option<(Hash64, Hash64)>, CliError> {
    if expected.is_empty() || expected.len() > 4 {
        return Err(error("invalid selected carrier group size"));
    }
    let mut seen = std::collections::HashSet::new();
    let mut found = None;
    for group in groups {
        for (index, row) in group.accepted_transactions.iter().enumerate() {
            let data = row.verbose_data.as_ref().ok_or_else(|| error("missing carrier acceptance detail"))?;
            let id = data.transaction_id.ok_or_else(|| error("missing carrier acceptance ID"))?;
            let Some(tx) = expected.iter().find(|tx| tx.id() == id) else { continue };
            let block = group.chain_block_header.hash.ok_or_else(|| error("missing carrier accepting block"))?;
            let source = data.block_hash.ok_or_else(|| error("missing carrier source block"))?;
            if index == 0
                || block == Hash64::default()
                || source == Hash64::default()
                || block == source
                || data.hash != Some(hash(tx))
                || !seen.insert(id)
                || found.is_some_and(|prior| prior != (block, source))
            {
                return Err(error("selected carrier acceptance differs in source, group, or signed original"));
            }
            found = Some((block, source));
        }
    }
    if found.is_some() && seen.len() != expected.len() {
        return Err(error("selected carrier group has only partial acceptance. Preserve every original"));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;
    use kaspa_rpc_core::{RpcOptionalHeader, RpcOptionalTransaction, RpcOptionalTransactionVerboseData};

    #[test]
    fn merged_copies_cannot_complete_a_split_or_different_selected_group() {
        let h = Hash64::from_u64_word;
        let tx = |marker| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![marker]);
        let packet = [tx(1), tx(2)];
        let row = |tx: &Transaction, source| RpcOptionalTransaction {
            version: None,
            inputs: vec![],
            outputs: vec![],
            lock_time: None,
            subnetwork_id: None,
            gas: None,
            payload: None,
            mass: None,
            verbose_data: Some(RpcOptionalTransactionVerboseData {
                transaction_id: Some(tx.id()),
                hash: Some(hash(tx)),
                compute_mass: None,
                block_hash: Some(h(source)),
                block_time: None,
            }),
        };
        let page = |rows| {
            [RpcChainBlockAcceptedTransactions {
                chain_block_header: RpcOptionalHeader { hash: Some(h(7)), ..Default::default() },
                accepted_transactions: rows,
            }]
        };
        let coin = || row(&tx(0), 4);
        let a = || row(&packet[0], 6);
        let b = || row(&packet[1], 6);
        assert_eq!(origin(&page(vec![coin()]), &packet).unwrap(), None);
        assert_eq!(origin(&page(vec![coin(), b(), a()]), &packet).unwrap(), Some((h(7), h(6))));
        assert!(origin(&page(vec![coin(), a(), row(&packet[1], 5)]), &packet).is_err());
        assert!(origin(&page(vec![coin(), a()]), &packet).is_err());
        assert!(origin(&page(vec![coin(), a(), b(), a()]), &packet).is_err());
        assert!(origin(&page(vec![a(), b()]), &packet).is_err());
        let mut changed = b();
        changed.verbose_data.as_mut().unwrap().hash = Some(h(10));
        assert!(origin(&page(vec![coin(), a(), changed]), &packet).is_err());
        assert!(origin(&page(vec![coin(), row(&packet[0], 7)]), &packet[..1]).is_err());
    }
}
