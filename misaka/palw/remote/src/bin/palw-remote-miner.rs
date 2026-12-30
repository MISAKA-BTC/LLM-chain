//! `palw-remote-miner` — an ordinary PALW attempt miner that runs **no `kaspad`** (RFC-0009 stage A).
//!
//! ```text
//!   palw-remote-miner --network testnet-12 --rpc nodeA:17210,nodeB:17210,nodeC:17210 \
//!     --bond <txid>:<index> --class <class id> --artifact-root <root> --pay-address <addr> \
//!     --key-file <seed> --checkpoint <daa>:<block hash> [--pin <block hash>] \
//!     --executor-cmd <program> [--executor-arg <arg> …] --state-dir <dir> [--steps N] [--poll-secs N]
//!     [--verify-headers [--fork-choice-issuer <label>=<pubkey file> … --fork-choice-attestations <dir>]]
//!     [--pin <block hash> --native-provider <txid>:<index>=tcp://<host>:<port>=<pubkey hex|@file> … [--native-max-body-mib N]]
//! ```
//!
//! **RFC-0009 L2 by attestation (option D).** With `--verify-headers`, `--fork-choice-issuer` names an issuer YOU chose (its label and
//! its ML-DSA-87 public key, `palw-fork-choice-issuer --print-public-key`) and `--fork-choice-attestations` the directory its signed
//! attestations arrive in. Each step asks every node for op-203 openings (`getPalwForkChoiceOpening`), opens the attested roots, walks
//! the selected chain and weighs competing tips with the node's own decision functions; L1 + L2 + L3 → `VERIFIED_REMOTE`, the issuer
//! named on the `mode` event's `l2` line. A stale attestation, an issuer you did not name, an opening that does not hash to the attested
//! root, or a view the chain contradicts never lifts the class; a hidden tip or an unweighable conflict is a STOP. Below
//! `palw_fork_choice_commitment_v1` (dormant on every network, so today everywhere) no opening exists and L2 stays unverified.
//!
//! It reads the chain through several nodes (`getBlockDagInfo`, `getBlockTemplate`, `getPalwProducerFacts`), refuses on any disagreement, a
//! stale template, a foreign class or a bond whose registered key is not the one it holds, runs the miner's OWN executor, signs once and only on a
//! win, re-checks a fresh quorum, and submits the finished block to every node. **The node validates the block independently**; nothing here is an
//! authority. Facts read from nodes are `UNVERIFIED_REMOTE_STATE` unless `--pin` proves the bond against a block you pinned.
//!
//! **The executor is not part of this binary.** The model backend lives in `kaspad/src/palw_backends` and has not been extracted (recorded as a
//! gap); `--executor-cmd` is the seam: the program is run with the job anchor in `PALW_ANCHOR` (128 hex) and must print one JSON object on stdout,
//! `{"trace_root":"…","output_root":"…","execution_root":"…","trace_manifest_root":"…","trace_chunk_count":N,"material_file":"<path>"}` (roots are
//! 128 hex). There is deliberately no built-in "demo" executor: an attempt whose execution a Panel cannot replay is fraud, and a miner must not be
//! one flag away from producing one.
//!
//! Prefix a JSON wRPC URL with `json+` in `--rpc`. Unprefixed endpoints use Borsh.
//!
//! **Keeping the material.** The Panel pulls the capture from the miner (or a provider). The file is kept under `--state-dir/material/<attempt
//! id>`; until the independent DA transport serves it for you (`misaka_palw_remote::evidence`), this machine must stay up and serve it — "the PC can
//! be off after claiming" is NOT claimed here.

#![allow(warnings)]
use std::cell::RefCell;
use std::path::{Path, PathBuf};

use kaspa_consensus_core::block::Block;
use kaspa_consensus_core::dns_finality::{PalwAttemptSignRecordV1, SignedEpochCheckOutcome};
use kaspa_consensus_core::network::NetworkId;
use kaspa_consensus_core::palw_attempt_v2::{
    PALW_ATTEMPT_V2_MLDSA87_CONTEXT, PalwAttemptExecutionV1, PalwAttemptUnsignedV2, palw_network_domain_v2_for,
};
use kaspa_consensus_core::pq_accounts::trust_anchor;
use kaspa_consensus_core::tx::TransactionOutpoint;
use kaspa_hashes::Hash64;
use kaspa_pq_validator_core::{ValidatorKey, load_validator_seed};
use kaspa_rpc_core::api::rpc::RpcApi;
use kaspa_wrpc_client::{
    KaspaRpcClient, WrpcEncoding,
    client::{ConnectOptions, ConnectStrategy},
};
use misaka_palw_remote::attempt::{AttemptExecutor, AttemptParams, AttemptSigner, ExecutedAttempt};
use misaka_palw_remote::checkpoint::Checkpoint;
use misaka_palw_remote::miner::{
    BlockObservation, BlockState, BlockTracker, MinerConfig, MinerHalt, MinerState, NodeTemplate, RemoteNode, StepOutcome,
    step_with_custody_and_retention,
};
use misaka_palw_remote::relay::{RelayFailure, Reply};
use misaka_palw_remote::template::{TemplatePolicy, producer_facts_from_wire_v1};
use misaka_palw_remote::view::{CheckpointStatus, NodeFacts, QuorumPolicy, ViewError};

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("[palw-remote-miner] fatal: {msg}");
    std::process::exit(1);
}

fn hash(what: &str, text: &str) -> Hash64 {
    text.trim().parse::<Hash64>().unwrap_or_else(|_| die(format!("{what} {text:?} is not a 128-hex hash")))
}

fn outpoint(text: &str) -> TransactionOutpoint {
    let (txid, index) = text.rsplit_once(':').unwrap_or_else(|| die(format!("--bond {text:?} is not <txid>:<index>")));
    TransactionOutpoint::new(hash("--bond txid", txid), index.parse().unwrap_or_else(|_| die("--bond index is not a number")))
}

// ---------------------------------------------------------------------------------------------------------------------------
// The nodes
// ---------------------------------------------------------------------------------------------------------------------------

struct WrpcNode<'a> {
    endpoint: String,
    p2p_id: String,
    network: String,
    network_domain: Hash64,
    runtime: &'a tokio::runtime::Runtime,
    client: KaspaRpcClient,
    pay_address: kaspa_addresses::Address,
    class_id: String,
    bond: TransactionOutpoint,
}

// A pending request may have already delivered the original block. Never
// treat loss of local custody after the first poll as a peer rejection.
async fn guarded_block_send<P, T>(
    request: impl std::future::Future<Output = T>,
    mut acquire: impl FnMut() -> std::io::Result<Option<P>>,
) -> Result<T, Reply> {
    use std::task::Poll;
    let mut request = std::pin::pin!(request);
    let mut started = false;
    std::future::poll_fn(|cx| {
        let lease = match acquire() {
            Ok(Some(lease)) => lease,
            _ if started => return Poll::Ready(Err(Reply::Unreachable("issuer stopped; reconcile the original block".into()))),
            Err(e) => return Poll::Ready(Err(Reply::Held(e.to_string()))),
            Ok(None) => return Poll::Ready(Err(Reply::Held("issuer binding lost".into()))),
        };
        started = true;
        let result = request.as_mut().poll(cx);
        drop(lease);
        if result.is_ready() && !matches!(acquire(), Ok(Some(_))) {
            return Poll::Ready(Err(Reply::Unreachable("issuer stopped during dispatch, reconcile the original block".into())));
        }
        result.map(Ok)
    })
    .await
}

// A retired claim can still have a vesting row. Missing rows from a
// truncated page do not establish disappearance or authorize a retry.
fn select_claim(rows: &kaspa_rpc_core::GetPalwClaimsResponse, id: Hash64) -> Result<Option<&kaspa_rpc_core::RpcPalwClaimRow>, String> {
    let wanted = id.to_string();
    let mut matching = rows.claims.iter().chain(&rows.vesting_only_rows).filter(|r| r.claim_id == wanted);
    let row = matching.next();
    if matching.next().is_some() || (row.is_none() && (rows.truncated || rows.vesting_only_truncated)) {
        return Err("ambiguous or truncated claim observation".into());
    }
    if let Some(r) = row
        && matches!(r.phase.as_str(), "final" | "voided")
        && (r.phase_daa < r.accepted_daa || r.phase_daa > rows.tip_daa)
    {
        return Err("terminal claim outside the observed ledger interval".into());
    }
    Ok(row)
}

