//! Exercise the parent calculation against the actual two-tip DAG and
//! RocksDB stores. The harness genesis has test keys and no approved TB1
//! schedule. Supply only the relative cut to the calculation. No receipt,
//! registration, award or clock decision is installed in either chain.
use super::new_miner_data;
use super::t12_round_lane_e2e::{
    T12Chain, card_payout_spk, sign_spend, t12_genesis_chain, t12_genesis_chain_on, t12_reopened_chain, t12_with_harness_cards_and_evm,
};
use crate::{
    consensus::test_consensus::TestConsensus, model::stores::virtual_state::VirtualStateStoreReader,
    pipeline::virtual_processor::test_block_builder::TestBlockBuilder, processes::window::WindowManager,
};
use kaspa_consensus_core::{
    api::ConsensusApi,
    block::Block,
    blockstatus::BlockStatus,
    config::{Config, ConfigBuilder, params::ForkActivation},
    errors::block::RuleError,
    palw_mode_v2::PalwConsensusMode,
    palw_real_share_v1::PALW_T12_USEFUL_WORK_FENCES_V1,
    tx::{Transaction, TransactionInput, TransactionOutput},
};
use kaspa_database::{create_temp_db, prelude::ConnBuilder};

async fn deliver(chain: &T12Chain, block: &Block) {
    let status = chain.ctx.consensus.validate_and_insert_block(block.clone()).virtual_state_task.await.unwrap();
    assert!(status.has_block_body());
}

fn assert_same_tip(a: &T12Chain, b: &T12Chain, last: &Block) {
    for peer in [a, b] {
        assert_eq!(peer.sink(), last.hash());
        assert_eq!(peer.ctx.consensus.block_status(last.hash()), BlockStatus::StatusUTXOValid);
        assert_eq!(peer.tip_state().0, last.hash());
    }
    assert_eq!(a.tip_state().1.state_root(), b.tip_state().1.state_root());
    let utxos = |c: &T12Chain| {
        c.ctx.consensus.get_virtual_utxos(None, 1_000_000, false).into_iter().collect::<std::collections::HashMap<_, _>>()
    };
    assert_eq!(utxos(a), utxos(b));
    let state = |c: &T12Chain| c.vp().virtual_stores.read().state.get().unwrap();
    let (x, y) = (state(a), state(b));
    assert_eq!(x.ghostdag_data.blue_score, y.ghostdag_data.blue_score);
    assert_eq!(x.daa_score, y.daa_score);
    assert_eq!(x.multiset.clone().finalize(), y.multiset.clone().finalize());
    assert_eq!(x.accepted_tx_ids, y.accepted_tx_ids);
}

fn with_attempt_clock(initial: &Config) -> Config {
    let mut params = initial.params.clone();
    for fence in PALW_T12_USEFUL_WORK_FENCES_V1 {
        (fence.set)(&mut params, Some(ForkActivation::always()));
    }
    params.validate_palw_v2().unwrap();
    ConfigBuilder::new(params).skip_proof_of_work().build()
}

async fn check_clock_boundary(steps: usize) {
    kaspa_core::log::try_init_logger("warn");
    let (initial, _, premine, floats) = t12_with_harness_cards_and_evm(true);
    let config = with_attempt_clock(&initial);
    let PalwConsensusMode::ConsensusV2(bundle) = &config.params.palw_consensus_mode else { unreachable!() };
    let mut early = t12_genesis_chain(&config, bundle, &premine, &floats);
    let late = t12_genesis_chain(&config, bundle, &premine, &floats);
    for _ in 0..8 {
        let beat = early.heartbeat(1_000, vec![]).await;
        deliver(&late, &beat).await;
    }
    let side = early.build_attempt(0, 1, vec![], &|_| true).0.to_immutable();
    for _ in 0..steps {
        let beat = early.heartbeat(1_000, vec![]).await;
        deliver(&late, &beat).await;
    }
    let sink = early.sink();
    deliver(&early, &side).await;
    let vp = early.vp();
    let full = vp.virtual_stores.read().state.get().unwrap();
    let dag = &full.ghostdag_data;
    let window = vp.window_manager.block_daa_window(dag).unwrap();
    let next = vp.ghostdag_manager.ghostdag(&[sink]);
    let fresh = vp.window_manager.block_daa_window(&next).unwrap();
    let (_, state) = early.tip_state();
    let point = state.last_point().unwrap();
    let cut = point.blue_score + 1;
    assert!(window.clock.attempt_ticks && full.parents.contains(&side.hash()));
    assert_eq!(dag.blue_score, cut + 1);
    assert_eq!((fresh.daa_score, fresh.clock.granted), (window.daa_score, window.clock.granted));
    let choice = vp.tb1_parents_at_cut(point, dag, &window, cut);
    if steps == 2 {
        // Both views grant the same DAA but dropping the attempt changes
        // the next slot. This was the original negative observation.
        assert_ne!(window.clock.cursor, fresh.clock.cursor);
        assert!(choice.is_none());
        return;
    }
    assert_eq!(steps, 3);
    assert_eq!(window.clock, fresh.clock);
    let (parents, _, _) = choice.expect("same clock");
    let template = TestBlockBuilder::new(vp.clone()).build_block_template_with_parents(parents, new_miner_data(), vec![]).unwrap();
    // A restamp would execute EVM against another parent set on this
    // peer. Only the peer whose current virtual matches can do it here.
    assert!(matches!(vp.heartbeat_adapt_block_template(template), Err(RuleError::EvmTemplateExecutionFailed(reason))
        if reason.contains("build a fresh template")));
    assert_eq!(early.sink(), sink);
    assert_eq!(late.sink(), sink);
    let other = late.vp();
    // The receiver has only imported blocks so far. Its first template
    // must use the same harness clock, not the host wall clock.
    other.set_template_time_for_test(vp.template_clock.load(std::sync::atomic::Ordering::Relaxed));
    let template =
        TestBlockBuilder::new(other.clone()).build_block_template_with_parents(vec![sink], new_miner_data(), vec![]).unwrap();
    let before = template.block.header.timestamp;
    let (adapted, _) = other.heartbeat_adapt_block_template(template).unwrap();
    assert!(adapted.block.header.timestamp > before);
    let beat = adapted.block.to_immutable();
    deliver(&early, &beat).await;
    deliver(&late, &beat).await;
    deliver(&late, &side).await;
    assert_same_tip(&early, &late, &beat);
}

