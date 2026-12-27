//! RFC-0019. Node-local payment exclusions for signing, submitting and relaying.
//! A selected view can stay unchanged while the node starts or stops a role.
//! Never use view equality as authorization to reuse an earlier lock list.
use crate::{GetPalwProducerFactsResponse, RpcError, RpcResult, api::rpc::RpcApi};
use kaspa_consensus_core::{Hash64, network::NetworkId, tx::TransactionOutpoint};
use std::collections::HashSet;

#[derive(Debug)]
pub struct PaymentLocks {
    pub network_id: NetworkId,
    pub sink: Hash64,
    pub daa_score: u64,
    /// Union of collateral, rolling reservations and dedicated role inputs.
    pub locked: HashSet<TransactionOutpoint>,
    /// Always a subset of locked, even for reusable panel funding.
    pub exclusive: HashSet<TransactionOutpoint>,
}

fn unavailable() -> RpcError {
    RpcError::General("PALW payment locks unavailable at the selected view".into())
}

fn points(rows: Vec<String>) -> RpcResult<HashSet<TransactionOutpoint>> {
    let mut result = HashSet::new();
    for row in rows {
        let (id, index) = row.split_once(':').ok_or_else(unavailable)?;
        let transaction_id = id.parse::<Hash64>().map_err(|_| unavailable())?;
        let number = index.parse::<u32>().map_err(|_| unavailable())?;
        if number.to_string() != index || !result.insert(TransactionOutpoint::new(transaction_id, number)) {
            return Err(unavailable());
        }
    }
    Ok(result)
}

impl PaymentLocks {
    /// Decode a classless response against an independently observed view.
    /// The caller must establish the connection's network and readiness.
    pub fn from_facts(network_id: NetworkId, sink: Hash64, daa_score: u64, reply: GetPalwProducerFactsResponse) -> RpcResult<Self> {
        if !reply.available
            || !reply.class_id.is_empty()
            || sink == Hash64::default()
            || reply.chain_point.parse::<Hash64>().ok() != Some(sink)
            || reply.daa_score != daa_score
        {
            return Err(unavailable());
        }
        let locked = points(reply.locked_bond_outpoints)?;
        let exclusive = points(reply.exclusive_fee_outpoints)?;
        if !exclusive.is_subset(&locked) {
            return Err(unavailable());
        }
        Ok(Self { network_id, sink, daa_score, locked, exclusive })
    }

    /// Detect drift across a paged read. This does not identify a virtual UTXO
    /// set or bind the observations to a specific genesis override.
    pub fn same_view(&self, other: &Self) -> bool {
        (self.network_id, self.sink, self.daa_score) == (other.network_id, other.sink, other.daa_score)
    }

