//! Independently funded readers for the private selected-Original fixture.
use super::*;
use kaspa_consensus_core::tx::{Transaction, TransactionOutpoint};
use kaspa_consensus_core::{palw_model_market_v1::moe2::award_reference::Moe2AwardReference, palw_tb1::panel_reply_carrier::actor_id};

const DIRECTORY: &str = "MISAKA_PRIVATE_QF1_MATERIAL_READER";

#[derive(Serialize, Deserialize)]
struct Input {
    tip: Hash64,
    state_root: Hash64,
    genesis: Hash64,
    rules: String,
}

fn write_seed(root: &Path, name: &str, seed: [u8; 32]) {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(root.join(name)).unwrap();
    file.write_all(&seed).unwrap();
}

// Each resident holder has one fee key and two distinct outpoints.
pub(super) const REQUEST_PAYER: usize = 2;
pub(super) const ANSWER_PAYER: usize = 3;

pub(super) fn fund_roles(node: &Rig) -> Transaction {
    use kaspa_consensus_core::{
        subnets::SUBNETWORK_ID_NATIVE,
        tx::{TransactionInput, TransactionOutput},
    };
    let (point, entry) = node
        .api()
        .get_virtual_utxos(None, 1_000_000, false)
        .into_iter()
        .find(|(p, e)| {
            !e.is_coinbase
                && e.amount > 20_000_000
                && e.script_public_key == card_payout_spk(REQUEST_PAYER)
                && node.api().palw_bond_payout_payload_v2(kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(*p)).is_none()
        })
        .expect("unbonded holder funding source");
    let available = entry.amount - 2_000_000;
    let outputs = [REQUEST_PAYER, REQUEST_PAYER, ANSWER_PAYER, ANSWER_PAYER]
        .into_iter()
        .enumerate()
        .map(|(i, payer)| TransactionOutput::new(available / 4 + if i == 3 { available % 4 } else { 0 }, card_payout_spk(payer)))
        .collect();
    let mut tx = Transaction::new(
        crate::constants::TX_VERSION,
        vec![TransactionInput::new(point, vec![], 0, 1)],
        outputs,
        0,
        SUBNETWORK_ID_NATIVE,
        0,
        vec![],
    );
    super::super::super::t12_round_lane_e2e::sign_spend(&mut tx, entry, REQUEST_PAYER, node.config.params.storage_mass_parameter);
    tx
}

pub(super) struct Assignment<'a> {
    pub points: [TransactionOutpoint; 2],
    pub disclosure: Option<(Hash64, &'a [u8], bool)>,
}

fn configure(node: &Rig, root: &Path, actor: Hash64, assignment: &Assignment<'_>) {
    let (tip, state) = node.chain.tip_state();
    node.api().checkpoint_database(&root.join("db"));
    let outpoints = assignment.points.map(|p| format!("{}:{}", p.transaction_id, p.index));
    let mut fees = serde_json::json!({
        "material_only_genesis": node.config.params.genesis.hash,
        "maximum_fee_sompi": 2_000_000,
        "outpoints": [[null,null,null,null],[null,null,null,null]]
    });
    let payer = if let Some((original, bytes, retry)) = assignment.disclosure {
        std::fs::write(root.join(format!("{original}.end")), bytes).unwrap();
        let subject = if node.config.params.private_qf1_public_material() {
            serde_json::json!("public_end")
        } else {
            serde_json::json!(actor)
        };
        fees["panel_answers"] = serde_json::json!([{
            "actor": subject, "outpoints": outpoints, "original": retry.then_some(original),
            "retry_from_change": retry, "discover_original": !retry
        }]);
        ANSWER_PAYER
    } else if node.config.params.private_qf1_public_material() {
        fees["panel_material"] = serde_json::json!({"outpoints": outpoints, "end_record": true, "public_request": true});
        REQUEST_PAYER
    } else {
        let seed = [[91; 32], [92; 32], [93; 32]]
            .into_iter()
            .find(|seed| actor_id(&ml_dsa_65::generate_key_pair(*seed).verification_key) == actor)
            .unwrap();
        write_seed(root, "panel-material.seed", seed);
        fees["panel_material"] = serde_json::json!({"outpoints": outpoints, "end_record": true});
        REQUEST_PAYER
    };
    let mut seed = [0xB0; 32];
    seed[0] += payer as u8;
    write_seed(root, "ready-fee.seed", seed);
    serde_json::to_writer(File::create_new(root.join("ready-fees.json")).unwrap(), &fees).unwrap();
    let input = Input {
        tip,
        state_root: state.state_root(),
        genesis: node.config.params.genesis.hash,
        rules: node.config.params.consensus_params_id().to_string(),
    };
    serde_json::to_writer(File::create_new(root.join("input.json")).unwrap(), &input).unwrap();
}