impl WrpcNode<'_> {
    /// What this node says about OUR attempt's claim (the attempt id is the claim id): the claim row under our bond, if the chain holds it. The
    /// claim tracker turns it into a state and refuses to call a row naming another executor bond ours.
    fn claim_observation(&self, claim_id: Hash64) -> Result<misaka_palw_remote::track::ChainObservation, String> {
        use misaka_palw_remote::track::{ChainObservation, ClaimObs, ClaimPhaseObs};
        let info = self.runtime.block_on(self.client.get_block_dag_info()).map_err(|e| e.to_string())?;
        let rows = self
            .runtime
            .block_on(self.client.get_palw_claims(
                format!("{}:{}", self.bond.transaction_id, self.bond.index),
                "executor".into(),
                true,
                0,
            ))
            .map_err(|e| format!("getPalwClaims: {e}"))?;
        let after = self.chain_facts().map_err(|e| e.0)?;
        if !rows.available
            || rows.role != "executor"
            || rows.bond != format!("{}:{}", self.bond.transaction_id, self.bond.index)
            || after.network_id != self.network
            || after.sink != info.sink
            || after.virtual_daa != info.virtual_daa_score
        {
            return Err("unavailable or inconsistent claim observation".into());
        }
        let row = select_claim(&rows, claim_id)?;
        let claim = match row {
            None => None,
            Some(r) => {
                let (txid, index) = r.executor_bond.split_once(':').ok_or("the node's executor_bond is not txid:index")?;
                let bond = TransactionOutpoint::new(
                    txid.parse::<Hash64>().map_err(|_| "the node's executor_bond is not a 128-hex id")?,
                    index.parse::<u32>().map_err(|e| e.to_string())?,
                );
                let phase = match r.phase.as_str() {
                    "provisional" => ClaimPhaseObs::Provisional,
                    "panel_bound" => ClaimPhaseObs::PanelBound,
                    "receipt_licensed" => ClaimPhaseObs::ReceiptLicensed { licensed_daa: r.phase_daa },
                    "final" => ClaimPhaseObs::Final { final_daa: r.phase_daa },
                    "voided" => ClaimPhaseObs::Voided { voided_daa: r.phase_daa },
                    other => return Err(format!("the node reports a claim phase this client does not know: {other:?}")),
                };
                Some(ClaimObs {
                    executor_bond: bond,
                    accepted_block: r.accepted_block.parse().unwrap_or_default(),
                    accepted_daa: r.accepted_daa,
                    phase,
                })
            }
        };
        Ok(ChainObservation { sink: info.sink, virtual_daa: info.virtual_daa_score, tx_in_mempool: false, claim })
    }
}

// The template and producer facts are separate RPCs. A positive response
// for another candidate must veto the step even if two peers still agree.
// Keep the node's original refusal when one was supplied.
fn candidate_hold(
    reason: &str,
    template_daa: u64,
    facts_daa: u64,
    point: Hash64,
    network: &str,
    read: impl FnOnce() -> Result<NodeFacts, ViewError>,
) -> Result<String, String> {
    if !reason.is_empty() {
        return Ok(reason.to_owned());
    }
    if template_daa != facts_daa {
        return Ok(format!("template DAA {template_daa} differs from producer facts DAA {facts_daa}"));
    }
    let after = read().map_err(|e| e.0)?;
    if after.network_id != network || facts_daa != after.virtual_daa || point != after.sink {
        return Ok("network, selected parent or candidate DAA changed while obtaining producer facts".into());
    }
    Ok(String::new())
}

