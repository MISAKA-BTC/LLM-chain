//! The test-only initial allocation changes the Genesis seen by the factory.
//! Resolve the same header before inspecting history, including on restart.
use super::{HistoryEntry, NetworkType, network::writer_history};
use crate::config::{
    Config,
    genesis::{DEVNET_GENESIS, GenesisBlock, SIMNET_GENESIS},
    premine::genesis_premine_utxos_for,
};

fn derived_genesis(config: &Config) -> Result<GenesisBlock, String> {
    let p = &config.params;
    let base = match (p.net.network_type(), p.net.suffix) {
        (NetworkType::Devnet, None) => DEVNET_GENESIS,
        (NetworkType::Simnet, None) => SIMNET_GENESIS,
        _ => return Err("preallocation requires ordinary Devnet or Simnet".into()),
    };
    if config.initial_utxo_set.is_empty() || config.palw_drill_genesis_salt.is_some() || p.is_paid_devnet() {
        return Err("expected a nonempty isolated allocation without a manifest or drill salt".into());
    }
    #[cfg(feature = "private-integration-config")]
    if config.private_population.is_some() || p.paid_devnet.is_some() {
        return Err("preallocation cannot replace a private registry".into());
    }
    let rows = genesis_premine_utxos_for(p.net);
    if rows.keys().any(|op| config.initial_utxo_set.contains_key(op)) {
        return Err("preallocation overlaps a Genesis output".into());
    }
    let derived = base.recomputed(p.utxo_commitment_scheme_at(base.daa_score), rows.iter().chain(config.initial_utxo_set.iter()));
    let g = &p.genesis;
    if g.coinbase_payload != base.coinbase_payload
        || g.hash_merkle_root != derived.hash_merkle_root
        || crate::header::Header::from(g).hash != g.hash
        || (g.hash != base.hash && g.hash != derived.hash)
    {
        return Err("preallocation differs from this network's Genesis or the original outputs".into());
    }
    Ok(derived)
}

/// Resolve the active test Genesis without mutating a rejected configuration.
pub fn apply_preallocation(config: &mut Config) -> Result<(), String> {
    let mut params = config.params.clone();
    params.genesis = derived_genesis(config)?;
    params.validate_palw_v2().map_err(|e| e.to_string())?;
    config.params = params;
    Ok(())
}

/// Never accept the shipped preimage for an allocated chain. A caller
/// reopening an active directory must already carry the derived Genesis.
pub fn checked_preallocated_history(config: &Config) -> Result<Vec<HistoryEntry>, String> {
    if derived_genesis(config)?.hash != config.params.genesis.hash {
        return Err("preallocated Genesis has not been applied to the runtime configuration".into());
    }
    config.params.validate_palw_v2().map_err(|e| e.to_string())?;
    writer_history(&config.params)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::params::mainnet_activation::{network_history, shipped_network},
        network::NetworkId,
    };
    use std::sync::Arc;

    #[test]
    fn preallocated_history_reopens_only_its_exact_outputs_and_network() {
        let net = NetworkId::new(NetworkType::Devnet);
        let mut cfg = Config::new(shipped_network(net).unwrap());
        let original = cfg.params.genesis.hash;
        use crate::config::premine::{MAIN_PREMINE_INDEX, premine_outpoint_for};
        let op = premine_outpoint_for(net, MAIN_PREMINE_INDEX);
        let entry = genesis_premine_utxos_for(net).remove(&op).unwrap();
        let mut extra = op;
        extra.index = u32::MAX;
        Arc::make_mut(&mut cfg.initial_utxo_set).insert(extra, entry.clone());
        assert!(checked_preallocated_history(&cfg).is_err());
        apply_preallocation(&mut cfg).unwrap();
        assert_ne!(cfg.params.genesis.hash, original);
        assert!(network_history(&cfg.params).is_err());
        let rows = checked_preallocated_history(&cfg).unwrap();
        apply_preallocation(&mut cfg).unwrap();
        assert_eq!(checked_preallocated_history(&cfg).unwrap(), rows);
        Arc::make_mut(&mut cfg.initial_utxo_set).get_mut(&extra).unwrap().amount -= 1;
        assert!(checked_preallocated_history(&cfg).is_err());
        assert!(apply_preallocation(&mut cfg).is_err());
        cfg.params = shipped_network(net).unwrap();
        Arc::make_mut(&mut cfg.initial_utxo_set).insert(op, entry);
        assert!(apply_preallocation(&mut cfg).is_err());
        cfg.params = shipped_network(NetworkId::new(NetworkType::Mainnet)).unwrap();
        assert!(apply_preallocation(&mut cfg).is_err());
        cfg.params = shipped_network(NetworkId::with_suffix(NetworkType::Testnet, 12)).unwrap();
        assert!(apply_preallocation(&mut cfg).is_err());
    }
}
