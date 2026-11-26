//! Independent readers for the private selected-Original fixture.
use super::*;
use kaspa_consensus_core::{palw_model_market_v1::moe2::award_reference::Moe2AwardReference, palw_tb1::panel_reply_carrier::actor_id};
use misaka_palw_remote::tb1_exposure::exec_input::material_request::{EndOpening, end_material_reply, end_material_request_for_draw};

const DIRECTORY: &str = "MISAKA_PRIVATE_QF1_MATERIAL_READER";

#[derive(Serialize, Deserialize)]
struct Input {
    tip: Hash64,
    state_root: Hash64,
    genesis: Hash64,
    rules: String,
    actor: Hash64,
    request_end: bool,
}

pub(super) fn produce(node: &Rig, actor: Hash64, disclosure: Option<(Hash64, &[u8])>) -> (Vec<u8>, Moe2AwardReference) {
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let root = dir.path();
    let (tip, state) = node.chain.tip_state();
    node.api().checkpoint_database(&root.join("db"));
    if let Some((original, bytes)) = disclosure {
        std::fs::write(root.join(format!("{original}.end")), bytes).unwrap();
    }
    let input = Input {
        tip,
        state_root: state.state_root(),
        genesis: node.config.params.genesis.hash,
        rules: node.config.params.consensus_params_id().to_string(),
        actor,
        request_end: disclosure.is_none(),
    };
    serde_json::to_writer(File::create_new(root.join("input.json")).unwrap(), &input).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["private_registered_tb1_pending_freeze", "--ignored", "--test-threads=1"])
        .env(DIRECTORY, root)
        .status()
        .unwrap();
    assert!(status.success());
    let (pid, bytes, reference): (u32, Vec<u8>, Vec<u8>) =
        serde_json::from_reader(File::open(root.join("output.json")).unwrap()).unwrap();
    assert_ne!(pid, std::process::id());
    let reference = Moe2AwardReference::decode(&reference).unwrap();
    peer_log!("QF1 process reader pid={pid} request={} tip={tip} original={}", input.request_end, reference.claim);
    (bytes, reference)
}

pub(super) fn read_if_requested(config: &Config, bundle: &PalwConsensusParamsV2) -> bool {
    let Some(root) = std::env::var_os(DIRECTORY) else { return false };
    let root = Path::new(&root);
    let input: Input = serde_json::from_reader(File::open(root.join("input.json")).unwrap()).unwrap();
    assert_eq!(input.genesis, config.params.genesis.hash);
    assert_eq!(input.rules, config.params.consensus_params_id().to_string());
    let cold = stable_panel::reopen_checkpoint(config, &root.join("db"));
    let (tip, state) = cold.virtual_processor().palw_v2_reader_state(&bundle.state).unwrap().unwrap();
    assert_eq!((tip, state.state_root()), (input.tip, input.state_root));
    let pair = if input.request_end {
        let key = native_fixture_panel_actors().into_iter().find(|k| actor_id(&k.verification_key) == input.actor).unwrap();
        let page = cold.palw_qf1_material_duties(tip, input.actor, None, 64).unwrap();
        let [draw] = page.draws.as_slice() else { panic!("expected one selected Original") };
        end_material_request_for_draw(cold.as_ref(), tip, draw, EndOpening::End, &key, [101; 32]).unwrap()
    } else {
        let (pending, _) = cold.palw_qf1_pending_material_page(tip, input.actor, None).unwrap();
        let [id] = pending.as_slice() else { panic!("expected one outstanding request") };
        end_material_reply(cold.as_ref(), tip, *id, input.actor, || std::fs::read(root.join(format!("{id}.end")))).unwrap().unwrap()
    };
    serde_json::to_writer(
        File::create_new(root.join("output.json")).unwrap(),
        &(std::process::id(), pair.0, pair.1.encode().as_slice()),
    )
    .unwrap();
    true
}
