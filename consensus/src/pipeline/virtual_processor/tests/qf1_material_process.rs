//! Independently funded readers for the private selected-Original fixture.
use super::*;
use kaspa_consensus_core::tx::{Transaction, TransactionOutpoint};
use kaspa_consensus_core::{palw_model_market_v1::moe2::award_reference::Moe2AwardReference, palw_tb1::panel_reply_carrier::actor_id};
use misaka_palw_remote::tb1_exposure::exec_input::material_request::{EndOpening, end_material_reply, end_material_request_for_draw};

const DIRECTORY: &str = "MISAKA_PRIVATE_QF1_MATERIAL_READER";

#[derive(Serialize, Deserialize)]
enum Funding {
    Request([TransactionOutpoint; 2]),
    Answer([TransactionOutpoint; 2]),
    SplitAnswer([TransactionOutpoint; 2]),
}

#[derive(Serialize, Deserialize)]
struct Input {
    tip: Hash64,
    state_root: Hash64,
    genesis: Hash64,
    rules: String,
    actor: Hash64,
    funding: Funding,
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

pub(super) async fn produce(
    node: &Rig,
    actor: Hash64,
    points: [TransactionOutpoint; 2],
    disclosure: Option<(Hash64, &[u8], bool)>,
) -> (Vec<Transaction>, Option<kaspa_consensus_core::block::MutableBlock>) {
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let root = dir.path();
    let (tip, state) = node.chain.tip_state();
    node.api().checkpoint_database(&root.join("db"));
    let funding = if let Some((original, bytes, retry)) = disclosure {
        std::fs::write(root.join(format!("{original}.end")), bytes).unwrap();
        if retry { Funding::SplitAnswer(points) } else { Funding::Answer(points) }
    } else {
        Funding::Request(points)
    };
    let input = Input {
        tip,
        state_root: state.state_root(),
        genesis: node.config.params.genesis.hash,
        rules: node.config.params.consensus_params_id().to_string(),
        actor,
        funding,
    };
    serde_json::to_writer(File::create_new(root.join("input.json")).unwrap(), &input).unwrap();
    let (pid, block) = super::super::super::g14_kernel_route_e2e::receive_holder_pair(node.api(), &node.config, |address| {
        Command::new(std::env::current_exe().unwrap())
            .args(["private_registered_tb1_pending_freeze", "--ignored", "--test-threads=1"])
            .env(DIRECTORY, root)
            .env("MISAKA_PRIVATE_QF1_RECEIVER", address.to_string())
            .spawn()
            .unwrap()
    })
    .await;
    let mut pair: [Transaction; 2] = block.transactions[1..].to_vec().try_into().unwrap();
    pair.sort_by_key(|tx| Moe2AwardReference::decode(&tx.payload).is_ok());
    assert_ne!(pid, std::process::id());
    assert!(pair.iter().all(Transaction::id_is_current));
    let paid = pair.each_ref().map(|tx| {
        let [input] = tx.inputs.as_slice() else { panic!("expected one authorized fee input") };
        let [output] = tx.outputs.as_slice() else { panic!("expected one change output") };
        let coin = node.api().get_virtual_utxo_entry(input.previous_outpoint).unwrap();
        assert_eq!(output.script_public_key, coin.script_public_key);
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
    peer_log!(
        "QF1 process signer pid={pid} request={} tip={tip} fees={paid:?} original={}",
        matches!(input.funding, Funding::Request(_)),
        reference.claim
    );
    (Vec::from(pair), Some(block))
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
    super::super::super::g14_kernel_route_e2e::send_holder_pair(&cold, config, address, |native| {
        assert_eq!(native.get_sink(), tip);
        let (pair, funding, payer_card) = match input.funding {
            Funding::Request(points) => {
                let key = native_fixture_panel_actors().into_iter().find(|k| actor_id(&k.verification_key) == input.actor).unwrap();
                let page = native.palw_qf1_material_duties(tip, input.actor, None, 64).unwrap();
                let [draw] = page.draws.as_slice() else { panic!("expected one selected Original") };
                let pair = end_material_request_for_draw(native, tip, draw, EndOpening::End, &key, [101; 32]).unwrap();
                (pair, points.map(|point| (point, native.get_virtual_utxo_entry(point).unwrap())), REQUEST_PAYER)
            }
            Funding::Answer(points) | Funding::SplitAnswer(points) => {
                let (pending, _) = native.palw_qf1_pending_material_page(tip, input.actor, None).unwrap();
                let [id] = pending.as_slice() else { panic!("expected one outstanding request") };
                let pair = end_material_reply(native, tip, *id, input.actor, || std::fs::read(root.join(format!("{id}.end"))))
                    .unwrap()
                    .unwrap();
                let funding = if matches!(input.funding, Funding::Answer(_)) {
                    points.map(|point| (point, native.get_virtual_utxo_entry(point).unwrap()))
                } else {
                    let case = native.palw_qf1_pending_material_case(tip, *id, input.actor).unwrap().unwrap();
                    misaka_palw_remote::tb1_exposure::exec_input::material_request::material_pair_retry_inputs(
                        native,
                        tip,
                        case.request_block(),
                        points,
                        [&pair.0, &pair.1.encode()],
                    )
                    .unwrap()
                    .expect("each input must be unspent or have authenticated direct change")
                };
                (pair, funding, ANSWER_PAYER)
            }
        };
        let [packet, reference] = funding;
        let sign = |(point, utxo): (_, kaspa_consensus_core::tx::UtxoEntry), payload| {
            assert!(!utxo.is_coinbase && utxo.amount > 2_000_000);
            assert_eq!(utxo.script_public_key, card_payout_spk(payer_card));
            assert!(native.palw_bond_payout_payload_v2(kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(point)).is_none());
            let payer = TestConsensus::palw_v2_registry_keypair(payer_card as u64);
            kaspa_pq_validator_core::palw_carrier::fund_holder_carrier(config, payer, point, &utxo, payload, 2_000_000).unwrap()
        };
        [sign(packet, pair.0), sign(reference, pair.1.encode().to_vec())]
    })
    .await;
    true
}
