use crate::imports::*;
use kaspa_consensus_core::tx::TransactionOutpoint;
use kaspa_rpc_core::GetPalwProducerFactsResponse;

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
    pub(crate) fn parse(facts: GetPalwProducerFactsResponse, sink: TransactionId, daa: u64) -> Result<Self> {
        if !facts.available || facts.chain_point.parse::<TransactionId>().ok() != Some(sink) || facts.daa_score != daa {
            return Err(unavailable());
        }
        let outpoints = facts
            .locked_bond_outpoints
            .into_iter()
            .map(|value| {
                let (transaction_id, index) = value.split_once(':').ok_or_else(unavailable)?;
                Ok(TransactionOutpoint::new(
                    transaction_id.parse().map_err(|_| unavailable())?,
                    index.parse().map_err(|_| unavailable())?,
                ))
            })
            .collect::<Result<_>>()?;
        Ok(Self { outpoints })
    }

    pub(crate) fn contains(&self, point: &TransactionOutpoint) -> bool {
        self.outpoints.contains(point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classless_snapshot_requires_matching_identity_even_when_empty() {
        let sink = TransactionId::from_bytes([1; 64]);
        let valid =
            || GetPalwProducerFactsResponse { available: true, chain_point: sink.to_string(), daa_score: 5, ..Default::default() };
        assert!(PalwLocks::parse(valid(), sink, 5).unwrap().outpoints.is_empty());
        assert!(PalwLocks::parse(valid(), sink, 6).is_err());
        assert!(PalwLocks::parse(valid(), TransactionId::from_bytes([2; 64]), 5).is_err());
        assert!(PalwLocks::parse(GetPalwProducerFactsResponse::default(), sink, 5).is_err());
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
