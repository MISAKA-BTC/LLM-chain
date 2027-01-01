//! Replay the ancestor closure of the audited sink. The index supplies transport
//! order only. No RocksDB state, trusted headers, new work, or UTXO imports.
use kaspa_consensus_core::{
    Hash64,
    block::Block,
    blockstatus::BlockStatus,
    config::{gc2_input::read_pinned_bytes, params::Params},
    merkle::calc_hash_merkle_root,
};
use kaspa_consensusmanager::ConsensusManager;
use kaspa_core::{core::Core, signals::Shutdown};
use kaspa_rpc_core::RpcBlock;
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    block: Hash64,
    path: PathBuf,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    genesis: Hash64,
    sink: Hash64,
    blocks: Vec<Entry>,
}

pub struct Replay {
    index: Index,
    before: u64,
}

fn why(error: impl std::fmt::Display) -> String {
    format!("predecessor history: {error}")
}

fn regular(path: &Path) -> Result<(), String> {
    if !path.is_absolute() || path.canonicalize().map_err(why)? != path || !path.is_file() {
        return Err(why("noncanonical archive member"));
    }
    Ok(())
}

impl Entry {
    fn read(&self, before: u64) -> Result<Block, String> {
        regular(&self.path)?;
        // Local read budget for an individual RPC file. Consensus verifies
        // each block's own size, mass, proof of work and transaction limits.
        let bytes = read_pinned_bytes(&self.path, &self.sha256, 64 << 20)?;
        let rpc: RpcBlock = serde_json::from_slice(&bytes).map_err(why)?;
        if rpc.header.hash != self.block {
            return Err(why("different RPC block"));
        }
        let block = Block::try_from(rpc).map_err(why)?;
        if block.hash() != self.block
            || block.header.daa_score >= before
            || block.transactions.is_empty()
            || block.header.direct_parents().is_empty()
            || calc_hash_merkle_root(block.transactions.iter()) != block.header.hash_merkle_root
        {
            return Err(why("changed, incomplete or post-activation block"));
        }
        Ok(block)
    }
}

// Verify closure backwards before submitting anything. A shared parent may
// satisfy several edges, but an unrelated row or second copy is never input.
fn closure(index: &Index, mut read: impl FnMut(&Entry) -> Result<Vec<Hash64>, String>) -> Result<(), String> {
    if index.sink == index.genesis || index.blocks.is_empty() {
        return Err(why("expected nonempty predecessor history"));
    }
    let mut pending = BTreeSet::from([index.sink]);
    let mut seen = BTreeSet::new();
    for row in index.blocks.iter().rev() {
        if row.block == index.genesis || !pending.remove(&row.block) || !seen.insert(row.block) {
            return Err(why("not a unique parent-first history"));
        }
        let parents = read(row)?;
        if parents.is_empty() || parents.iter().any(|p| seen.contains(p)) {
            return Err(why("missing or out-of-order parent"));
        }
        pending.extend(parents);
    }
    if pending != BTreeSet::from([index.genesis]) {
        return Err(why("history does not terminate at the pinned genesis"));
    }
    Ok(())
}

impl Replay {
    pub fn load(params: &Params, path: &Path, pin: &str) -> Result<Self, String> {
        super::require_audited_prefix(params)?;
        let profile = params.isolated_gc2_profile().ok_or_else(|| why("missing audited P2"))?;
        let manifest = profile.manifest();
        regular(path)?;
        let index: Index = serde_json::from_slice(&read_pinned_bytes(path, pin, 8 << 20)?).map_err(why)?;
        if index.genesis != params.genesis.hash || index.sink != manifest.bootstrap.block {
            return Err(why("index is not for the audited predecessor"));
        }
        let before = manifest.activation_daa;
        closure(&index, |row| {
            if row.path.parent() != path.parent() || row.path.file_name().and_then(|s| s.to_str()) != Some(row.sha256.as_str()) {
                return Err(why("body outside the original capture"));
            }
            Ok(row.read(before)?.header.direct_parents().to_vec())
        })?;
        Ok(Self { index, before })
    }