    pub fn check(&self, inputs: impl IntoIterator<Item = TransactionOutpoint>) -> RpcResult<()> {
        if inputs.into_iter().any(|p| self.locked.contains(&p) || self.exclusive.contains(&p)) {
            return Err(RpcError::General("payment input is locked by PALW or reserved by the node".into()));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct View {
    network: NetworkId,
    sink: Hash64,
    daa: u64,
}

impl View {
    fn checked(network: NetworkId, sink: Hash64, daa: u64, synced: bool) -> RpcResult<Self> {
        if !synced || sink == Hash64::default() {
            return Err(unavailable());
        }
        Ok(Self { network, sink, daa })
    }

    fn bind(self, reply: GetPalwProducerFactsResponse, after: Self) -> RpcResult<PaymentLocks> {
        if self != after {
            return Err(unavailable());
        }
        PaymentLocks::from_facts(self.network, self.sink, self.daa, reply)
    }
}

/// Read on the exact client that will send. Require synchronization on both
/// sides of the facts read. No automatic retry under a changed transaction view.
pub async fn read_payment_locks(client: &dyn RpcApi) -> RpcResult<PaymentLocks> {
    let info = client.get_server_info().await?;
    let before = View::checked(info.network_id, client.get_sink().await?.sink, info.virtual_daa_score, info.is_synced)?;
    let facts = client.get_palw_producer_facts(String::new(), String::new(), 0, false).await?;
    let sink = client.get_sink().await?.sink;
    let info = client.get_server_info().await?;
    before.bind(facts, View::checked(info.network_id, sink, info.virtual_daa_score, info.is_synced)?)
}

/// A wrong success reply cannot be interpreted as a rejection. In particular
/// this error must not instruct the wallet to release the original inputs.
pub fn payment_receipt(expected: Hash64, received: Hash64) -> RpcResult<Hash64> {
    if expected != received {
        return Err(RpcError::General(format!("unexpected payment receipt; submission of {expected} is unconfirmed")));
    }
    Ok(expected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::network::NetworkType;

    fn view() -> View {
        View { network: NetworkId::with_suffix(NetworkType::Testnet, 13), sink: Hash64::from_u64_word(29), daa: 123 }
    }

    fn point(i: u32) -> TransactionOutpoint {
        TransactionOutpoint::new(Hash64::from_u64_word(71), i)
    }

    fn facts(all: &[u32], dedicated: &[u32]) -> GetPalwProducerFactsResponse {
        let wire = |rows: &[u32]| rows.iter().map(|i| format!("{}:{i}", point(*i).transaction_id)).collect::<Vec<_>>();
        GetPalwProducerFactsResponse {
            available: true,
            chain_point: view().sink.to_string(),
            daa_score: view().daa,
            locked_bond_outpoints: wire(all),
            exclusive_fee_outpoints: wire(dedicated),
            ..Default::default()
        }
    }

    #[test]
    fn foreign_receipt_is_neither_an_ack_nor_a_release() {
        let tx = Hash64::from_u64_word(17);
        assert_eq!(payment_receipt(tx, tx).unwrap(), tx);
        assert!(matches!(payment_receipt(tx, Hash64::from_u64_word(18)), Err(RpcError::General(_))));
    }

    #[test]
    fn selection_and_signing_can_disagree_at_the_same_view() {
        let v = view();
        let old = v.bind(facts(&[3], &[]), v).unwrap();
        let new = v.bind(facts(&[3, 1], &[1]), v).unwrap();
        let inputs = [point(0), point(1)];
        assert!(old.same_view(&new));
        assert!(old.check(inputs).is_ok());
        assert!(old.check([point(3)]).is_err());
        assert!(new.check(inputs).is_err());
        assert!(new.check([point(0)]).is_ok());
        assert!(v.bind(facts(&[], &[]), v).unwrap().check(inputs).is_ok());
    }

    #[test]
    fn reconnect_fork_sync_and_clock_changes_invalidate_reads() {
        let v = view();
        assert!(View::checked(v.network, v.sink, v.daa, false).is_err());
        assert!(View::checked(v.network, Hash64::default(), v.daa, true).is_err());
        for other in [
            View { network: NetworkId::with_suffix(NetworkType::Testnet, 12), ..v },
            View { sink: Hash64::from_u64_word(30), ..v },
            View { daa: v.daa + 1, ..v },
        ] {
            assert!(v.bind(facts(&[], &[]), other).is_err());
            assert!(other.bind(facts(&[], &[]), v).is_err());
        }
        let mut reply = facts(&[], &[]);
        reply.chain_point = Hash64::from_u64_word(30).to_string();
        assert!(v.bind(reply, v).is_err());
        let mut reply = facts(&[], &[]);
        reply.daa_score += 1;
        assert!(v.bind(reply, v).is_err());
    }

    #[test]
    fn malformed_responses_never_shorten_the_must_not_spend_set() {
        let v = view();
        for bad in [facts(&[1], &[2]), facts(&[2, 2], &[]), facts(&[2], &[2, 2])] {
            assert!(v.bind(bad, v).is_err());
        }
        for suffix in ["", "-1", "00", "4294967296", "1:2"] {
            let mut reply = facts(&[1], &[]);
            reply.locked_bond_outpoints.push(format!("{}:{suffix}", point(0).transaction_id));
            assert!(v.bind(reply, v).is_err());
        }
        let mut reply = facts(&[], &[]);
        reply.available = false;
        assert!(v.bind(reply, v).is_err());
        let mut reply = facts(&[], &[]);
        reply.class_id = v.sink.to_string();
        assert!(v.bind(reply, v).is_err());
    }
}