#[tokio::test]
async fn equal_daa_and_grant_cannot_hide_a_different_cursor() {
    check_clock_boundary(2).await;
}

#[tokio::test]
async fn evm_restamp_needs_the_matching_virtual_parent_set() {
    check_clock_boundary(3).await;
}

#[tokio::test]
async fn empty_attempt_rejoins_once_with_equal_state_after_restart() {
    kaspa_core::log::try_init_logger("warn");
    let (initial, _, premine, floats) = t12_with_harness_cards_and_evm(true);
    let config = with_attempt_clock(&initial);
    let PalwConsensusMode::ConsensusV2(bundle) = &config.params.palw_consensus_mode else { unreachable!() };
    let (_lifetime, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
    let (sender, _rx) = async_channel::unbounded();
    let mut early = t12_genesis_chain_on(TestConsensus::with_db(db.clone(), &config, sender), &config, bundle, &premine, &floats);
    let late = t12_genesis_chain(&config, bundle, &premine, &floats);
    for _ in 0..8 {
        let beat = early.heartbeat(1_000, vec![]).await;
        deliver(&late, &beat).await;
    }
    let side = early.build_attempt(0, 1, vec![], &|_| true).0.to_immutable();
    assert_eq!(side.transactions.len(), 1);
    assert!(side.evm_payload.is_empty());
    // Build a longer heartbeat branch so no tie-break depends on the
    // randomized signature or coinbase of the sibling attempt. Four
    // children also leave the side outside the current clock reference
    // and put this template on a step that needs no EVM restamping.
    for _ in 0..4 {
        let beat = early.heartbeat(1_000, vec![]).await;
        deliver(&late, &beat).await;
    }
    let sink = early.sink();
    deliver(&early, &side).await;
    assert_eq!(early.sink(), sink);
    let vp = early.vp();
    let full = vp.virtual_stores.read().state.get().unwrap();
    assert!(full.parents.contains(&side.hash()));
    let dag = &full.ghostdag_data;
    let window = vp.window_manager.block_daa_window(dag).unwrap();
    assert!(window.clock.attempt_ticks);
    let (_, state) = early.tip_state();
    let point = state.last_point().unwrap();
    let cut = point.blue_score + 1;
    assert_eq!(dag.blue_score, cut + 1);
    assert!(vp.tb1_cut_template(&state, dag, &window).is_none(), "no schedule on the harness genesis");
    for bad in [point.blue_score, dag.blue_score] {
        assert!(vp.tb1_parents_at_cut(point, dag, &window, bad).is_none());
    }
    let (parents, narrow, fresh) = vp.tb1_parents_at_cut(point, dag, &window, cut).expect("inert side attempt");
    assert_eq!(parents, vec![sink]);
    assert_eq!((narrow.blue_score, fresh.daa_score, fresh.clock), (cut, window.daa_score, window.clock));
    // Build from the parents returned by the production calculation.
    // This runs the virtual fold again, including the EVM lane.
    let template = TestBlockBuilder::new(vp.clone()).build_block_template_with_parents(parents, new_miner_data(), vec![]).unwrap();
    let (template, _) = vp.heartbeat_adapt_block_template(template).unwrap();
    let boundary = template.block.to_immutable();
    assert_eq!(boundary.header.direct_parents(), &[sink]);
    assert_eq!((boundary.header.blue_score, boundary.header.daa_score), (cut, fresh.daa_score));
    deliver(&early, &boundary).await;
    deliver(&late, &boundary).await;
    assert_eq!(early.sink(), boundary.hash());
    assert!(early.ctx.consensus.get_virtual_parents().contains(&side.hash()));
    assert!(!late.ctx.consensus.get_virtual_parents().contains(&side.hash()));
    assert_eq!(early.tip_state().1.state_root(), late.tip_state().1.state_root());
    assert!(!early.ctx.consensus.get_block_acceptance_data(boundary.hash()).unwrap().iter().any(|m| m.block_hash == side.hash()));
    let simulated_time = boundary.header.timestamp;
    let nonce = early.nonce_for_reopen();
    drop(vp);
    drop(early);
    let mut resumed = config.clone();
    resumed.process_genesis = false;
    let (sender, _rx2) = async_channel::unbounded();
    let mut early = t12_reopened_chain(TestConsensus::with_db(db.clone(), &resumed, sender), &resumed, bundle, simulated_time, nonce);
    assert!(early.ctx.consensus.get_virtual_parents().contains(&side.hash()));
    deliver(&late, &side).await;
    assert_same_tip(&early, &late, &boundary);
    let merge = early.heartbeat(1_000, vec![]).await;
    assert!(merge.header.direct_parents().contains(&side.hash()));
    assert_eq!(merge.header.blue_score, cut + 2);
    deliver(&late, &merge).await;
    assert_same_tip(&early, &late, &merge);
    let next = early.heartbeat(1_000, vec![]).await;
    deliver(&late, &next).await;
    assert_same_tip(&early, &late, &next);
    for peer in [&early, &late] {
        let count = |block: &Block| {
            peer.ctx.consensus.get_block_acceptance_data(block.hash()).unwrap().iter().filter(|m| m.block_hash == side.hash()).count()
        };
        assert_eq!((count(&merge), count(&next)), (1, 0));
        assert!(!peer.ctx.consensus.get_virtual_parents().contains(&side.hash()));
        for (outpoint, entry) in &floats {
            assert_eq!(peer.ctx.consensus.get_virtual_utxo_entry(*outpoint), Some(entry.clone()));
        }
    }
}

#[tokio::test]
async fn a_side_attempt_with_a_payment_cannot_be_deferred() {
    kaspa_core::log::try_init_logger("warn");
    let (initial, _, premine, floats) = t12_with_harness_cards_and_evm(true);
    let config = with_attempt_clock(&initial);
    let PalwConsensusMode::ConsensusV2(bundle) = &config.params.palw_consensus_mode else { unreachable!() };
    let mut chain = t12_genesis_chain(&config, bundle, &premine, &floats);
    for _ in 0..8 {
        chain.heartbeat(1_000, vec![]).await;
    }
    let (outpoint, entry) = floats[1].clone();
    let mut payment = Transaction::new(
        crate::constants::TX_VERSION,
        vec![TransactionInput::new(outpoint, vec![], 0, 1)],
        vec![TransactionOutput::new(entry.amount - 200_000, card_payout_spk(1))],
        0,
        kaspa_consensus_core::subnets::SUBNETWORK_ID_NATIVE,
        0,
        vec![],
    );
    sign_spend(&mut payment, entry, 1, config.params.storage_mass_parameter);
    let side = chain.build_attempt(0, 1, vec![payment.clone()], &|_| true).0.to_immutable();
    assert_eq!(side.transactions.len(), 2);
    for _ in 0..4 {
        chain.heartbeat(1_000, vec![]).await;
    }
    let sink = chain.sink();
    deliver(&chain, &side).await;
    assert_eq!(chain.sink(), sink);
    let vp = chain.vp();
    let full = vp.virtual_stores.read().state.get().unwrap();
    let dag = &full.ghostdag_data;
    assert!(full.parents.contains(&side.hash()));
    let window = vp.window_manager.block_daa_window(dag).unwrap();
    let (_, state) = chain.tip_state();
    let point = state.last_point().unwrap();
    assert_eq!(dag.blue_score, point.blue_score + 2);
    // Same clock and branch depth as the inert case. A change to the
    // grant or cursor must not be what prevents delaying this payment.
    let next = vp.ghostdag_manager.ghostdag(&[sink]);
    let fresh = vp.window_manager.block_daa_window(&next).unwrap();
    assert!(window.clock.attempt_ticks);
    assert_eq!((fresh.daa_score, fresh.clock), (window.daa_score, window.clock));
    assert!(vp.tb1_parents_at_cut(point, dag, &window, point.blue_score + 1).is_none());
    let merge = chain.heartbeat(1_000, vec![]).await;
    assert!(merge.header.direct_parents().contains(&side.hash()));
    let accepted = chain.ctx.consensus.get_block_acceptance_data(merge.hash()).unwrap();
    assert_eq!(
        accepted
            .iter()
            .filter(|m| m.block_hash == side.hash())
            .flat_map(|m| &m.accepted_transactions)
            .filter(|t| t.transaction_id == payment.id())
            .count(),
        1
    );
    assert!(chain.ctx.consensus.get_virtual_utxo_entry(outpoint).is_none());
}
