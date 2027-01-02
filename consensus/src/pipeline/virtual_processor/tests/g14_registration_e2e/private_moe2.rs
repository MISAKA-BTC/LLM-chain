use super::*;
#[cfg(unix)]
#[path = "mad2_ballot.rs"]
mod mad2_ballot;
#[cfg(unix)]
#[path = "mas1_stop.rs"]
mod mas1_stop;
#[path = "moe2_reservation.rs"]
pub(in crate::pipeline::virtual_processor::tests) mod moe2_reservation;
use kaspa_consensus_core::{
    config::params::{
        PALW_T12_FULL_BOND_BUDGET_ENTRY, PALW_T12_FULL_GATE_C_ENTRY, PALW_T12_FULL_PROBABILISTIC_CONSTRAINTS_ENTRY,
        PALW_T12_G14_MODEL_BOND_ALLOCATION_ENTRY, PALW_T12_G14_MODEL_TIER_ENTRY,
    },
    palw_g14_gates_v1::{palw_isolated_g14_genesis_v1, palw_private_moe2_genesis},
    palw_model_market_v1::{PALW_MODEL_MARKET_VIRTUAL_SOMPI_V2, PalwModelMarketV1, moe2::settlement::Moe2SettlementBook},
};
use kaspa_rpc_core::RpcRawBlock;
use std::{fs::File, process::Command};

pub(in crate::pipeline::virtual_processor::tests) fn arm_private_registration(
    params: &mut kaspa_consensus_core::config::params::Params,
    current_tir: bool,
) {
    let base = params.genesis.clone();
    let isolation = Hash64::from_u64_word(64);
    let from = Some(ForkActivation::new(1));
    if current_tir {
        // The launch harness predates the shipped range evaluator (t12 DAA 3600).
        // The first heartbeat can still have DAA zero when registration is priced.
        let first = ForkActivation::new(0);
        params.palw_tir_v1 = Some(PalwTirFenceV1::testnet12_v1(first));
        params.sync_palw_tir_v1();
        (kaspa_consensus_core::palw_tir_fence2_v1::PALW_T12_TIR_FENCE2_ENTRY.set)(params, Some(first));
    }
    // The native TB1 rig retains the shipped model EVM at genesis. Its market
    // must already exist then; MOE2 registration still starts with the tier at 1.
    params.palw_model_market = Some(ForkActivation::new(params.palw_model_evm.map_or(1, |f| f.daa_score().min(1))));
    params.palw_reorg_strict_economic_win = Some(ForkActivation::new(0));
    for fence in [
        PALW_T12_FULL_BOND_BUDGET_ENTRY,
        PALW_T12_FULL_PROBABILISTIC_CONSTRAINTS_ENTRY,
        PALW_T12_G14_MODEL_BOND_ALLOCATION_ENTRY,
        PALW_T12_G14_MODEL_TIER_ENTRY,
        PALW_T12_FULL_GATE_C_ENTRY,
    ] {
        (fence.set)(params, from);
    }
    params.genesis = palw_isolated_g14_genesis_v1(&base, isolation).unwrap();
    assert_eq!(params.private_moe2_registration_from(), None);
    params.genesis = palw_private_moe2_genesis(&base, isolation).unwrap();
    assert_eq!(params.private_moe2_registration_from(), Some(1));
}

fn registration_config() -> (Config, PalwConsensusParamsV2, Premine, Premine) {
    let (config, _, premine, floats) = t12_tir_config(0);
    let mut params = config.params;
    arm_private_registration(&mut params, std::env::var_os("MISAKA_PRIVATE_QF1_FULL").is_some());
    params.validate_palw_v2().expect("the entire private ruleset validates");
    let config = ConfigBuilder::new(params).skip_proof_of_work().build();
    let PalwConsensusMode::ConsensusV2(bundle) = &config.params.palw_consensus_mode else { unreachable!() };
    let bundle = bundle.clone();
    (config, bundle, premine, floats)
}

pub(in crate::pipeline::virtual_processor::tests) struct MarketBranch {
    pub blocks: Vec<Block>,
    pub root: Hash64,
    pub change: TransactionOutpoint,
    pub displaced: TransactionOutpoint,
}

