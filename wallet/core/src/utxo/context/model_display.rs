//! No persistent icon cache. Only a current, bracketed read can show an icon.
use super::UtxoContext;
use crate::{error::Error, result::Result, utxo::payments::{Publication, observation_guard}};
use kaspa_consensus_core::{Hash64, header::Header};
use std::sync::Arc;

fn identifier(raw: &str) -> Result<Hash64> {
    if raw.len() == 128 && let Ok(id) = raw.parse::<Hash64>() && id != Hash64::default() && id.to_string() == raw {
        return Ok(id);
    }
    Err(Error::custom("invalid display identifier"))
}

impl UtxoContext {
    /// The caller pins the expected genesis independently. Clear previous
    /// content before each read, including failed and superseded reads.
    pub async fn observe_model_display(&self, genesis: &str, model: &str) -> Result<String> {
        let (genesis, model) = (identifier(genesis)?, identifier(model)?);
        let processor = self.processor();
        let generation = processor.utxo_observation_generation();
        let network = processor.network_id()?;
        let rpc = processor.try_rpc_api().ok_or(Error::NotConnected)?;
        let session = observation_guard(&rpc, &format!("wallet/model/{model}"))?;
        let valid = || {
            session()?;
            if !self.network_matches_processor() || !processor.is_running() || !processor.is_synced()
                || processor.utxo_observation_generation() != generation || processor.network_id()? != network
                || !processor.try_rpc_api().is_some_and(|bound| Arc::ptr_eq(&bound, &rpc))
            {
                return Err(Error::StaleUtxoObservation);
            }
            Ok(())
        };
        valid()?;
        let publication = Publication::read(rpc.as_ref()).await?;
        let info = rpc.get_server_info().await?;
        if publication.genesis != genesis || !info.is_synced || info.network_id != network {
            return Err(Error::StaleUtxoObservation);
        }
        let tip = rpc.get_sink().await?.sink;
        let block = rpc.get_block(tip, false).await?;
        let header = Header::try_from(&block.header)?;
        if header.hash != tip || block.header.hash != tip || !block.verbose_data.is_some_and(|v| v.hash == tip && v.is_chain_block) {
            return Err(Error::StaleUtxoObservation);
        }
        let (display, cut) = kaspa_rpc_core::model_display::read_published(
            rpc.as_ref(), network, genesis, model, tip, header.daa_score,
        ).await?;
        publication.recheck(rpc.as_ref()).await?;
        let after = rpc.get_server_info().await?;
        if !after.is_synced || after.network_id != network || rpc.get_sink().await?.sink != tip {
            return Err(Error::StaleUtxoObservation);
        }
        valid()?;
        Ok(serde_json::json!({
            "network": network.to_string(), "genesis": genesis, "selectedTip": tip,
            "modelId": model, "daa": header.daa_score.to_string(), "display": display,
            "importEpoch":cut.import_epoch().map(|n|n.to_string()),
            "virtualGeneration":cut.virtual_generation().map(|n|n.to_string()),
            "displayOnly": true, "votesVerifiedLocally": false,
        }).to_string())
    }
}