pub(super) async fn deliver<const N: usize>(
    node: &Rig,
    actor: Hash64,
    assignments: [Assignment<'_>; N],
) -> [kaspa_consensus_core::block::MutableBlock; N] {
    let dirs = assignments.map(|assignment| {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        configure(node, dir.path(), actor, &assignment);
        dir
    });
    super::super::super::g14_kernel_route_e2e::receive_holder_pair(node.api(), &node.config, |address| {
        dirs.each_ref().map(|dir| {
            Command::new(std::env::current_exe().unwrap())
                .args(["private_registered_tb1_pending_freeze", "--ignored", "--test-threads=1", "--nocapture"])
                .env(DIRECTORY, dir.path())
                .env("MISAKA_PRIVATE_QF1_RECEIVER", address.to_string())
                .env("MISAKA_PRIVATE_QF1_DELIVERY_BLOCKS", N.to_string())
                .spawn()
                .unwrap()
        })
    })
    .await
}

pub(super) fn verified_pair(node: &Rig, block: &kaspa_consensus_core::block::MutableBlock, payer: usize) -> Vec<Transaction> {
    let mut pair: [Transaction; 2] = block.transactions[1..].to_vec().try_into().unwrap();
    pair.sort_by_key(|tx| Moe2AwardReference::decode(&tx.payload).is_ok());
    assert_eq!(block.header.direct_parents(), [node.api().get_sink()]);
    assert!(pair.iter().all(Transaction::id_is_current));
    let paid = pair.each_ref().map(|tx| {
        let [input] = tx.inputs.as_slice() else { panic!("expected one authorized fee input") };
        let [output] = tx.outputs.as_slice() else { panic!("expected one change output") };
        let coin = node.api().get_virtual_utxo_entry(input.previous_outpoint).unwrap();
        assert_eq!(output.script_public_key, coin.script_public_key);
        assert_eq!(coin.script_public_key, card_payout_spk(payer));
        let p = &node.config.params;
        let calc = kaspa_consensus_core::mass::MassCalculator::new(
            p.mass_per_tx_byte,
            p.mass_per_script_pub_key_byte,
            p.mass_per_sig_op,
            p.storage_mass_parameter,
        );
        let fee = coin.amount.checked_sub(output.value).unwrap();
        assert_eq!(fee, kaspa_pq_validator_core::relay_fee_for_compute_mass(calc.calc_non_contextual_masses(tx).compute_mass));
        assert!((1..=2_000_000).contains(&fee));
        fee
    });
    let reference = Moe2AwardReference::decode(&pair[1].payload).unwrap();
    peer_log!("QF1 process signer request={} fees={paid:?} original={}", payer == REQUEST_PAYER, reference.claim);
    Vec::from(pair)
}

pub(super) async fn read_if_requested(config: &Config, bundle: &PalwConsensusParamsV2) -> bool {
    let Some(root) = std::env::var_os(DIRECTORY) else { return false };
    let root = Path::new(&root);
    let input: Input = serde_json::from_reader(File::open(root.join("input.json")).unwrap()).unwrap();
    assert_eq!(input.genesis, config.params.genesis.hash);
    assert_eq!(input.rules, config.params.consensus_params_id().to_string());
    let cold = stable_panel::reopen_checkpoint(config, &root.join("db"));
    let (tip, state) = cold.virtual_processor().palw_v2_reader_state(&bundle.state).unwrap().unwrap();
    assert_eq!((tip, state.state_root()), (input.tip, input.state_root));
    let address = std::env::var("MISAKA_PRIVATE_QF1_RECEIVER").unwrap().parse().unwrap();
    super::super::super::g14_kernel_route_e2e::send_holder_pair(&cold, config, address, root).await;
    true
}