async fn market_heartbeat(chain: &mut T12Chain, step: u64, txs: Vec<Transaction>) -> Block {
    let block = chain.heartbeat(step, txs).await;
    let tc = &chain.ctx.consensus;
    let advertised = block.header.pruning_point;
    if advertised != chain.config.params.genesis.hash && tc.virtual_processor().palw_pruning_point_allowed_v2(advertised) {
        // Snapshot publication follows virtual acceptance asynchronously.
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let point = tc.pruning_point();
                use kaspa_consensus_core::errors::{
                    consensus::{ConsensusError, HistoryReadV1 as H},
                    pruning::PruningSnapshotReadErrorV1 as Snapshot,
                };
                // The writer may be publishing the next point between these
                // observations. Retry under the original timeout, never accept
                // a stale snapshot or mask a permanent read error.
                match tc.is_chain_ancestor_of(advertised, point) {
                    Ok(true) => match tc.try_pruning_point_palw_state_shared_v1(point) {
                        Ok(Some(_)) if tc.pruning_point() == point => break,
                        Ok(_) | Err(Snapshot::ResourceUnavailable | Snapshot::StorageUnavailable) => {}
                        Err(err) => panic!("market snapshot at {point}: {err}"),
                    },
                    Ok(false) | Err(ConsensusError::History(
                        H::GenerationChanged | H::Unavailable | H::Continue | H::Storage | H::Memory | H::Source, _,
                    )) => {}
                    Err(err) => panic!("market ancestry {advertised} to {point}: {err}"),
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("pruning processor captures the advertised prefix");
    }
    block
}

async fn market_branch(
    chain: &mut T12Chain,
    spend: Option<Transaction>,
    count: usize,
    change: TransactionOutpoint,
    displaced: TransactionOutpoint,
) -> MarketBranch {
    let step = chain.config.params.target_time_per_block();
    let mut blocks = vec![market_heartbeat(chain, step, spend.into_iter().collect()).await];
    for _ in 1..count {
        blocks.push(market_heartbeat(chain, step, vec![]).await);
    }
    assert!(chain.ctx.consensus.get_virtual_utxo_entry(change).is_some());
    assert!(chain.ctx.consensus.get_virtual_utxo_entry(displaced).is_none());
    MarketBranch { blocks, root: chain.tip_state().1.state_root(), change, displaced }
}

pub(in crate::pipeline::virtual_processor::tests) fn market_wire_config() -> (Config, PalwConsensusParamsV2, Premine, Premine) {
    let (mut cfg, bundle, premine, floats) = registration_config();
    cfg.is_archival = true;
    cfg.params.blockrate.finality_depth = 8;
    cfg.params.blockrate.pruning_depth = 16;
    (cfg, bundle, premine, floats)
}

/// Build a closed archival checkpoint from a signed registration, with the
/// registration already on the selected chain below the advertised pruning point.
pub(in crate::pipeline::virtual_processor::tests) async fn market_wire_source(
    path: &std::path::Path, parts: (Config, PalwConsensusParamsV2, Premine, Premine),
) -> (Config, PalwConsensusParamsV2, Premine, Premine, [Hash64; 2], [Hash64; 2], [MarketBranch; 3]) {
    kaspa_core::log::try_init_logger("info");
    let mut mined = mine_registration_on(Env::over(parts), &case("moe-top2-shared"), 2).await;
    let step = mined.env.config.params.target_time_per_block();
    let registration = mined.blocks[2].header.daa_score;
    for _ in 0..96 {
        market_heartbeat(&mut mined.env.chain, step, vec![]).await;
        let tc = &mined.env.chain.ctx.consensus;
        if tc.get_header(tc.pruning_point()).unwrap().daa_score > registration {
            break;
        }
    }
    let mut env = mined.env;
    let (attempt, claim) = env.chain.attempt(1, step, vec![], &|_| true).await;
    let (_, state) = env.chain.tip_state();
    let pending = state.claim(&claim).expect("attempt created its native claim");
    assert!(!pending.phase.is_terminal());
    assert!(pending.reserved > 0 && pending.escrowed_reward > 0);
    let tc = &env.chain.ctx.consensus;
    let point = tc.pruning_point();
    assert!(tc.get_header(point).unwrap().daa_score > env.chain.daa_of(mined.blocks[2].hash()));
    let snapshot = tc.pruning_point_palw_state_shared_v1(point).expect("servable post-registration point");
    assert!(snapshot.model_markets.contains_key(&mined.class_id));
    assert!(snapshot.tir_classes.contains_key(&mined.class_id));
    assert!(tc.get_header(point).unwrap().blue_score < attempt.header.blue_score);
    assert!(!snapshot.claims.contains_key(&claim));
    tc.checkpoint_database(path);
    // Both miners start at the genuine registered prefix. Build competing
    // spends of one genesis float and retain each miner's independent state root.
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let fork_path = dir.path().join("fork");
    tc.checkpoint_database(&fork_path);
    let db = kaspa_database::prelude::ConnBuilder::default()
        .with_files_limit(20)
        .with_db_path(fork_path)
        .with_create_if_missing(false)
        .build()
        .unwrap();
    let mut cfg = env.config.clone();
    cfg.process_genesis = false;
    let (tx, _rx) = async_channel::unbounded();
    let mut fork = t12_reopened_chain(TestConsensus::with_db(db, &cfg, tx), &cfg, &env.bundle, env.chain.ctx.simulated_time, 0x130000);
    let (outpoint, input) = env.floats[3].clone();
    let (_, prefix) = env.chain.tip_state();
    let spec = spec_of(&case("sliding-global"), 3, prefix.last_point().unwrap().daa_score + ACTIVATION_AHEAD);
    let registration = signed(&env, &prefix, &spec);
    let second = class_id_of(&registration);
    let a = carrier_of(&env, &registration, 3, CARRIER_FEE);
    mempool_verdict(&env, &a).unwrap();
    let mut b = Transaction::new(
        crate::constants::TX_VERSION,
        vec![TransactionInput::new(outpoint, vec![], 0, 1)],
        vec![TransactionOutput::new(input.amount - CARRIER_FEE, card_payout_spk(1))],
        0,
        kaspa_consensus_core::subnets::SUBNETWORK_ID_NATIVE,
        0,
        vec![],
    );
    sign_spend(&mut b, input, 3, cfg.params.storage_mass_parameter);
    let [ac, bc] = [&a, &b].map(|tx| TransactionOutpoint::new(tx.id(), 0));
    // An economic tie may switch only within two DAA of the common parent.
    // Three blocks of B win over two on A and leave B inside that window.
    let mut first = market_branch(&mut env.chain, Some(a), 1, ac, bc).await;
    let (block, branch_claim) = env.chain.attempt(0, step, vec![], &|_| true).await;
    assert_ne!(branch_claim, claim);
    first.blocks.push(block);
    first.root = env.chain.tip_state().1.state_root();
    let phases = [first, market_branch(&mut fork, Some(b), 3, bc, ac).await, market_branch(&mut env.chain, None, 3, ac, bc).await];
    (env.config, env.bundle, env.premine, env.floats, [mined.class_id, second], [claim, branch_claim], phases)
}

#[cfg(unix)]
#[derive(serde::Serialize, serde::Deserialize)]
struct RegistrationReplay {
    class_id: Hash64,
    artifact_root: Hash64,
    blocks: Vec<RpcRawBlock>,
    root: Hash64,
    fork: Vec<RpcRawBlock>,
    fork_root: Hash64,
    control: mas1_stop::ControlReplay,
    economics: moe2_reservation::Replay,
}

async fn heavier_fork(env: &Env, common: &Block) -> (Vec<Block>, Hash64) {
    let mut chain = t12_genesis_chain(&env.config, &env.bundle, &env.premine, &env.floats);
    arrive(&chain, common.clone(), "common parent").await;
    chain.ctx.simulated_time = common.header.timestamp;
    let mut blocks = Vec::new();
    for _ in 0..9 {
        blocks.push(chain.heartbeat(env.config.params.target_time_per_block(), Vec::new()).await);
    }
    (blocks, chain.tip_state().1.state_root())
}

/// Each process derives the full PALWTIR1 registration root from every tensor.
fn held_full_tile_case() -> Option<Case> {
    use misaka_palw_sdk::qf1_local::residual_tiles::Candidate;
    use misaka_palw_tir_exec::node::TirArtifactV1;
    use std::path::Path;
    let section = std::env::var_os("MISAKA_PRIVATE_QF1_TILES")?;
    let path = std::env::var_os("MISAKA_PRIVATE_QF1_FULL").expect("held fixed-scale parent");
    let parent = TirArtifactV1::open(Path::new(&path)).unwrap();
    let candidate = Candidate::over(&parent).unwrap();
    let source = candidate.open(&parent, Path::new(&section)).unwrap();
    let (class_id, root) = candidate.full_identity(&source).unwrap();
    let class = source.class().unwrap();
    assert_eq!(class.class_id(&root), class_id);
    assert_ne!(class_id, candidate.bind(&source).unwrap().identity().class);
    println!("full tile tensors pid={} class={class_id} inventory={root}", std::process::id());
    Some(Case { class, root, name: "full QF1 residual tiles".into(), real_root: true })
}

/// Independently accept a signed registration, then reorganize onto a branch without it.
#[cfg(unix)]
#[tokio::test]
async fn private_moe2_three_process_registration() {
    let mut env = Env::over(registration_config());
    let card = 2;
    let bond = env.chain.bonds[card];
    let (_, genesis) = env.chain.tip_state();
    let collateral = genesis.bond(&bond).unwrap().collateral;
    assert!(genesis.classes_iter().all(|(key, _)| genesis.model_market(key).is_none()));
    const PEER_INPUT: &str = "MISAKA_TEST_MOE2_REGISTRATION_BLOCKS";
    let peer_input = std::env::var_os(PEER_INPUT);
    let full = held_full_tile_case();
    let full_id = full.as_ref().map(|c| (c.class.class_id(&c.root), c.root));
    let (class_id, artifact_root, blocks, expected, fork, fork_root, remote_control, remote_economics) =
        if let Some(ref path) = peer_input {
            let replay: RegistrationReplay = serde_json::from_reader(File::open(path).unwrap()).unwrap();
            let decode = |raw: Vec<RpcRawBlock>| raw.into_iter().map(|row| Block::try_from(row).unwrap()).collect::<Vec<_>>();
            let blocks = decode(replay.blocks);
            for block in &blocks {
                arrive(&env.chain, block.clone(), "MOE2 registration").await;
            }
            (
                replay.class_id,
                replay.artifact_root,
                blocks,
                Some(replay.root),
                decode(replay.fork),
                replay.fork_root,
                Some(replay.control),
                Some(replay.economics),
            )
        } else {
            let c = full.unwrap_or_else(|| {
                match std::env::var_os("MISAKA_PRIVATE_QF1_FULL").or_else(|| std::env::var_os("MISAKA_PRIVATE_TB1_TIR_ARTIFACT")) {
                    Some(path) => {
                        let artifact = misaka_palw_tir_exec::node::TirArtifactV1::open(std::path::Path::new(&path)).unwrap();
                        Case {
                            class: artifact.class().unwrap(),
                            root: artifact.inventory_root().unwrap().0,
                            name: "held TIR".into(),
                            real_root: true,
                        }
                    }
                    None => case("moe-top2-shared"),
                }
            });
            let m = mine_registration_on(env, &c, card).await;
            env = m.env;
            let (fork, fork_root) = heavier_fork(&env, &m.blocks[0]).await;
            (m.class_id, c.root, m.blocks, None, fork, fork_root, None, None)
        };
    if let Some(expected) = full_id {
        assert_eq!(expected, (class_id, artifact_root));
    }
    let (tip, state) = env.chain.tip_state();
    assert_eq!(tip, blocks.last().unwrap().hash());
    let class = state.class(&class_id).expect("registered class");
    assert_eq!((class.artifact_root, class.registrant_bond), (artifact_root, Some(bond)));
    assert!(state.tir_class_v1(&class_id).is_some());
    let market = state.model_market(&class_id).expect("native market at registration");
    assert_eq!(market, &PalwModelMarketV1::open_virtual_v2(class.registered_daa, PALW_MODEL_MARKET_VIRTUAL_SOMPI_V2));
    let burn = collateral - state.bond(&bond).unwrap().collateral;
    assert_eq!(burn, kaspa_consensus_core::palw_state_v2::PALW_CLASS_REGISTRATION_BURN_SOMPI_V1);
    let (root, delta) = env.chain.vp().palw_state_v2_store.read().delta_of(tip).unwrap();
    assert_eq!(root, state.state_root());
    let mut book = Moe2SettlementBook::default();
    let catalog = env.bundle.state.model_tier_v1().unwrap();
    let undo = book.register_block(&state, catalog, &delta).unwrap();
    let undo = borsh::from_slice(&borsh::to_vec(&undo).unwrap()).unwrap();
    let registered = book.clone();
    let registration_parent = kaspa_consensus_core::palw_state_v2::revert_delta_v2(&state, &delta, &env.bundle.state).unwrap();
    let mut wrong_block = delta.point;
    wrong_block.block = fork.last().unwrap().hash();
    assert!(book.revert_market_block(&wrong_block, &registration_parent, &undo).is_err());
    assert!(book.revert_market_block(&delta.point, &state, &undo).is_err());
    assert_eq!(book, registered);
    book.revert_market_block(&delta.point, &registration_parent, &undo).unwrap();
    assert_eq!(book, Moe2SettlementBook::default());
    assert!(book.revert_market_block(&delta.point, &registration_parent, &undo).is_err());
    assert_eq!(book.register_block(&state, catalog, &delta).unwrap(), undo);
    assert_eq!(book, registered);
    assert_eq!(book.model(&class_id).unwrap().owner, Some(bond));
    println!(
        "pid={} tip={tip} root={root} class={class_id} artifact={artifact_root} daa={} burn={burn} market={market:?}",
        std::process::id(),
        class.registered_daa
    );
    // Run the two shallow reorg scenarios from the exact same registration prefix.
    // Concatenating the extensions instead moves the incumbent past the private
    // profile's shallow-reorg bound before the competing history even arrives.
    let (budget_observation, economics) = {
        let mut economic_env = Env::over(registration_config());
        for block in &blocks {
            arrive(&economic_env.chain, block.clone(), "MOE2 registration prefix").await;
        }
        economic_env.chain.ctx.simulated_time = blocks.last().unwrap().header.timestamp;
        let (_, economic_state) = economic_env.chain.tip_state();
        assert_eq!(economic_state.state_root(), root);
        let observed = moe2_reservation::exercise(&mut economic_env, &economic_state, book, class_id, remote_economics, &fork).await;
        let (economic_tip, rolled_back) = economic_env.chain.tip_state();
        assert_eq!(economic_tip, fork.last().unwrap().hash());
        assert_eq!(rolled_back.state_root(), fork_root);
        observed
    };
    let control = mas1_stop::exercise(&mut env, class_id, artifact_root, tip, remote_control.as_ref(), &fork).await;
    let stop_hash = Block::try_from(control.blocks[2].clone()).unwrap().hash();
    let (fork_tip, reverted) = env.chain.tip_state();
    assert_eq!(fork_tip, fork.last().unwrap().hash());
    assert_eq!(reverted.state_root(), fork_root);
    assert!(!env.chain.ctx.consensus.is_chain_ancestor_of(stop_hash, fork_tip).unwrap());
    assert!(reverted.class(&class_id).is_none() && reverted.model_market(&class_id).is_none());
    assert_eq!(reverted.bond(&bond).unwrap().collateral, collateral);
    println!("pid={} reverted_tip={fork_tip} reverted_root={fork_root} collateral_restored={burn}", std::process::id());
    if let Some(expected) = expected {
        assert_eq!(root, expected);
        let receipt = PathBuf::from(peer_input.unwrap()).with_file_name(format!("{}.json", std::process::id()));
        serde_json::to_writer(File::create(receipt).unwrap(), &(root, fork_root, budget_observation)).unwrap();
        return;
    }
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let path = dir.path().join("registration.json");
    let replay = RegistrationReplay {
        class_id,
        artifact_root,
        blocks: blocks.iter().map(RpcRawBlock::from).collect(),
        root,
        fork: fork.iter().map(RpcRawBlock::from).collect(),
        fork_root,
        control,
        economics,
    };
    serde_json::to_writer(File::create(&path).unwrap(), &replay).unwrap();
    let mut peers = Vec::new();
    for _ in 0..2 {
        let peer = Command::new(std::env::current_exe().unwrap())
            .args(["private_moe2_three_process_registration", "--test-threads=1", "--nocapture"])
            .env(PEER_INPUT, &path)
            .env_remove("MISAKA_PRIVATE_TB1_TIR_ARTIFACT")
            .spawn()
            .unwrap();
        peers.push(peer);
    }
    for mut peer in peers {
        assert!(peer.wait().unwrap().success());
        let receipt = File::open(dir.path().join(format!("{}.json", peer.id()))).unwrap();
        let roots: (Hash64, Hash64, moe2_reservation::Observation) = serde_json::from_reader(receipt).unwrap();
        assert_eq!(roots, (root, fork_root, budget_observation));
    }
}
