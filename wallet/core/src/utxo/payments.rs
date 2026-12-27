//! Wallet payment recovery (RFC-0019). A successful RPC reply is not
//! acceptance. Neither a vanished input nor a returned input proves the
//! identity of its spender. Never resubmit an ambiguous payment here.
mod store;

use crate::{error::Error, result::Result, rpc::DynRpcApi, utxo::UtxoProcessor};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    network::NetworkId,
    tx::{Transaction, TransactionId, TransactionOutpoint},
};
use kaspa_rpc_core::{GetVirtualChainFromBlockResponse, payment_locks::read_payment_locks};
use kaspa_wrpc_client::KaspaRpcClient;
use std::{collections::HashSet, sync::Arc};

const MAX_ROWS: usize = 2048;
const MAX_PAGES: usize = 32;

pub(crate) fn session_guard(rpc: &Arc<DynRpcApi>) -> impl Fn() -> Result<()> + use<> {
    let client = rpc.clone().downcast_arc::<KaspaRpcClient>().ok();
    let session = client.map(|client| {
        let clock = client.read_session();
        (client, clock)
    });
    move || {
        if session.as_ref().is_some_and(|(client, clock)| !client.same_read_session(clock)) {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(())
    }
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Signed,
    DispatchUnknown,
    RpcReceived,
}

#[derive(BorshSerialize, BorshDeserialize)]
struct Payment {
    original: Transaction,
    anchor: TransactionId,
    phase: Phase,
    selected: Option<(TransactionId, u64)>,
    revoked: Option<TransactionId>,
}

#[derive(BorshSerialize, BorshDeserialize)]
pub(super) struct State {
    version: u8,
    network: String,
    revision: u64,
    cursor: Option<TransactionId>,
    rows: Vec<Payment>,
}

impl State {
    fn empty(network: NetworkId) -> Self {
        Self { version: 1, network: network.to_string(), revision: 0, cursor: None, rows: Vec::new() }
    }

    fn validate(&self) -> Result<()> {
        if self.rows.len() > MAX_ROWS || self.rows.is_empty() != self.cursor.is_none() || self.cursor == Some(TransactionId::default())
        {
            return Err(Error::custom("invalid payment recovery cursor or capacity"));
        }
        let mut points = HashSet::new();
        let mut ids = HashSet::new();
        for row in &self.rows {
            let tx = &row.original;
            if row.anchor == TransactionId::default()
                || tx.inputs.is_empty()
                || !tx.id_is_current()
                || !ids.insert(tx.id())
                || tx.inputs.iter().any(|input| !points.insert(input.previous_outpoint))
            {
                return Err(Error::custom("invalid or conflicting signed payment"));
            }
        }
        Ok(())
    }

    pub(super) fn points(&self) -> impl Iterator<Item = TransactionOutpoint> + '_ {
        self.rows.iter().flat_map(|row| row.original.inputs.iter().map(|input| input.previous_outpoint))
    }

    pub(super) fn acceptance(&self, id: TransactionId) -> Option<Option<u64>> {
        self.rows.iter().find(|row| row.original.id() == id).map(|row| row.selected.map(|(_, daa)| daa))
    }

    fn add(&mut self, tx: Transaction, anchor: TransactionId) -> Result<()> {
        self.cursor.get_or_insert(anchor);
        self.rows.push(Payment { original: tx, anchor, phase: Phase::Signed, selected: None, revoked: None });
        self.validate()
    }

    fn apply(
        &mut self,
        page: GetVirtualChainFromBlockResponse,
        daa: u64,
        tip: TransactionId,
        seen: &mut HashSet<TransactionId>,
    ) -> Result<()> {
        let cursor = self.cursor.ok_or(Error::StaleUtxoObservation)?;
        let removed = page.removed_chain_block_hashes;
        let added = page.added_chain_block_hashes;
        let groups = page.accepted_transaction_ids;
        if added.len() != groups.len()
            || removed.first().is_some_and(|first| *first != cursor || !seen.is_empty())
            || (added.is_empty() && removed.is_empty() && cursor != tip)
            || removed.iter().any(|block| *block == TransactionId::default() || *block == tip || !seen.insert(*block))
        {
            return Err(Error::StaleUtxoObservation);
        }
        for row in &mut self.rows {
            if let Some((block, _)) = row.selected
                && removed.contains(&block)
            {
                row.revoked = Some(block);
                row.selected = None;
            }
        }
        for (block, group) in added.iter().copied().zip(groups) {
            if block == TransactionId::default()
                || block == cursor
                || !seen.insert(block)
                || group.accepting_block_hash != block
                || (block == tip && added.last() != Some(&tip))
            {
                return Err(Error::StaleUtxoObservation);
            }
            let mut ids = HashSet::new();
            if group.accepted_transaction_ids.iter().any(|id| !ids.insert(*id)) {
                return Err(Error::StaleUtxoObservation);
            }
            for row in &mut self.rows {
                if ids.contains(&row.original.id()) {
                    if row.selected.is_some() {
                        return Err(Error::StaleUtxoObservation);
                    }
                    row.selected = Some((block, daa));
                }
            }
        }
        self.cursor = Some(added.last().copied().unwrap_or(tip));
        Ok(())
    }
}