impl RemoteNode for WrpcNode<'_> {
    fn node_id(&self) -> &str {
        &self.endpoint
    }

    fn chain_facts(&self) -> Result<NodeFacts, ViewError> {
        let info = self.runtime.block_on(self.client.get_block_dag_info()).map_err(|e| ViewError(e.to_string()))?;
        let peer = self.runtime.block_on(self.client.get_info()).map_err(|e| ViewError(e.to_string()))?;
        if !peer.is_synced || peer.p2p_id != self.p2p_id {
            return Err(ViewError(format!("{} is unsynced or changed its node ID", self.endpoint)));
        }
        Ok(NodeFacts {
            network_id: info.network.to_string(),
            sink: info.sink,
            virtual_daa: info.virtual_daa_score,
            pruning_point: info.pruning_point_hash,
        })
    }

    fn checkpoint_status(&self, checkpoint: &Checkpoint) -> Result<CheckpointStatus, ViewError> {
        match self.runtime.block_on(self.client.get_block(checkpoint.block_hash, false)) {
            Ok(block) => {
                let header = kaspa_consensus_core::header::Header::try_from(&block.header).map_err(|e| ViewError(e.to_string()))?;
                if header.hash != checkpoint.block_hash || header.daa_score != checkpoint.daa_score {
                    return Ok(CheckpointStatus::Conflicts);
                }
                Ok(match block.verbose_data {
                    Some(v) if v.is_chain_block => CheckpointStatus::OnChain,
                    Some(_) => CheckpointStatus::Conflicts,
                    None => CheckpointStatus::Unknown,
                })
            }
            // A node that does not know the block says nothing about the chain: silence, not a fork.
            Err(_) => Ok(CheckpointStatus::Unknown),
        }
    }

    fn fetch_template(&self) -> Result<NodeTemplate, String> {
        let t = self
            .runtime
            .block_on(self.client.get_block_template(kaspa_rpc_core::RpcAddress::from(self.pay_address.clone()), Vec::new()))
            .map_err(|e| format!("getBlockTemplate: {e}"))?;
        if !t.is_synced {
            return Err("the node reports it is not synced".into());
        }
        let block = Block::try_from(t.block).map_err(|e| format!("the template does not convert: {e}"))?;
        let f = self
            .runtime
            .block_on(self.client.get_palw_producer_facts(
                self.class_id.clone(),
                self.bond.transaction_id.to_string(),
                self.bond.index,
                true,
            ))
            .map_err(|e| format!("getPalwProducerFacts: {e}"))?;
        if !f.available {
            return Err("the node has no PALW producer facts (not a ConsensusV2 network, or no state yet)".into());
        }
        let mut facts = producer_facts_from_wire_v1(
            &f.chain_point,
            &f.class_id,
            &f.artifact_root,
            &f.class_target,
            f.pwu,
            f.min_trace_retention_daa,
            &f.bond_registered_pubkey,
            &f.not_ready_reason,
        )?;
        // A transport error is silence. Never convert an explicit denial
        // into silence because a subsequent status read failed.
        facts.not_ready_reason =
            candidate_hold(&facts.not_ready_reason, block.header.daa_score, f.daa_score, facts.chain_point, &self.network, || {
                self.chain_facts()
            })?;
        Ok(NodeTemplate { block, facts })
    }

    fn submit_block(&self, block: &Block) -> Reply {
        let hash = block.header.hash;
        let raw = kaspa_rpc_core::RpcRawBlock::from(block);
        let Ok(destination) = self.network.parse::<NetworkId>() else {
            return Reply::Held("unknown block destination".into());
        };
        let session = self.client.read_session();
        let acquire = || {
            let lease = trust_anchor::dispatch_permit(self.network_domain, destination)?;
            if lease.is_some() && !self.client.same_read_session(&session) {
                return Err(std::io::Error::other("protected block submission connection changed"));
            }
            Ok(lease)
        };
        let guarded = match acquire() {
            Ok(lease) => lease.is_some(),
            Err(e) => return Reply::Held(e.to_string()),
        };
        let submit = async { self.client.submit_block(raw, false).await };
        let reply = if guarded {
            match self.runtime.block_on(async {
                tokio::time::timeout(std::time::Duration::from_secs(10), guarded_block_send(submit, acquire)).await
            }) {
                Ok(Ok(result)) => result,
                Ok(Err(held)) => return held,
                Err(_) => return Reply::Unreachable("issuer submission status unknown".into()),
            }
        } else {
            self.runtime.block_on(submit)
        };
        match reply {
            Ok(r) if r.report.is_success() => Reply::Accepted(hash),
            Ok(r) => Reply::Refused(format!("{:?}", r.report)),
            Err(e) => {
                let text = e.to_string();
                // Believed only for OUR hash: a sentence cannot make us count a block this node never held.
                if (text.to_lowercase().contains("already") || text.to_lowercase().contains("duplicate"))
                    && text.contains(&hash.to_string())
                {
                    Reply::AlreadyKnown(hash)
                } else {
                    Reply::Unreachable(text)
                }
            }
        }
    }

    fn observe_block(&self, block_hash: Hash64) -> Result<BlockObservation, String> {
        let info = self.chain_facts().map_err(|e| e.0)?;
        if info.network_id != self.network {
            return Err("network changed while tracking a submission".into());
        }
        let (known, is_chain_block, daa_score) = match self.runtime.block_on(self.client.get_block(block_hash, false)) {
            Ok(b) => {
                let header = kaspa_consensus_core::header::Header::try_from(&b.header).map_err(|e| e.to_string())?;
                if header.hash != block_hash {
                    return Err("unexpected hash in block observation".into());
                }
                (true, b.verbose_data.ok_or("missing block status")?.is_chain_block, header.daa_score)
            }
            // An unavailable respondent cannot attest that the block is missing.
            Err(e) if e.to_string().contains(&format!("cannot find header {block_hash}")) => (false, false, 0),
            Err(e) => return Err(e.to_string()),
        };
        Ok(BlockObservation { sink: info.sink, virtual_daa: info.virtual_daa, known, is_chain_block, daa_score })
    }
    /// L1's input: the checkpoint's header, then every block the node's selected chain adds after it (`getVirtualChainFromBlock`), each
    /// header fetched by hash. Never trusted — `verify_header_chain_v1` judges the bytes.
    fn header_chain(&self, from: Hash64) -> Result<Vec<kaspa_consensus_core::header::Header>, String> {
        let first = self.runtime.block_on(self.client.get_block(from, false)).map_err(|e| format!("getBlock({from}): {e}"))?;
        let mut out = vec![kaspa_consensus_core::header::Header::try_from(&first.header).map_err(|e| e.to_string())?];
        let added = self
            .runtime
            .block_on(self.client.get_virtual_chain_from_block(from, false, None))
            .map_err(|e| format!("getVirtualChainFromBlock: {e}"))?;
        if !added.removed_chain_block_hashes.is_empty() {
            return Err("the checkpoint is not on this node's selected chain".into());
        }
        for hash in added.added_chain_block_hashes.iter().take(misaka_palw_remote::verify::VerifyLimitsV1::default().max_headers) {
            let b = self.runtime.block_on(self.client.get_block(*hash, false)).map_err(|e| format!("getBlock({hash}): {e}"))?;
            out.push(kaspa_consensus_core::header::Header::try_from(&b.header).map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    /// L3's input: op 202 at `block`.
    fn state_proof(
        &self,
        block: Hash64,
        collection: &str,
    ) -> Result<(kaspa_consensus_core::header::Header, kaspa_consensus_core::palw_state_proof_v1::PalwFactProofV1), String> {
        let proof = self
            .runtime
            .block_on(self.client.get_palw_state_proof(kaspa_rpc_core::GetPalwStateProofRequest {
                block_hash: block.to_string(),
                collection: collection.into(),
            }))
            .map_err(|e| format!("getPalwStateProof: {e}"))?;
        if !proof.available {
            return Err(format!("{} cannot prove {collection} at {block}: {}", self.endpoint, proof.reason));
        }
        let header = kaspa_consensus_core::header::Header::try_from(&proof.header.ok_or("the proof carries no header")?)
            .map_err(|e| e.to_string())?;
        let fact = misaka_palw_remote::proof::proof_from_parts_v1(
            proof.state_preimage,
            collection,
            proof.rows.into_iter().map(|r| (r.key, r.value)).collect(),
        );
        Ok((header, fact))
    }

    /// RFC-0009 L2's input: op 203's openings of `blocks`' post-states (untrusted; `misaka_palw_remote::l2` checks each against a root).
    fn fork_choice_openings(
        &self,
        blocks: &[Hash64],
    ) -> Result<Vec<kaspa_consensus_core::palw_fork_choice_commitment_v1::PalwForkChoiceOpeningV1>, String> {
        let served = self
            .runtime
            .block_on(self.client.get_palw_fork_choice_opening(kaspa_rpc_core::GetPalwForkChoiceOpeningRequest {
                block_hashes: blocks.iter().map(|b| b.to_string()).collect(),
                ..Default::default()
            }))
            .map_err(|e| format!("getPalwForkChoiceOpening: {e}"))?;
        if !served.available {
            return Err(format!("{} serves no fork-choice opening: {}", self.endpoint, served.reason));
        }
        Ok(served
            .entries
            .iter()
            .filter(|e| e.available)
            .filter_map(|e| misaka_palw_remote::l2::opening_from_wire_v1(&e.leaf, &e.inner_root))
            .collect())
    }

    /// RFC09: op 203 v2's committed leaves (untrusted; `misaka_palw_remote::l2_rule_e` verifies each with the full node's readers).
    fn fork_choice_committed_v2(
        &self,
        blocks: &[Hash64],
        window_above_blue: Option<u64>,
        bonds: &[kaspa_consensus_core::palw_state_v2::PalwBondKeyV2],
    ) -> Result<Vec<misaka_palw_remote::l2_rule_e::CommittedServedV2>, String> {
        let registry_bonds: Vec<String> =
            bonds.iter().map(|b| faster_hex::hex_string(&borsh::to_vec(b).expect("a bond key serializes"))).collect();
        let served = self
            .runtime
            .block_on(self.client.get_palw_fork_choice_opening(kaspa_rpc_core::GetPalwForkChoiceOpeningRequest {
                block_hashes: blocks.iter().map(|b| b.to_string()).collect(),
                rule_e_window_above_blue: window_above_blue,
                registry_bonds,
            }))
            .map_err(|e| format!("getPalwForkChoiceOpening: {e}"))?;
        if !served.available {
            return Err(format!("{} serves no fork-choice opening: {}", self.endpoint, served.reason));
        }
        Ok(served
            .entries
            .iter()
            .filter(|e| e.available)
            .filter_map(|e| {
                misaka_palw_remote::l2_rule_e::committed_entry_from_wire_v2(
                    &e.block_hash,
                    &e.committed_leaf,
                    &e.inner_root,
                    window_above_blue,
                    &e.rule_e_window,
                    &e.registry_openings,
                    bonds,
                )
            })
            .collect())
    }

    fn ruleset(&self) -> Result<misaka_palw_remote::verify::NodeRulesetV1, String> {
        let info = self.runtime.block_on(self.client.get_block_dag_info()).map_err(|e| e.to_string())?;
        let status = self.runtime.block_on(self.client.get_palw_node_status()).map_err(|e| format!("getPalwNodeStatus: {e}"))?;
        Ok(misaka_palw_remote::verify::NodeRulesetV1 {
            network_id: info.network.to_string(),
            // Version 4+: the genesis the node runs (a drill answers to `testnet-12` on another genesis); empty from an older node.
            genesis: (!status.genesis_hash.is_empty()).then(|| status.genesis_hash.clone()),
            consensus_params_id: status.consensus_params_id,
            consensus_schedule_id: status.consensus_schedule_id,
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// The miner's own: executor and signer
// ---------------------------------------------------------------------------------------------------------------------------

/// The executor seam: an external program the miner supplies (see the module docs).
struct CommandExecutor {
    program: PathBuf,
    args: Vec<String>,
}

impl AttemptExecutor for CommandExecutor {
    fn execute(&mut self, anchor: Hash64) -> Result<ExecutedAttempt, String> {
        let out = std::process::Command::new(&self.program)
            .args(&self.args)
            .env("PALW_ANCHOR", anchor.to_string())
            .output()
            .map_err(|e| format!("cannot run the executor {}: {e}", self.program.display()))?;
        if !out.status.success() {
            return Err(format!("the executor exited with {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim()));
        }
        let v: serde_json::Value =
            serde_json::from_slice(&out.stdout).map_err(|e| format!("the executor printed no JSON object: {e}"))?;
        let field = |k: &str| -> Result<Hash64, String> {
            v[k].as_str()
                .ok_or_else(|| format!("the executor's output has no {k}"))?
                .parse::<Hash64>()
                .map_err(|_| format!("{k} is not a 128-hex hash"))
        };
        let material = match v["material_file"].as_str() {
            Some(path) => std::fs::read(path).map_err(|e| format!("cannot read the capture {path}: {e}"))?,
            None => Vec::new(),
        };
        Ok(ExecutedAttempt {
            execution: PalwAttemptExecutionV1 {
                trace_root: field("trace_root")?,
                output_root: field("output_root")?,
                execution_root: field("execution_root")?,
                trace_manifest_root: field("trace_manifest_root")?,
                trace_chunk_count: v["trace_chunk_count"].as_u64().ok_or("the executor's output has no trace_chunk_count")? as u32,
            },
            material,
        })
    }
}

/// The bond key with the node producer's equivocation journal: one challenge, one attempt id. Signing a DIFFERENT attempt at a position already
/// signed is refused before the key is touched.
struct JournaledSigner {
    network_domain: Hash64,
    key: ValidatorKey,
    journal: RefCell<kaspa_pq_validator_core::PalwAttemptJournalStore>,
}

impl AttemptSigner for JournaledSigner {
    fn public_key(&self) -> Vec<u8> {
        self.key.public_key().to_vec()
    }
    fn sign_attempt_id(&self, attempt_id: &Hash64) -> Result<Vec<u8>, String> {
        let _permit = trust_anchor::signing_permit_for_domain(self.network_domain).map_err(|e| e.to_string())?;
        Ok(self.key.sign_with_context(attempt_id.as_byte_slice(), PALW_ATTEMPT_V2_MLDSA87_CONTEXT).to_vec())
    }
    fn sign_attempt(&self, attempt: &PalwAttemptUnsignedV2, attempt_id: &Hash64) -> Result<Vec<u8>, String> {
        if attempt.network_domain != self.network_domain {
            return Err("different attempt signing domain".into());
        }
        if kaspa_consensus_core::palw_attempt_v2::attempt_id_v2(attempt) != *attempt_id {
            return Err("attempt id does not match the signed fields".into());
        }
        let signature = sign_recorded_attempt(&mut self.journal.borrow_mut(), attempt.challenge, *attempt_id, || {
            self.sign_attempt_id(attempt_id)
        })?;
        // The journal sync may span a stop. Keep the attempt consumed.
        let _permit = trust_anchor::signing_permit_for_domain(self.network_domain).map_err(|e| e.to_string())?;
        Ok(signature)
    }
}

// The fingerprint is forensic only. Check the challenge and attempt before
// asking the signer, then persist the real fingerprint before releasing it.
fn sign_recorded_attempt(
    journal: &mut kaspa_pq_validator_core::PalwAttemptJournalStore,
    challenge: Hash64,
    attempt_id: Hash64,
    sign: impl FnOnce() -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    let mut record = PalwAttemptSignRecordV1 { challenge, attempt_id, signature_fingerprint: Hash64::default() };
    let decision = journal.check(&record);
    if matches!(decision, SignedEpochCheckOutcome::Block) {
        return Err(format!(
            "the journal holds another attempt at challenge {challenge}: signing a second one would be an equivocation"
        ));
    }
    let signature = sign()?;
    if matches!(decision, SignedEpochCheckOutcome::Allow) {
        record.signature_fingerprint =
            Hash64::from_bytes(blake2b_simd::Params::new().hash_length(64).hash(&signature).as_bytes().try_into().expect("64 bytes"));
        journal.record_and_flush(record)?;
    }
    Ok(signature)
}

// ---------------------------------------------------------------------------------------------------------------------------

struct Args {
    network: String,
    inventory: Option<PathBuf>,
    inventory_pin: Option<String>,
    rpc: Vec<String>,
    bond: TransactionOutpoint,
    class: String,
    artifact_root: Hash64,
    pay_address: String,
    key_file: String,
    checkpoint: Checkpoint,
    pin: Option<Hash64>,
    executor: PathBuf,
    executor_args: Vec<String>,
    state_dir: PathBuf,
    evidence_provider: Option<String>,
    evidence_delivery: Option<PathBuf>,
    steps: Option<u64>,
    poll_secs: u64,
    min_submit: Option<usize>,
    /// RFC-0009 operating modes (2026-10-08): run L1/L3 from `--checkpoint` (`--verify-headers`), how that checkpoint is trusted, whether the
    /// RPCs are the user's own full node, and the class the user accepts below VERIFIED_REMOTE.
    verify_headers: bool,
    checkpoint_trust: misaka_palw_remote::verify::CheckpointTrustV1,
    own_node: bool,
    accept_unverified: Option<misaka_palw_remote::verify::ModeLabelV1>,
    /// **A salted testnet-12 drill** (ADR-0152 §8.2): the salt whose genesis this miner's params carry, so every PALW signature is made
    /// under the drill's domain and is refused by public testnet-12; and the drill's own ruleset ids (a drill compresses the fence
    /// schedule through kaspad's `--palw-drill-*-at` flags, which this binary does not re-derive). The ids are accepted ONLY with a salt.
    drill_salt: Option<kaspa_consensus_core::config::drill::PalwDrillSaltV1>,
    drill_ruleset: Option<(String, String)>,
    /// **RFC-0009 L2 by attestation (option D)**: the issuers the user chose before talking to any node — `(label, ML-DSA-87 public
    /// key)` — and the directory their signed attestations arrive in (the issuer channel; `palw-fork-choice-issuer` writes it).
    fork_choice_issuers: Vec<(Vec<u8>, Vec<u8>)>,
    fork_choice_dir: Option<PathBuf>,
    fork_choice_limits: misaka_palw_remote::l2::L2LimitsV1,
    /// **RFC-0008 PAV3 / RFC-0009: the providers of this miner's native custody sessions** (`--native-provider`, repeatable). Each key is
    /// proven against `--pin` before use; without providers, a step where the native custody form is in force holds by name.
    native_providers: Vec<misaka_palw_remote::native_custody_exchange_v3::ProviderFlagV3>,
    native_max_body: u64,
}

fn parse_args() -> Args {
    let mut it = std::env::args().skip(1);
    let (mut network, mut rpc, mut bond, mut class, mut root, mut pay, mut key, mut checkpoint, mut pin) =
        (None, Vec::new(), None, None, None, None, None, None, None);
    let (mut executor, mut executor_args, mut state_dir, mut steps, mut poll, mut min_submit) =
        (None, Vec::new(), None, None, 5u64, None);
    let (mut verify_headers, mut checkpoint_trust, mut own_node, mut accept_unverified) =
        (false, misaka_palw_remote::verify::CheckpointTrustV1::UserPinned, false, None);
    let (mut drill_salt, mut drill_ruleset) = (None, None);
    let (mut fork_choice_issuers, mut fork_choice_dir, mut fork_choice_limits) =
        (Vec::new(), None, misaka_palw_remote::l2::L2LimitsV1::default());
    let (mut inventory, mut inventory_pin) = (None, None);
    let mut evidence_provider = None;
    let mut evidence_delivery = None;
    let (mut native_providers, mut native_max_body) = (Vec::new(), 64u64 << 20);
    while let Some(flag) = it.next() {
        let mut value = |name: &str| it.next().unwrap_or_else(|| die(format!("{name} needs a value")));
        match flag.as_str() {
            "--network" => network = Some(value("--network")),
            "--rpc" => rpc = value("--rpc").split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            "--bond" => bond = Some(outpoint(&value("--bond"))),
            "--class" => class = Some(value("--class")),
            "--artifact-root" => root = Some(hash("--artifact-root", &value("--artifact-root"))),
            "--pay-address" => pay = Some(value("--pay-address")),
            "--key-file" => key = Some(value("--key-file")),
            "--checkpoint" => {
                let v = value("--checkpoint");
                let (daa, h) = v.split_once(':').unwrap_or_else(|| die("--checkpoint is <daa>:<block hash>"));
                checkpoint = Some((
                    daa.parse::<u64>().unwrap_or_else(|_| die("--checkpoint daa is not a number")),
                    hash("--checkpoint hash", h),
                ));
            }
            "--pin" => pin = Some(hash("--pin", &value("--pin"))),
            "--executor-cmd" => executor = Some(PathBuf::from(value("--executor-cmd"))),
            "--executor-arg" => executor_args.push(value("--executor-arg")),
            "--palw-gc2-bootstrap-inputs" => inventory = Some(PathBuf::from(value("--palw-gc2-bootstrap-inputs"))),
            "--palw-gc2-bootstrap-inputs-sha256" => inventory_pin = Some(value("--palw-gc2-bootstrap-inputs-sha256")),
            "--state-dir" => state_dir = Some(PathBuf::from(value("--state-dir"))),
            "--evidence-provider" => evidence_provider = Some(value("--evidence-provider")),
            "--evidence-delivery" => {
                if evidence_delivery.replace(PathBuf::from(value("--evidence-delivery"))).is_some() {
                    die("only one original --evidence-delivery inventory is allowed");
                }
            }
            "--steps" => steps = Some(value("--steps").parse().unwrap_or_else(|_| die("--steps is not a number"))),
            "--poll-secs" => poll = value("--poll-secs").parse().unwrap_or_else(|_| die("--poll-secs is not a number")),
            "--min-submit" => min_submit = Some(value("--min-submit").parse().unwrap_or_else(|_| die("--min-submit is not a number"))),
            "--verify-headers" => verify_headers = true,
            "--checkpoint-trust" => {
                checkpoint_trust = match value("--checkpoint-trust").as_str() {
                    // The checkpoint came from the user's own full node (the user's statement about their own machine).
                    "own-node" => misaka_palw_remote::verify::CheckpointTrustV1::OwnNode,
                    // Typed in from somewhere the user trusts: an L1 anchor, never an L2 authority. (A signed checkpoint file is not taken
                    // by this binary yet: `checkpoint::verify_signed_checkpoint` exists, the file format and key distribution do not.)
                    "pinned" => misaka_palw_remote::verify::CheckpointTrustV1::UserPinned,
                    other => die(format!("--checkpoint-trust {other:?} is not own-node or pinned")),
                }
            }
            "--own-node" => own_node = true,
            "--accept-unverified-state" => {
                let v = value("--accept-unverified-state");
                accept_unverified = Some(misaka_palw_remote::verify::ModeLabelV1::parse(&v).unwrap_or_else(|| {
                    die(format!(
                        "--accept-unverified-state {v:?}: name the class (HEADER_VERIFIED_FORK_CHOICE_UNVERIFIED or UNVERIFIED_REMOTE)"
                    ))
                }))
            }
            "--palw-drill-genesis-salt" => {
                let v = value("--palw-drill-genesis-salt");
                drill_salt = Some(
                    kaspa_consensus_core::config::drill::PalwDrillSaltV1::from_hex(&v)
                        .unwrap_or_else(|e| die(format!("--palw-drill-genesis-salt: {e}"))),
                )
            }
            "--palw-drill-ruleset" => {
                let v = value("--palw-drill-ruleset");
                let (p, s) =
                    v.split_once(':').unwrap_or_else(|| die("--palw-drill-ruleset is <consensus_params_id>:<consensus_schedule_id>"));
                drill_ruleset = Some((p.to_string(), s.to_string()))
            }
            "--fork-choice-issuer" => {
                let v = value("--fork-choice-issuer");
                let (label, file) =
                    v.split_once('=').unwrap_or_else(|| die("--fork-choice-issuer is <label>=<ML-DSA-87 public key file>"));
                if label.is_empty() || label.starts_with("0x") {
                    die("--fork-choice-issuer: the label is the issuer's name as it signs (non-empty, not 0x-prefixed)");
                }
                let bytes = std::fs::read(file).unwrap_or_else(|e| die(format!("--fork-choice-issuer {file}: {e}")));
                let key = misaka_palw_remote::l2::parse_issuer_public_key_v1(&bytes)
                    .unwrap_or_else(|e| die(format!("--fork-choice-issuer {file}: {e}")));
                if fork_choice_issuers.iter().any(|(l, _): &(Vec<u8>, Vec<u8>)| l == label.as_bytes()) {
                    die(format!("--fork-choice-issuer: the label {label:?} is given twice"));
                }
                fork_choice_issuers.push((label.as_bytes().to_vec(), key));
            }
            "--fork-choice-attestations" => fork_choice_dir = Some(PathBuf::from(value("--fork-choice-attestations"))),
            "--fork-choice-max-age-daa" => {
                fork_choice_limits.max_attestation_age_daa =
                    value("--fork-choice-max-age-daa").parse().unwrap_or_else(|_| die("--fork-choice-max-age-daa is not a number"))
            }
            "--fork-choice-min-peers" => {
                let n: usize =
                    value("--fork-choice-min-peers").parse().unwrap_or_else(|_| die("--fork-choice-min-peers is not a number"));
                if n < 2 {
                    die("--fork-choice-min-peers below 2: one peer cannot show the tip it hides");
                }
                fork_choice_limits.min_peers = n;
            }
            "--native-provider" => native_providers.push(
                misaka_palw_remote::native_custody_exchange_v3::parse_provider_flag_v3(&value("--native-provider"))
                    .unwrap_or_else(|e| die(e)),
            ),
            "--native-max-body-mib" => {
                let mib: u64 = value("--native-max-body-mib").parse().unwrap_or_else(|_| die("--native-max-body-mib is not a number"));
                if mib == 0 || mib > 1024 {
                    die("--native-max-body-mib must be 1..=1024");
                }
                native_max_body = mib << 20;
            }
            other => die(format!("unknown flag {other}")),
        }
    }
    if fork_choice_issuers.is_empty() != fork_choice_dir.is_none() {
        die(
            "--fork-choice-issuer and --fork-choice-attestations go together: the issuers you chose and the channel their attestations arrive by",
        );
    }
    if !fork_choice_issuers.is_empty() && !verify_headers {
        die("--fork-choice-issuer needs --verify-headers: an attested fork choice is weighed over L1-verified views");
    }
    if drill_ruleset.is_some() && drill_salt.is_none() {
        die(
            "--palw-drill-ruleset needs --palw-drill-genesis-salt: a stated ruleset is accepted only on a drill, whose genesis no real network shares",
        );
    }
    if !native_providers.is_empty() && pin.is_none() {
        die(
            "--native-provider needs --pin: a provider's key and operator are used only after they are proven against your pinned bond table",
        );
    }
    let network = network.unwrap_or_else(|| die("--network is required"));
    let (daa, block_hash) =
        checkpoint.unwrap_or_else(|| die("--checkpoint <daa>:<block hash> is required: the trust root the nodes are held to"));
    if rpc.len() < 2 {
        die("--rpc needs at least two independent nodes: one node's word is not a view");
    }
    Args {
        checkpoint: Checkpoint { network_id: network.clone(), daa_score: daa, block_hash },
        network,
        inventory,
        inventory_pin,
        rpc,
        bond: bond.unwrap_or_else(|| die("--bond is required")),
        class: class.unwrap_or_else(|| die("--class is required")),
        artifact_root: root.unwrap_or_else(|| die("--artifact-root is required (the root of the artifact you hold)")),
        pay_address: pay.unwrap_or_else(|| die("--pay-address is required")),
        key_file: key.unwrap_or_else(|| die("--key-file is required")),
        pin,
        executor: executor.unwrap_or_else(|| die("--executor-cmd is required: this binary does not contain a model backend")),
        executor_args,
        state_dir: state_dir.unwrap_or_else(|| die("--state-dir is required")),
        evidence_provider,
        evidence_delivery,
        steps,
        poll_secs: poll,
        min_submit,
        verify_headers,
        checkpoint_trust,
        own_node,
        accept_unverified,
        drill_salt,
        drill_ruleset,
        fork_choice_issuers,
        fork_choice_dir,
        fork_choice_limits,
        native_providers,
        native_max_body,
    }
}

fn connect(runtime: &tokio::runtime::Runtime, endpoint: &str) -> Result<KaspaRpcClient, String> {
    let (encoding, endpoint) = match endpoint.strip_prefix("json+") {
        Some(url) => (WrpcEncoding::SerdeJson, url),
        None => (WrpcEncoding::Borsh, endpoint),
    };
    let url = if endpoint.contains("://") { endpoint.to_string() } else { format!("ws://{endpoint}") };
    let client =
        KaspaRpcClient::new(encoding, Some(&url), None, None, None).map_err(|e| format!("cannot build a client for {url}: {e}"))?;
    let options = ConnectOptions {
        block_async_connect: true,
        connect_timeout: Some(std::time::Duration::from_secs(10)),
        strategy: ConnectStrategy::Fallback,
        ..Default::default()
    };
    runtime.block_on(client.connect(Some(options))).map_err(|e| format!("cannot reach {url}: {e}"))?;
    Ok(client)
}

fn say(event: &str, fields: serde_json::Value) {
    println!("{}", serde_json::json!({ "event": event, "detail": fields }));
}

fn keep_material(dir: &Path, attempt_id: Hash64, material: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let dir = dir.join("material");
    let path = dir.join(attempt_id.to_string());
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(&dir)?;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_nanos());
        let temporary = dir.join(format!(".{attempt_id}.{}.{stamp}.tmp", std::process::id()));
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&temporary)?;
        let result = (|| {
            file.write_all(material)?;
            file.sync_all()?;
            match std::fs::hard_link(&temporary, &path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    if std::fs::read(&path)? != material {
                        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "different capture at attempt ID"));
                    }
                    std::fs::File::open(&path)?.sync_all()?;
                }
                Err(error) => return Err(error),
            }
            std::fs::File::open(&dir)?.sync_all()
        })();
        let _ = std::fs::remove_file(&temporary);
        result
    };
    write().map_err(|error| format!("{}: {error}", path.display()))
}

fn main() {
    let args = parse_args();
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap_or_else(|e| die(e));
    let net: NetworkId = args.network.parse().unwrap_or_else(|e| die(format!("--network: {e}")));
    // A drill's params carry its salted genesis (the signing domain); every real network's are the preset's.
    let params = kaspa_consensus_core::config::drill::palw_chain_params_v1(net, args.drill_salt.as_ref())
        .unwrap_or_else(|e| die(format!("--palw-drill-genesis-salt: {e}")));
    let key = ValidatorKey::from_seed(load_validator_seed(&args.key_file).unwrap_or_else(|e| die(e)));
    let pubkey = key.public_key().to_vec();
    let prefix = params.prefix();
    let pay_address =
        kaspa_addresses::Address::try_from(args.pay_address.as_str()).unwrap_or_else(|e| die(format!("--pay-address: {e}")));
    if pay_address.prefix != prefix {
        die("--pay-address is not an address of this network");
    }

    let mut clients = Vec::new();
    let mut node_ids = std::collections::BTreeSet::new();
    for endpoint in &args.rpc {
        match connect(&runtime, endpoint) {
            Ok(client) => {
                let info =
                    runtime.block_on(async { tokio::time::timeout(std::time::Duration::from_secs(10), client.get_info()).await });
                match info {
                    Ok(Ok(info)) if !info.p2p_id.is_empty() && node_ids.insert(info.p2p_id.clone()) => {
                        clients.push((endpoint.clone(), info.p2p_id, client));
                    }
                    Ok(Ok(_)) => eprintln!("[palw-remote-miner] {endpoint}: missing or duplicate node ID — not counted"),
                    Ok(Err(error)) => eprintln!("[palw-remote-miner] {endpoint}: getInfo: {error} — not counted"),
                    Err(_) => eprintln!("[palw-remote-miner] {endpoint}: getInfo timed out — not counted"),
                }
            }
            Err(e) => eprintln!("[palw-remote-miner] {e} — not counted"),
        }
    }
    let network_domain = palw_network_domain_v2_for(args.network.as_bytes(), Some(params.genesis.hash));
    let nodes: Vec<WrpcNode<'_>> = clients
        .into_iter()
        .map(|(endpoint, p2p_id, client)| WrpcNode {
            endpoint,
            p2p_id,
            network: args.network.clone(),
            network_domain,
            runtime: &runtime,
            client,
            pay_address: pay_address.clone(),
            class_id: args.class.clone(),
            bond: args.bond,
        })
        .collect();
    if nodes.len() < 2 {
        die("fewer than two nodes answered: a remote miner never acts on one node's word");
    }
    let refs: Vec<&dyn RemoteNode> = nodes.iter().map(|n| n as &dyn RemoteNode).collect();

    // The bond: PROVEN against a block you pinned, or what the nodes say (and labelled so).
    let mut native_endpoints: Vec<misaka_palw_remote::native_custody_exchange_v3::ProviderEndpointV3> = Vec::new();
    match args.pin {
        Some(pin) => {
            use kaspa_consensus_core::palw_state_v2::PalwBondKeyV2;
            let proof = runtime
                .block_on(nodes[0].client.get_palw_state_proof(kaspa_rpc_core::GetPalwStateProofRequest {
                    block_hash: pin.to_string(),
                    collection: "bonds".into(),
                }))
                .unwrap_or_else(|e| die(format!("getPalwStateProof: {e}")));
            if !proof.available {
                die(format!("{} cannot prove the bond table at your pin: {}", nodes[0].endpoint, proof.reason));
            }
            let header =
                kaspa_consensus_core::header::Header::try_from(&proof.header.unwrap_or_else(|| die("the proof carries no header")))
                    .unwrap_or_else(|e| die(e));
            let fact = misaka_palw_remote::proof::proof_from_parts_v1(
                proof.state_preimage,
                "bonds",
                proof.rows.into_iter().map(|r| (r.key, r.value)).collect(),
            );
            match misaka_palw_remote::proof::verify_bond_against_pin(&header, pin, &fact, &PalwBondKeyV2(args.bond), &pubkey) {
                Ok(state) => say(
                    "bond-proven",
                    serde_json::json!({ "pin": pin.to_string(), "collateral": state.collateral, "status": format!("{:?}", state.status) }),
                ),
                Err(e) => die(format!("the bond is not proven against your pin: {e}")),
            }
            // The native custody providers: each configured key must be its bond's REGISTERED key at the same pin.
            for flag in &args.native_providers {
                use misaka_palw_remote::native_custody_exchange_v3::{ProviderEndpointV3, ProviderKeySourceV3, decode_hex_v3};
                let key = match &flag.pubkey {
                    ProviderKeySourceV3::Hex(k) => k.clone(),
                    ProviderKeySourceV3::File(path) => std::fs::read_to_string(path)
                        .map_err(|e| format!("{path}: {e}"))
                        .and_then(|t| decode_hex_v3(&t))
                        .unwrap_or_else(|e| die(format!("--native-provider key: {e}"))),
                };
                match misaka_palw_remote::proof::verify_bond_against_pin(&header, pin, &fact, &flag.bond, &key) {
                    Ok(state) => {
                        say(
                            "native-provider-proven",
                            serde_json::json!({ "bond": format!("{}:{}", flag.bond.0.transaction_id, flag.bond.0.index), "url": flag.url }),
                        );
                        native_endpoints.push(ProviderEndpointV3 {
                            bond: flag.bond,
                            url: flag.url.clone(),
                            pubkey: key,
                            operator_id: state.operator_id,
                        });
                    }
                    Err(e) => die(format!(
                        "native provider {}:{} is not proven against your pin: {e}",
                        flag.bond.0.transaction_id, flag.bond.0.index
                    )),
                }
            }
        }
        None => say(
            "bond-unverified",
            serde_json::json!({ "label": misaka_palw_remote::trust::UNVERIFIED_REMOTE_STATE, "note": "the bond's registered key and standing are what the nodes report; pass --pin <block hash> to prove them" }),
        ),
    }

    let store =
        misaka_palw_remote::miner::SubmissionStore::open(&args.state_dir).unwrap_or_else(|e| die(format!("miner state lock: {e}")));
    kaspa_consensus_core::pq_accounts::trust_anchor::companion::attach(
        Some(&params), &args.state_dir, args.inventory.as_deref(), args.inventory_pin.as_deref(),
    ).unwrap_or_else(|e| die(format!("cannot bind local issuer: {e}")));
    let journal =
        kaspa_pq_validator_core::PalwAttemptJournalStore::load_or_empty(args.state_dir.join("attempt-journal.json"), key.validator_id)
            .unwrap_or_else(|e| die(e));
    let signer = JournaledSigner { network_domain, key, journal: RefCell::new(journal) };
    // RFC-0008 PAV3: the provider exchange (session open / manifest fetch+verify / signature exchange). The seal is made with the same
    // bond key as the attempt signature (a second handle on the same seed; the journal guards the attempt signature, not the seal).
    let mut native_exchange = (!native_endpoints.is_empty()).then(|| {
        use misaka_palw_remote::native_custody_exchange_v3::{ProviderExchangeV3, TcpProviderLinkV3};
        let seal_key = ValidatorKey::from_seed(load_validator_seed(&args.key_file).unwrap_or_else(|e| die(e)));
        ProviderExchangeV3::new(
            network_domain,
            kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(args.bond),
            pubkey.clone(),
            native_endpoints.clone(),
            args.native_max_body,
            Box::new(TcpProviderLinkV3 { max_response: args.native_max_body, timeout: std::time::Duration::from_secs(600) }),
            Box::new(move |message: &[u8], context: &[u8]| {
                let _permit = trust_anchor::signing_permit_for_domain(network_domain).map_err(|e| e.to_string())?;
                Ok(seal_key.sign_with_context(message, context).to_vec())
            }),
            Box::new(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)),
        )
        .unwrap_or_else(|e| die(e))
        // Audit C-02: consensus filters sessions by their release-recovery enrollment past this fence; the row view cannot.
        .with_recovery_fence({
            let fence = params.palw_material_release_recovery_v2.as_ref().map(|f| f.activation);
            Box::new(move |daa| fence.is_some_and(|a| a.is_active(daa)))
        })
    });
    let evidence_specs = args.evidence_provider.as_deref().map(|list| {
        let specs = misaka_palw_remote::transport::parse_provider_list_v1(list)
            .unwrap_or_else(|error| die(format!("--evidence-provider: {error}")));
        if specs.is_empty() {
            die("--evidence-provider names no provider");
        }
        specs
    }).unwrap_or_default();
    #[cfg(unix)]
    let capture_meter = args.evidence_delivery.as_deref().map(|path| {
        misaka_palw_remote::delivery::DeliveryRun::open_capture_worker(&args.state_dir, path, &evidence_specs)
            .unwrap_or_else(|e| die(format!("--evidence-delivery requires an initialized site and both provider directions: {e}")))
    });
    #[cfg(not(unix))]
    if args.evidence_delivery.is_some() {
        die("--evidence-delivery requires Unix ledger identity checks");
    }
    let mut executor = CommandExecutor { program: args.executor.clone(), args: args.executor_args.clone() };

    let cfg = MinerConfig {
        quorum: QuorumPolicy::new(args.checkpoint.clone()),
        template: TemplatePolicy {
            min_agree: nodes.len().max(2),
            max_template_age_daa: TemplatePolicy::DEFAULT_MAX_TEMPLATE_AGE_DAA,
            held_pubkey: pubkey.clone(),
            held_artifact_root: args.artifact_root,
        },
        attempt: AttemptParams {
            network_id: args.network.clone(),
            network_domain,
            bond: args.bond,
            operator_id: kaspa_consensus_core::palw_state_v2::palw_operator_id_v2(&pubkey),
            // The driver replaces this with the accepted template's class target for each draw.
            class_target: u128::MAX,
            witness_chunks: 0,
            single_lottery: false,
            signature_len: kaspa_txscript::MLDSA87_SIG_LEN,
        },
        class_id: hash("--class", &args.class),
        min_submit: args.min_submit.unwrap_or(nodes.len() / 2 + 1),
        grace_daa: 60,
        finality_depth: 60,
        trust: misaka_palw_remote::miner::MinerTrustV1 {
            own_full_node: args.own_node,
            verification: args.verify_headers.then(|| misaka_palw_remote::miner::RemoteVerificationV1 {
                ruleset: {
                    let mut ours = misaka_palw_remote::verify::ClientRulesetV1::of(&params);
                    if let Some((params_id, schedule_id)) = &args.drill_ruleset {
                        ours.consensus_params_id = params_id.clone();
                        ours.consensus_schedule_id = schedule_id.clone();
                    }
                    ours
                },
                checkpoint: misaka_palw_remote::verify::TrustedCheckpointV1 {
                    block: args.checkpoint.block_hash,
                    daa_score: args.checkpoint.daa_score,
                    trust: args.checkpoint_trust.clone(),
                },
                limits: misaka_palw_remote::verify::VerifyLimitsV1::default(),
                bond: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(args.bond),
                now_ms: || {
                    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
                },
                // RFC-0009 L2 by attestation (option D) when the user named issuers: their signed attestations from the channel
                // directory, ML-DSA-87; the fork-choice rules are this build's own (the drill's params on a drill). Without: L2 stays
                // the checkpoint rule.
                fork_choice: args.fork_choice_dir.clone().map(|dir| misaka_palw_remote::miner::RemoteForkChoiceV1 {
                    rules: misaka_palw_remote::l2::ForkChoiceRulesV1::of(&params),
                    limits: args.fork_choice_limits,
                    issuers: args.fork_choice_issuers.clone(),
                    attestations: std::sync::Arc::new(move |_: &[Hash64]| {
                        let (found, skipped) = misaka_palw_remote::l2::read_attestation_dir_v1(&dir)?;
                        for why in skipped {
                            eprintln!("[palw-remote-miner] attestation file skipped: {why}");
                        }
                        Ok(found)
                    }),
                    verify_signature: misaka_palw_remote::l2::verify_attestation_mldsa87_v1,
                    params: Some(std::sync::Arc::new(params.clone())),
                }),
            }),
            accept_unverified: args.accept_unverified,
            // Non-custodial: every template must pay this miner's own --pay-address.
            pay_to: Some(kaspa_txscript::pay_to_address_script(&pay_address)),
        },
    };
    say(
        "mode",
        serde_json::json!({
            "verification": match (args.verify_headers, args.fork_choice_dir.is_some()) {
                (true, true) => "L1 header chain from --checkpoint; L2 by attested fork-choice roots (op 203 openings, the node's own decision functions) from the issuers you chose; L3 under the attested root",
                (true, false) => "L1 header chain + L3 proofs from --checkpoint; L2 established only at a trusted checkpoint that is the decision point",
                _ => "the quorum alone",
            },
            "fork_choice_issuers": args.fork_choice_issuers.iter().map(|(l, _)| String::from_utf8_lossy(l).into_owned()).collect::<Vec<_>>(),
            "accepted_below_verified": args.accept_unverified.map(|l| l.as_str()),
            "note": "every step prints the class it ran in; below VERIFIED_REMOTE nothing is executed or signed without --accept-unverified-state <LABEL>",
        }),
    );
    let mut state: MinerState = store
        .recover(&cfg, |challenge, attempt_id| {
            let record = PalwAttemptSignRecordV1 { challenge, attempt_id, signature_fingerprint: Hash64::default() };
            matches!(signer.journal.borrow().check(&record), SignedEpochCheckOutcome::AllowRebroadcast)
        })
        .unwrap_or_else(|e| die(format!("submission recovery: {e}")));
    let follow_block = |hash, id, daa| {
        let block = BlockTracker::new(hash, daa, cfg.min_submit, cfg.finality_depth, cfg.grace_daa);
        let claims = nodes
            .iter()
            .map(|_| misaka_palw_remote::track::ClaimTracker::new(Hash64::default(), id, args.bond, cfg.finality_depth))
            .collect::<Vec<_>>();
        (block, id, claims)
    };
    let mut trackers: Vec<_> = state
        .pending_blocks()
        .map(|(hash, id, daa)| {
            say(
                "submission-recovered",
                serde_json::json!({"block":hash.to_string(), "attempt_id":id.to_string(), "acknowledged":false}),
            );
            follow_block(hash, id, daa)
        })
        .collect();
    // The network lottery against the header's own bits (past `palw_single_lottery` the chain admits the digest unconditionally).
    let network_id_bytes = args.network.clone().into_bytes();
    let network_draw = |header: &kaspa_consensus_core::header::Header, nonce: u64, _single: bool| -> bool {
        let single = params.palw_single_lottery_at(header.daa_score);
        kaspa_pow::StateLayer0::new(header, &network_id_bytes).check_pow_layer0_v2(nonce, single).map(|(ok, _)| ok).unwrap_or(false)
    };

    let mut n = 0u64;
    loop {
        if args.steps.is_some_and(|max| n >= max) {
            break;
        }
        n += 1;
        // RFC-0008 PAV3: where this build's compiled params put the native custody form in force, the provider exchange mounts the
        // PAV3 carriage; without configured providers this binary holds by name rather than drawing a PAV2 attempt every peer refuses.
        let custody_in_force = |daa: u64, class: &kaspa_hashes::Hash64| {
            params.palw_monetary_material_v1.as_ref().is_some_and(|fence| fence.activation.is_active(daa))
                && match &params.palw_consensus_mode {
                    kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) => *class != bundle.base_class_id,
                    _ => true,
                }
        };
        // Session open: refresh the AUTHENTICATED row view (op 242 pages, finished by the proof pager) at the current sink each step.
        // A failed read leaves no rows, so no session is selected and nothing is mounted (fail closed, never a PAV2 fallback).
        if let Some(exchange) = native_exchange.as_mut() {
            let rows = runtime.block_on(nodes[0].client.get_block_dag_info()).map_err(|e| e.to_string()).and_then(|info| {
                let daa = info.virtual_daa_score;
                runtime
                    .block_on(misaka_palw_remote::monetary_material_rpc::fetch_monetary_material_contracts_v1(
                        &nodes[0].client,
                        info.sink,
                        params.palw_monetary_material_v1.as_ref().map(|f| f.activation),
                        1 << 20,
                        64 << 20,
                        4096,
                    ))
                    .map(|rows| (rows, daa))
            });
            match rows {
                Ok((rows, daa)) => exchange.set_rows(rows, daa),
                Err(e) => {
                    say("native-session-view-unavailable", serde_json::json!({ "reason": e }));
                    exchange.set_rows(Vec::new(), 0);
                }
            }
        }
        let custody = native_exchange.as_mut().map(|x| x as &mut dyn misaka_palw_remote::attempt::NativeCustodyV3);
        let outcome = step_with_custody_and_retention(
            &refs,
            &cfg,
            &mut state,
            &mut executor,
            &signer,
            &network_draw,
            &custody_in_force,
            custody,
            &|mounted| {
                keep_material(&args.state_dir, mounted.attempt_id, &mounted.material)?;
                #[cfg(unix)]
                let opened = misaka_palw_remote::delivery::DeliveryRun::capture_providers(
                    capture_meter.as_ref(), &args.state_dir, mounted.attempt_id, &mounted.attempt, &evidence_specs,
                ).map_err(|e| format!("capture delivery refused before publication: {e}"))?;
                #[cfg(not(unix))]
                let opened = misaka_palw_remote::transport::open_providers_v1(&evidence_specs);
                let evidence_refs: Vec<_> = opened.iter().map(Box::as_ref).collect();
                if !evidence_refs.is_empty() {
                    let report = misaka_palw_remote::transport::publish_attempt_capture_v1(
                        &mounted.attempt,
                        &mounted.material,
                        &evidence_refs,
                    )?;
                    say(
                        "evidence-retained",
                        serde_json::json!({
                            "attempt_id": mounted.attempt_id.to_string(),
                            "manifest_id": report.manifest_id.to_string(),
                            "verified_copies": report.verified_copies(),
                        }),
                    );
                }
                Ok(())
            },
        );
        if let Some(mode) = state.last_mode {
            say("mode", serde_json::json!({ "mode": mode.as_str(), "claim": mode.claim(), "l2": state.last_l2 }));
        }
        let mut follow = None;
        match outcome {
            Ok(StepOutcome::DrawLost { bucket }) => say("draw-lost", serde_json::json!({ "bucket": bucket })),
            Ok(StepOutcome::Published(p)) => {
                say(
                    "published",
                    serde_json::json!({
                        "block": p.block_hash.to_string(), "attempt_id": p.attempt_id.to_string(), "bucket": p.nonce_bucket,
                        "accepted_by": p.report.successes, "nodes": p.report.per_node.len(),
                        "note": "an ACK is not inclusion; the nodes validate the block themselves; keep serving the capture until it is final",
                    }),
                );
                follow = Some((p.block_hash, p.attempt_id));
            }
            Ok(StepOutcome::Republished { block_hash, report }) => {
                say("republished", serde_json::json!({ "block": block_hash.to_string(), "accepted_by": report.successes }));
            }
            // A STOP with its reason; the loop waits and reads again. Nothing is retried on another view.
            Err(halt @ MinerHalt::Equivocation { .. }) => die(halt),
            Err(halt) => {
                if let MinerHalt::Publish(RelayFailure::TooFew { report, .. } | RelayFailure::NoneAccepted(report)) = &halt
                    && let Some(id) = state.pending_attempt(report.id)
                {
                    follow = Some((report.id, id));
                    say(
                        "submission-unconfirmed",
                        serde_json::json!({
                            "block": report.id.to_string(), "attempt_id": id.to_string(), "accepted_by": report.successes,
                        }),
                    );
                }
                say("halt", serde_json::json!({ "reason": halt.to_string() }));
            }
        }
        if let Some((hash, id)) = follow
            && !trackers.iter().any(|(t, _, _)| t.block_hash == hash)
        {
            let template_daa = state.submission_daa(hash).expect("only retained blocks enter tracking");
            let daa = refs
                .iter()
                .filter_map(|r| r.chain_facts().ok())
                .map(|f| f.virtual_daa)
                .min()
                .unwrap_or(template_daa)
                .max(template_daa);
            trackers.push(follow_block(hash, id, daa));
        }
        // Poll until both the block and its own claim terminate. A prior
        // observation of depth must not mask a later reorg or missing peer.
        trackers.retain_mut(|(tracker, claim_id, per_node)| {
            let round: Vec<BlockObservation> = refs.iter().filter_map(|r| r.observe_block(tracker.block_hash).ok()).collect();
            let before = tracker.state().clone();
            let after = tracker.observe(&round).clone();
            if before != after {
                say(
                    "block-state",
                    serde_json::json!({ "block": tracker.block_hash.to_string(), "from": format!("{before:?}"), "to": format!("{after:?}"), "label": misaka_palw_remote::trust::UNVERIFIED_REMOTE_STATE }),
                );
            }
            if round.len() >= tracker.min_agree && after == BlockState::Lost
                && let Some(result) = state.retry_tracked(&refs, &cfg, tracker.block_hash)
            {
                match result {
                    Ok(r) => say("resent", serde_json::json!({ "block": tracker.block_hash.to_string(), "accepted_by": r.successes })),
                    Err(e) => {
                        say("resend-failed", serde_json::json!({ "block": tracker.block_hash.to_string(), "reason": e.to_string() }))
                    }
                }
            }
            let mut states = Vec::new();
            let mut consistent = round.len() == nodes.len() && round.iter().all(|o| o.known && o.is_chain_block
                && Some(o.daa_score) == state.submission_daa(tracker.block_hash)
                && o.sink == round[0].sink);
            for (i, (node, claim_tracker)) in nodes.iter().zip(per_node.iter_mut()).enumerate() {
                if let Ok(obs) = node.claim_observation(*claim_id) {
                    consistent &= round.get(i).is_some_and(|o| o.sink == obs.sink && o.virtual_daa == obs.virtual_daa);
                    states.push((node.endpoint.clone(), claim_tracker.observe(&obs).clone()));
                }
            }
            if states.len() != nodes.len() || states.windows(2).any(|w| w[0].1 != w[1].1)
                || states.iter().any(|(_, st)| !st.is_settled())
                || states.iter().any(|(_, st)| matches!(st, misaka_palw_remote::track::TrackState::Misattributed { .. }))
            {
                let agree = states.len() == nodes.len() && states.windows(2).all(|w| w[0].1 == w[1].1);
                say(
                    "claim-state",
                    serde_json::json!({
                        "claim": claim_id.to_string(), "agree": agree,
                        "per_node": states.iter().map(|(n, st)| format!("{n}: {st:?}")).collect::<Vec<_>>(),
                        "label": misaka_palw_remote::trust::UNVERIFIED_REMOTE_STATE,
                    }),
                );
            }
            if consistent {
                let claims: Vec<_> = states.into_iter().map(|(_, st)| st).collect();
                if state.finish_tracking(tracker, *claim_id, &claims, nodes.len()).unwrap_or_else(|e| die(e)) {
                    say("tracking-complete", serde_json::json!({"block":tracker.block_hash.to_string(), "claim":claim_id.to_string(),
                        "observed":format!("{:?}", claims[0]), "label":misaka_palw_remote::trust::UNVERIFIED_REMOTE_STATE}));
                    return false;
                }
            }
            true
        });
        std::thread::sleep(std::time::Duration::from_secs(args.poll_secs));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopped_block_dispatch_distinguishes_a_local_hold_from_an_unknown_delivery() {
        use std::future::{Future, poll_fn};
        use std::task::{Context, Poll, Waker};
        let mut cx = Context::from_waker(Waker::noop());
        let refused = guarded_block_send(async { panic!("held request entered transport") }, || {
            Err::<Option<()>, _>(std::io::Error::other("held"))
        });
        assert!(matches!(std::pin::pin!(refused).as_mut().poll(&mut cx), Poll::Ready(Err(Reply::Held(_)))));
        let mut first = Some(());
        let mut polls = 0;
        {
            let request = poll_fn(|_| {
                polls += 1;
                Poll::<()>::Pending
            });
            let mut send = std::pin::pin!(guarded_block_send(request, || Ok(first.take())));
            assert!(send.as_mut().poll(&mut cx).is_pending());
            assert!(matches!(send.as_mut().poll(&mut cx), Poll::Ready(Err(Reply::Unreachable(_)))));
        }
        assert_eq!(polls, 1);
        let live = guarded_block_send(async { 7 }, || Ok(Some(())));
        assert!(matches!(std::pin::pin!(live).as_mut().poll(&mut cx), Poll::Ready(Ok(7))));
    }

    #[test]
    fn a_block_reply_across_issuer_withdrawal_is_not_an_acceptance_or_peer_refusal() {
        use std::future::Future;
        use std::task::{Context, Poll, Waker};
        let mut cx = Context::from_waker(Waker::noop());
        for accepted in [false, true] {
            let mut grant = Some(());
            let result = guarded_block_send(async { accepted }, || Ok(grant.take()));
            assert!(matches!(std::pin::pin!(result).as_mut().poll(&mut cx), Poll::Ready(Err(Reply::Unreachable(_)))));
        }
    }

    #[test]
    fn producer_authorization_is_for_the_same_candidate_as_the_template() {
        let point = Hash64::from_u64_word(1);
        let other = Hash64::from_u64_word(2);
        let after = NodeFacts { network_id: "testnet-12".into(), sink: point, virtual_daa: 41, pruning_point: other };
        let check = |template, facts, parent| candidate_hold("", template, facts, parent, "testnet-12", || Ok(after.clone()));
        assert!(check(41, 41, point).unwrap().is_empty());
        for (template, facts, parent) in [(40, 41, point), (41, 42, point), (40, 40, point), (41, 41, other)] {
            assert!(!check(template, facts, parent).unwrap().is_empty());
        }
        assert!(!candidate_hold("", 41, 41, point, "other", || Ok(after.clone())).unwrap().is_empty());
        let absent = || Err(ViewError("unreachable".into()));
        assert!(candidate_hold("", 41, 41, point, "testnet-12", absent).is_err());
        assert!(!candidate_hold("", 40, 41, point, "testnet-12", absent).unwrap().is_empty());
        assert_eq!(candidate_hold("MAD2 not enrolled", 41, 41, point, "testnet-12", absent).unwrap(), "MAD2 not enrolled");
    }

    #[test]
    fn conflicting_challenge_is_stopped_before_the_signer_after_restart() {
        use kaspa_pq_validator_core::PalwAttemptJournalStore;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("palw-remote-{}-{stamp}.json", std::process::id()));
        let challenge = Hash64::from_u64_word(2);
        let id = Hash64::from_u64_word(3);
        let load = || PalwAttemptJournalStore::load_or_empty(path.clone(), Hash64::from_u64_word(1)).unwrap();
        let mut journal = load();
        assert!(sign_recorded_attempt(&mut journal, challenge, id, || Err("offline".into())).is_err());
        assert_eq!(journal.record_count(), 0);
        sign_recorded_attempt(&mut journal, challenge, id, || Ok(vec![1])).unwrap();
        let mut reopened = load();
        assert!(sign_recorded_attempt(&mut reopened, challenge, Hash64::from_u64_word(4), || panic!("signer called")).is_err());
        assert_eq!(sign_recorded_attempt(&mut reopened, challenge, id, || Ok(vec![2])).unwrap(), vec![2]);
        assert_eq!(reopened.record_count(), 1);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn retained_capture_is_idempotent_and_immutable() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("rfc09-retention-{}-{stamp}", std::process::id()));
        let attempt = Hash64::from_u64_word(8);
        let check = (|| -> Result<(), String> {
            keep_material(&root, attempt, b"the original")?;
            keep_material(&root, attempt, b"the original")?;
            assert!(keep_material(&root, attempt, b"another capture").is_err());
            assert_eq!(std::fs::read(root.join("material").join(attempt.to_string())).unwrap(), b"the original");
            assert_eq!(std::fs::read_dir(root.join("material")).unwrap().count(), 1);
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        check.unwrap();
    }
    #[test]
    fn retired_claims_remain_visible_and_incomplete_or_conflicting_reads_do_not_close_tracking() {
        let id = Hash64::from_u64_word(7);
        let mut rows = kaspa_rpc_core::GetPalwClaimsResponse { tip_daa: 99, ..Default::default() };
        assert!(select_claim(&rows, id).unwrap().is_none());
        rows.truncated = true;
        assert!(select_claim(&rows, id).is_err());
        rows.truncated = false;
        rows.vesting_only_truncated = true;
        assert!(select_claim(&rows, id).is_err());
        let row =
            kaspa_rpc_core::RpcPalwClaimRow { claim_id: id.to_string(), phase: "final".into(), phase_daa: 98, ..Default::default() };
        rows.vesting_only_rows.push(row.clone());
        assert_eq!(select_claim(&rows, id).unwrap(), Some(&row));
        rows.claims.push(row.clone());
        assert!(select_claim(&rows, id).is_err());
        rows.vesting_only_rows.clear();
        assert_eq!(select_claim(&rows, id).unwrap(), Some(&row));
        rows.tip_daa = 97;
        assert!(select_claim(&rows, id).is_err());
        rows.tip_daa = 99;
        rows.claims[0].accepted_daa = 99;
        assert!(select_claim(&rows, id).is_err());
    }
}
