//! Persist the exact fee-paying signatures before the first RPC send.
use crate::{CliError, CliResult, node::Ctx, exit, wallet};
use kaspa_consensus_core::{Hash64, hashing::tx::hash, tx::Transaction};
use kaspa_rpc_core::{RpcTransaction, api::rpc::RpcApi};
use serde::{Deserialize, Serialize};
use std::{fs::File, path::Path};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SignedStage {
    genesis: Hash64,
    pinned_block: Hash64,
    source_parent: Hash64,
    transactions: Vec<RpcTransaction>,
}

fn error(reason: impl ToString) -> CliError {
    CliError::new(exit::GENERIC, reason.to_string())
}

pub fn save(path: &Path, pinned_block: Hash64, genesis: Hash64, packet: &serde_json::Value) -> CliResult {
    let result = packet.get("result").unwrap_or(packet);
    let transactions: Vec<RpcTransaction> = serde_json::from_value(result["transactions"].clone()).map_err(error)?;
    if result["outcome"].as_str() == Some("ticket_misses_target") {
        if !transactions.is_empty() {
            return Err(error("a losing ticket cannot carry signed transactions"));
        }
        // An existing file could be mistaken for the result of this attempt.
        return match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(error(e)),
            Ok(_) => Err(error("ticket missed target; output path already belongs to an earlier packet")),
        };
    }
    if transactions.is_empty() {
        return Err(error("signed stage contains no transactions"));
    }
    let source_parent = serde_json::from_value(packet["point"].clone()).map_err(error)?;
    let stage = SignedStage { genesis, pinned_block, source_parent, transactions };
    let directory = path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut pending = tempfile::NamedTempFile::new_in(directory).map_err(error)?;
    serde_json::to_writer(&mut pending, &stage).map_err(error)?;
    pending.as_file().sync_all().map_err(error)?;
    pending.persist_noclobber(path).map_err(error)?;
    File::open(directory).and_then(|dir| dir.sync_all()).map_err(error)
}

pub async fn prepare_tb1_binding(
    ctx: &Ctx, pinned: Hash64, assignment: Hash64, seat: u8, owner: &Path, custody: &Path, funding: &Path, destination: &Path,
) -> CliResult {
    use misaka_cli::paid_hex64;
    let node = wallet::connect(ctx).await?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("TB1 key registration requires the current sink"));
    }
    let view = misaka_palw_sdk::state_carriage_rpc::fetch_state_carriage_v1(&node.client, &node.params, pinned)
        .await.map_err(error)?;
    let input: paid_hex64::Funding = serde_json::from_slice(&paid_hex64::read(funding, 64 << 10).map_err(error)?).map_err(error)?;
    let address = kaspa_txscript::extract_script_pub_key_address(&input.output.script_public_key, node.params.prefix()).map_err(error)?;
    let available = wallet::page_all(&node, &address).await?;
    if !available.iter().any(|u| u.selectable() && u.outpoint == input.point && u.amount == input.output.value
        && u.entry.script_public_key == input.output.script_public_key && u.entry.block_daa_score == input.accepting_daa) {
        return Err(error("TB1 fee input differs from a spendable wallet output"));
    }
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("selected tip changed during TB1 key registration review"));
    }
    let packet = paid_hex64::prepare_tb1_key_binding(&node.params, &view.state, assignment, seat, owner, custody, input).map_err(error)?;
    save(destination, pinned, node.params.genesis.hash, &packet)?;
    println!("{packet}");
    Ok(())
}

pub async fn submit(ctx: &Ctx, path: &Path) -> CliResult {
    let stage: SignedStage = serde_json::from_reader(File::open(path).map_err(error)?).map_err(error)?;
    let node = wallet::connect(ctx).await?;
    if stage.genesis != node.params.genesis.hash {
        return Err(error("signed stage belongs to another genesis"));
    }
    let view = misaka_palw_sdk::state_carriage_rpc::fetch_state_carriage_v1(&node.client, &node.params, stage.pinned_block)
        .await.map_err(error)?;
    let pinned = node.client.get_block(stage.pinned_block, false).await.map_err(error)?;
    if !pinned.verbose_data.is_some_and(|block| block.is_chain_block && block.hash == stage.pinned_block
        && block.selected_parent_hash == stage.source_parent)
    {
        return Err(error("the signed stage preparation is outside the selected chain"));
    }
    if view.parent != stage.source_parent {
        return Err(error("signed stage differs from its pinned parent"));
    }
    // Parse the whole group before the first send. RPC accepts individual carriers.
    let native = stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    if native.is_empty() || native.iter().any(|tx| tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE) {
        return Err(error("stage has no funded lifecycle group"));
    }
    for (wire, expected) in stage.transactions.into_iter().zip(&native) {
        let id = expected.id();
        match node.client.submit_transaction(wire, false).await {
            Ok(actual) if actual == id => (),
            Ok(_) => return Err(error("node returned a different carrier ID")),
            Err(reason) => {
                let live = node.client.get_mempool_entry(id, false, false).await
                    .ok().and_then(|entry| Transaction::try_from(entry.transaction).ok());
                if !live.is_some_and(|tx| hash(&tx) == hash(expected)) {
                    return Err(error(format!("carrier {id}: {reason}")));
                }
            }
        }
    }
    println!("{}", serde_json::json!({"transactionIds":native.iter().map(Transaction::id).collect::<Vec<_>>()}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_losing_attempt_does_not_create_a_submission_packet() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("stage.json");
        let id = Hash64::default();
        let miss = json!({"point":id,"result":{"outcome":"ticket_misses_target","transactions":[]}});
        assert!(save(&path, id, id, &miss).is_ok());
        assert!(!path.exists());
        assert!(save(&path, id, id, &json!({"point":id,"transactions":[]})).is_err());
        std::fs::write(&path, b"previous packet").unwrap();
        assert!(save(&path, id, id, &miss).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"previous packet");
    }
}