pub(crate) async fn held(network: NetworkId) -> Result<HashSet<TransactionOutpoint>> {
    Ok(store::load(network).await?.points().collect())
}

/// Reserve all inputs atomically across contexts, explicit sweeps and
/// concurrent clients. Before network I/O commit the ambiguous state too.
pub(crate) async fn prepare(network: NetworkId, tx: Transaction, rpc: &Arc<DynRpcApi>) -> Result<()> {
    let locks = read_payment_locks(rpc.as_ref()).await?;
    if locks.network_id != network {
        return Err(Error::StaleUtxoObservation);
    }
    locks.check(tx.inputs.iter().map(|input| input.previous_outpoint))?;
    let mut state = store::load(network).await?;
    state.add(tx, locks.sink)?;
    store::save(network, &mut state).await?;
    state.rows.last_mut().ok_or(Error::StaleUtxoObservation)?.phase = Phase::DispatchUnknown;
    store::save(network, &mut state).await
}

pub(crate) async fn finish(network: NetworkId, id: TransactionId, release: bool) -> Result<()> {
    let mut state = store::load(network).await?;
    let pos = state.rows.iter().position(|row| row.original.id() == id).ok_or(Error::StaleUtxoObservation)?;
    let row = &mut state.rows[pos];
    if row.phase != Phase::DispatchUnknown {
        return Err(Error::StaleUtxoObservation);
    }
    if release {
        if row.selected.is_some() || row.revoked.is_some() {
            return Err(Error::StaleUtxoObservation);
        }
        state.rows.remove(pos);
        if state.rows.is_empty() {
            state.cursor = None;
        }
    } else {
        row.phase = Phase::RpcReceived;
    }
    store::save(network, &mut state).await
}

