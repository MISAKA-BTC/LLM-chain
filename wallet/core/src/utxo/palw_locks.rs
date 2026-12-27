use crate::imports::*;
use kaspa_consensus_core::tx::TransactionOutpoint;
#[cfg(test)]
use kaspa_rpc_core::GetPalwProducerFactsResponse;
use kaspa_rpc_core::payment_locks::PaymentLocks;

pub(crate) fn requires_palw_locks(network: NetworkId) -> bool {
    match network.network_type() {
        NetworkType::Simnet => false,
        NetworkType::Testnet => network.suffix() != Some(10),
        NetworkType::Mainnet | NetworkType::Devnet => true,
    }
}

pub(crate) fn unavailable() -> Error {
    Error::Custom("PALW collateral status is unavailable for the selected ledger".into())
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PalwLocks {
    outpoints: HashSet<TransactionOutpoint>,
}

impl PalwLocks {
    pub(crate) fn from_checked(view: PaymentLocks, held: impl IntoIterator<Item = TransactionOutpoint>) -> Self {
        Self { outpoints: view.locked.into_iter().chain(held).collect() }
    }

    #[cfg(test)]
    pub(crate) fn parse(facts: GetPalwProducerFactsResponse, sink: TransactionId, daa: u64) -> Result<Self> {
        if !facts.available
            || !facts.class_id.is_empty()
            || sink == TransactionId::default()
            || facts.chain_point.parse::<TransactionId>().ok() != Some(sink)
            || facts.daa_score != daa
        {
            return Err(unavailable());
        }
        let parse = |value: String| -> Result<TransactionOutpoint> {
            let (transaction_id, index) = value.split_once(':').ok_or_else(unavailable)?;
            Ok(TransactionOutpoint::new(transaction_id.parse().map_err(|_| unavailable())?, index.parse().map_err(|_| unavailable())?))
        };
        let outpoints = facts.locked_bond_outpoints.into_iter().map(parse).collect::<Result<HashSet<_>>>()?;
        // Legacy nodes omit this subset. A new node may never advertise a
        // dedicated source as spendable through the combined lock list.
        for value in facts.exclusive_fee_outpoints {
            if !outpoints.contains(&parse(value)?) {
                return Err(unavailable());
            }
        }
        Ok(Self { outpoints })
    }

    pub(crate) fn check(&self, points: impl IntoIterator<Item = TransactionOutpoint>) -> Result<()> {
        if let Some(point) = points.into_iter().find(|p| self.contains(p)) {
            return Err(Error::Custom(format!("transaction input {point} is locked by PALW or reserved by the node")));
        }
        Ok(())
    }

    pub(crate) fn contains(&self, point: &TransactionOutpoint) -> bool {
        self.outpoints.contains(point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedicated_fee_sources_must_also_be_locked_on_the_same_snapshot() {
        let sink = TransactionId::from_bytes([5; 64]);
        let mut facts = GetPalwProducerFactsResponse {
            available: true, chain_point: sink.to_string(), daa_score: 5,
            exclusive_fee_outpoints: vec![format!("{sink}:1")], ..Default::default()
        };
        assert!(PalwLocks::parse(facts.clone(), sink, 5).is_err());
        facts.locked_bond_outpoints.push(format!("{sink}:1"));
        let parsed = PalwLocks::parse(facts.clone(), sink, 5).unwrap();
        assert!(parsed.check([TransactionOutpoint::new(sink, 1)]).is_err());
        assert!(parsed.check([TransactionOutpoint::new(sink, 2)]).is_ok());
        facts.exclusive_fee_outpoints.push(format!("{sink}:bad"));
        assert!(PalwLocks::parse(facts, sink, 5).is_err());
    }

    #[test]
    fn classless_snapshot_requires_matching_identity_even_when_empty() {
        let sink = TransactionId::from_bytes([1; 64]);
        let valid = || GetPalwProducerFactsResponse { available: true, chain_point: sink.to_string(), daa_score: 5, ..Default::default() };
        assert!(PalwLocks::parse(valid(), sink, 5).unwrap().outpoints.is_empty());
        assert!(PalwLocks::parse(valid(), sink, 6).is_err());
        assert!(PalwLocks::parse(valid(), TransactionId::from_bytes([2; 64]), 5).is_err());
        assert!(PalwLocks::parse(GetPalwProducerFactsResponse::default(), sink, 5).is_err());
        let mut classified = valid();
        classified.class_id = sink.to_string();
        assert!(PalwLocks::parse(classified, sink, 5).is_err());
        let mut unbound = valid();
        unbound.chain_point = TransactionId::default().to_string();
        assert!(PalwLocks::parse(unbound, TransactionId::default(), 5).is_err());
        let mut malformed = valid();
        malformed.locked_bond_outpoints.push(format!("{sink}:4294967296"));
        assert!(PalwLocks::parse(malformed, sink, 5).is_err());
        let mut repeated = valid();
        repeated.locked_bond_outpoints = vec![format!("{sink}:0"); 2];
        let dedup = PalwLocks::parse(repeated, sink, 5).unwrap();
        assert_eq!(dedup.outpoints.len(), 1);
        assert!(dedup.contains(&TransactionOutpoint::new(sink, 0)));
    }
}