    async fn validate(&self, core: &Arc<Core>, manager: &ConsensusManager) -> Result<(), String> {
        let instance = manager.consensus();
        {
            let session = instance.session_blocking().await;
            if session.get_checked_sink_v1().map_err(why)? != self.index.genesis {
                return Err(why("expected a fresh genesis"));
            }
        }
        for row in &self.index.blocks {
            let block = row.read(self.before)?;
            let session = instance.unguarded_session_blocking();
            if !core.keep_running.load(Ordering::SeqCst)
                || !manager.is_current_consensus_v1(&*session)
                || session.is_consensus_in_transitional_ibd_state()
                || !kaspa_utils::storage_budget::global_writable()
            {
                return Err(why("startup stopped, changed generation, import or storage hold"));
            }
            let tasks = session.validate_and_insert_block(block);
            tasks.block_task.await.map_err(why)?;
            let status = tasks.virtual_state_task.await.map_err(why)?;
            if !status.is_utxo_valid_or_pending() {
                return Err(why("block did not pass ordinary validation"));
            }
        }
        let session = instance.session_blocking().await;
        if !manager.is_current_consensus_v1(&*session)
            || session.get_checked_sink_v1().map_err(why)? != self.index.sink
            || session.get_block_status_checked_v1(self.index.sink).map_err(why)? != Some(BlockStatus::StatusUTXOValid)
        {
            return Err(why("selected sink differs after ordinary replay"));
        }
        Ok(())
    }

    pub fn run(
        self,
        runtime: &crate::daemon::Runtime,
        args: &crate::args::Args,
        budget: i32,
        config: kaspa_consensus_core::config::Config,
        follow: bool,
    ) -> Result<(), String> {
        let capture = follow.then(|| super::fleet::prepare(&config.params)).transpose()?;
        let (core, rpc) = super::super::private_runtime(runtime, args, budget, config, None, capture.clone())?;
        Arc::new(kaspa_core::signals::Signals::new(&core)).init();
        drop(rpc);
        let manager = Arc::downcast::<ConsensusManager>(
            core.find(ConsensusManager::IDENT).ok_or_else(|| why("missing consensus manager"))?.into_any_arc(),
        )
        .map_err(|_| why("wrong consensus service"))?;
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(why)?;
        let workers = core.start();
        let result = runtime.block_on(async {
            self.validate(&core, &manager).await?;
            eprintln!("Replayed audited predecessor {}", self.index.sink);
            if let Some(target) = &capture {
                let flow = target.get().ok_or("prefix networking not initialized")?;
                let listen = args.listen.ok_or("missing private listener")?.normalize(0);
                super::fleet::advance(&core, flow, listen.into(), self.index.sink).await?;
            }
            Ok::<(), String>(())
        });
        drop(capture);
        drop(manager);
        if result.is_err() {
            core.shutdown();
        }
        core.join(workers);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }
    #[test]
    fn body_requires_pin_header_transactions_and_pre_activation_daa() {
        use kaspa_consensus_core::{
            config::{gc2_input::sha256_reader, genesis::DEVNET_GENESIS},
            header::Header,
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap().join("body");
        let mut header = Header::from(&DEVNET_GENESIS);
        header.daa_score = 1;
        header.parents_by_level = vec![vec![DEVNET_GENESIS.hash]].try_into().unwrap();
        header.finalize();
        let block = Block::new(header, DEVNET_GENESIS.build_genesis_transactions());
        let store = |rpc: &RpcBlock| {
            let bytes = serde_json::to_vec(rpc).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            Entry { block: block.hash(), path: path.clone(), sha256: sha256_reader(bytes.as_slice()).unwrap() }
        };
        let mut rpc = RpcBlock::from(&block);
        let row = store(&rpc);
        assert_eq!(row.read(2).unwrap().hash(), block.hash());
        assert!(row.read(1).is_err());
        rpc.header.nonce ^= 1;
        assert!(store(&rpc).read(2).is_err());
        assert!(row.read(2).is_err());
        rpc.header.nonce ^= 1;
        rpc.transactions[0].payload.push(1);
        assert!(store(&rpc).read(2).is_err());
        rpc.transactions.clear();
        assert!(store(&rpc).read(2).is_err());
    }

    fn verify(order: &[u8]) -> Result<(), String> {
        let blocks = order.iter().map(|&n| Entry { block: h(n), path: PathBuf::new(), sha256: String::new() }).collect();
        closure(&Index { genesis: h(1), sink: h(4), blocks }, |row| match row.block {
            id if id == h(4) => Ok(vec![h(2), h(3)]),
            id if id == h(3) => Ok(vec![h(2)]),
            _ => Ok(vec![h(1)]),
        })
    }
    #[test]
    fn audited_prefix_only_accepts_complete_ordered_dag() {
        verify(&[2, 3, 4]).unwrap();
        for order in [&[][..], &[2, 4], &[3, 2, 4], &[2, 2, 3, 4], &[2, 3, 5, 4], &[1, 2, 3, 4], &[2, 3]] {
            assert!(verify(order).is_err());
        }
    }
}