pub(super) async fn reconcile(processor: &UtxoProcessor) -> Result<State> {
    let generation = processor.utxo_observation_generation();
    let network = processor.network_id()?;
    let rpc = processor.try_rpc_api().ok_or(Error::NotConnected)?;
    let session = session_guard(&rpc);
    let mut state = store::load(network).await?;
    let Some(cursor) = state.cursor else {
        return Ok(state);
    };
    let info = rpc.get_server_info().await?;
    let tip = rpc.get_sink().await?.sink;
    let daa = info.virtual_daa_score;
    let current = || {
        session()?;
        if !info.is_synced
            || info.network_id != network
            || tip == TransactionId::default()
            || processor.utxo_observation_generation() != generation
            || processor.current_daa_score() != Some(daa)
            || processor.network_id()? != network
            || !processor.try_rpc_api().is_some_and(|api| Arc::ptr_eq(&api, &rpc))
        {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(())
    };
    current()?;
    let mut seen = HashSet::new();
    for _ in 0..MAX_PAGES {
        let from = state.cursor.ok_or(Error::StaleUtxoObservation)?;
        if from == tip {
            break;
        }
        let page = rpc.get_virtual_chain_from_block(from, true, None).await?;
        state.apply(page, daa, tip, &mut seen)?;
    }
    if state.cursor != Some(tip) {
        return Err(Error::custom("payment recovery needs more selected history"));
    }
    if cursor != tip && state.rows.iter().any(|row| row.selected.is_some()) {
        // A local maturity timeout is not a finality boundary. Compact only
        // after the selected pruning point has passed the *observation* DAA.
        if let Ok(dag) = rpc.get_block_dag_info().await
            && dag.network == network
            && dag.sink == tip
            && dag.virtual_daa_score == daa
            && dag.pruning_point_hash != TransactionId::default()
            && let Ok(point) = rpc.get_block(dag.pruning_point_hash, false).await
            && point.header.hash == dag.pruning_point_hash
            && point.header.daa_score <= daa
        {
            state.rows.retain(|row| !row.selected.is_some_and(|(_, observed)| observed < point.header.daa_score));
            if state.rows.is_empty() {
                state.cursor = None;
            }
        }
    }
    let after = rpc.get_server_info().await?;
    if after.network_id != network || !after.is_synced || after.virtual_daa_score != daa || rpc.get_sink().await?.sink != tip {
        return Err(Error::StaleUtxoObservation);
    }
    current()?;
    if cursor != tip {
        store::save(network, &mut state).await?;
    }
    current()?;
    Ok(state)
}

impl UtxoProcessor {
    /// Read a local payment only by its exact ID. Never expose the signed
    /// payload in status output or infer settlement from selected acceptance.
    pub async fn payment_status(&self, id: TransactionId) -> Result<String> {
        let state = reconcile(self).await?;
        let row = state
            .rows
            .iter()
            .find(|row| row.original.id() == id)
            .ok_or_else(|| Error::custom("payment not tracked or beyond pruning point"))?;
        let phase = match row.phase {
            Phase::Signed => "signed",
            Phase::DispatchUnknown => "dispatchUnknown",
            Phase::RpcReceived => "rpcReceived",
        };
        Ok(serde_json::json!({
            "network":state.network,"transactionId":id,"originalSink":row.anchor,"observedSink":state.cursor,
            "dispatch":phase,"selectedBlock":row.selected.map(|(block,_)|block),
            "observedDaa":row.selected.map(|(_,daa)|daa.to_string()),"revokedBlock":row.revoked,
            "inputsHeld":true,"settled":null,"automaticRetry":false
        })
        .to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{network::NetworkType, subnets::SUBNETWORK_ID_NATIVE, tx::TransactionInput};
    use kaspa_rpc_core::RpcAcceptedTransactionIds;

    fn hash(n: u8) -> TransactionId {
        TransactionId::from_bytes([n; 64])
    }

    fn pending() -> State {
        let mut state = State::empty(NetworkId::with_suffix(NetworkType::Testnet, 13));
        let input = TransactionInput::new(TransactionOutpoint::new(hash(7), 0), vec![1, 2], 0, 1);
        let tx = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
        state.add(tx, hash(1)).unwrap();
        state.revision = 1;
        state.rows[0].phase = Phase::DispatchUnknown;
        state
    }

    fn page(block: TransactionId, ids: Vec<TransactionId>) -> GetVirtualChainFromBlockResponse {
        GetVirtualChainFromBlockResponse::new(
            vec![],
            vec![block],
            vec![RpcAcceptedTransactionIds { accepting_block_hash: block, accepted_transaction_ids: ids }],
        )
    }

    #[test]
    fn restart_holds_exact_signed_original_and_rejects_corrupt_or_cross_network_rows() {
        let state = pending();
        let mut bytes = store::encode(&state).unwrap();
        let network = NetworkId::with_suffix(NetworkType::Testnet, 13);
        let mut loaded = store::decode(&bytes, network).unwrap();
        assert_eq!(loaded.rows[0].original, state.rows[0].original);
        assert!(loaded.rows[0].phase == Phase::DispatchUnknown);
        assert!(loaded.add(state.rows[0].original.clone(), hash(2)).is_err());
        assert!(store::decode(&bytes, NetworkId::new(NetworkType::Mainnet)).is_err());
        bytes[4] ^= 1;
        assert!(store::decode(&bytes, network).is_err());
    }

    #[test]
    fn exact_acceptance_only_and_reorg_restores_hold_without_resubmission() {
        let mut state = pending();
        let id = state.rows[0].original.id();
        state.apply(page(hash(2), vec![hash(8)]), 11, hash(2), &mut HashSet::new()).unwrap();
        assert_eq!(state.acceptance(id), Some(None));
        state.apply(page(hash(3), vec![id]), 12, hash(3), &mut HashSet::new()).unwrap();
        assert_eq!(state.acceptance(id), Some(Some(12)));
        let mut replacement = page(hash(4), vec![]);
        replacement.removed_chain_block_hashes.push(hash(3));
        state.apply(replacement, 12, hash(4), &mut HashSet::new()).unwrap();
        assert_eq!(state.acceptance(id), Some(None));
        assert_eq!(state.rows[0].revoked, Some(hash(3)));
        assert_eq!(state.points().count(), 1);
        assert!(state.rows[0].phase == Phase::DispatchUnknown);
        assert!(state.apply(page(hash(5), vec![id, id]), 13, hash(5), &mut HashSet::new()).is_err());
        let mut invalid = page(hash(6), vec![id]);
        invalid.accepted_transaction_ids[0].accepting_block_hash = hash(7);
        assert!(state.apply(invalid, 13, hash(6), &mut HashSet::new()).is_err());
    }
}
