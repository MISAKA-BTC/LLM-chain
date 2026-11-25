//! Create public bootstrap files and four independent, valueless fixture enrollments.
use kaspa_consensus_core::{
    Hash64,
    config::drill::{
        PalwDrillKeyRoleV1, PalwDrillKeyV1, PalwDrillSaltV1, palw_t12_drill_fee_float_outpoint_v1, palw_t12_drill_genesis_utxos_v1,
    },
    palw_tb1::{bootstrap::Tb1BootstrapPlan, panel_policy::Tb1PanelPolicy, panel_reply_carrier::actor_id},
};
use kaspad_lib::private_integration::{enroll_private_tb1_holder, private_tb1_native_params, private_tb1_params, private_tb1_short_params};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

fn fixture_params(
    salt: &PalwDrillSaltV1,
    config: &Path,
    profile: &str,
) -> Result<kaspa_consensus_core::config::params::Params, String> {
    match profile {
        "tb1-v1" => private_tb1_params(salt, config),
        "tb1-short-v1" => private_tb1_short_params(salt, config),
        "tb1-native-v1" => private_tb1_native_params(salt, config),
        _ => Err("unknown TB1 fixture profile".into()),
    }
}

fn read_preparation(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{
        palw_mode_v2::PalwConsensusMode, palw_state_v2::PalwStateCarriageV2, palw_tb1::qualification::QualifiedExecPanel,
    };
    let [config, profile, path, block, root] = args else { return Err("expected CONFIG PROFILE CARRIAGE BLOCK ROOT".into()) };
    let params = fixture_params(&PalwDrillSaltV1::from_bytes([31; 32]).unwrap(), config.as_ref(), profile)?;
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err("missing PALW V2 state".into()) };
    let mut bytes = Vec::new();
    fs::File::open(path)?.take((64 << 20) + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 64 << 20 {
        return Err("oversize preparation carriage".into());
    }
    let carriage: PalwStateCarriageV2 = borsh::from_slice(&bytes)?;
    let point = carriage.last_point.ok_or("missing preparation point")?;
    if point.block != block.parse::<Hash64>()? {
        return Err("preparation state names another block".into());
    }
    let weightless = params.palw_uncertified_weightless.is_some_and(|f| f.is_active(point.daa_score));
    let state = carriage.into_state_v3(&bundle.state, Some(root.parse()?), weightless, params.palw_canonical_work_daa())?;
    let (exec, panel) = state.tb1_exec_panel_preparation(point.block, point.block).ok_or("no retained TB1 preparation")?;
    let (eq, pq) = (exec.qualification(), panel.qualification());
    let rounds = QualifiedExecPanel::new(exec.round(), &eq, panel.round(), &pq)?;
    println!(
        "{}",
        serde_json::json!({"marker":Hash64::from_bytes(rounds.commitment()).to_string(),
        "rounds":[Hash64::from_bytes(exec.round().id()).to_string(),Hash64::from_bytes(panel.round().id()).to_string()],
        "qualificationRoots":[Hash64::from_bytes(eq.root()).to_string(),Hash64::from_bytes(pq.root()).to_string()],
        "dealers":[eq.dealers(),pq.dealers()]})
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().nth(1).as_deref() == Some("--read-preparation") {
        return read_preparation(&std::env::args().skip(2).collect::<Vec<_>>());
    }
    let path = std::env::args_os().nth(1).ok_or("usage: tb1-ready-fixture NEW_DIRECTORY")?;
    let path = Path::new(&path);
    fs::create_dir(path)?;
    let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
    let keys = [1, 2, 3, 4, 5, 6, 7, 8].map(|i| libcrux_ml_dsa::ml_dsa_65::generate_key_pair([i; 32]).verification_key);
    let mut candidates = [4, 5, 6].map(|i| (actor_id(&keys[i]), 1));
    candidates.sort();
    let panel = Tb1PanelPolicy { candidates, seats: 2, material_provider: keys[7].as_slice().try_into()?, max_originals: 1 };
    let plan = Tb1BootstrapPlan {
        isolation: Hash64::from_bytes([17; 64]),
        holder_keys: [0, 1, 2, 3].map(|i| keys[i].as_slice().try_into().unwrap()),
        exchange_blue: 1,
        complaint_blue: 3,
        reveal_blue: 4,
        consistent_blue: 6,
        ready_blue: 13,
        rounds: [[17, 25, 48], [64, 78, 120]],
    };
    let encoded = borsh::to_vec(&plan)?;
    fs::write(path.join("plan.borsh"), &encoded)?;
    fs::write(path.join("panel.borsh"), borsh::to_vec(&panel)?)?;
    let params = fixture_params(&salt, path, std::env::args().nth(2).as_deref().unwrap_or("tb1-v1"))?;
    let quorum = match std::env::args().nth(3).as_deref() {
        None => false,
        Some("--quorum") => true,
        _ => return Err("unknown fixture funding mode".into()),
    };
    let genesis_utxos = palw_t12_drill_genesis_utxos_v1(&salt);
    let mut splits = Vec::new();
    for i in 0..4 {
        let holder = path.join(format!("holder-{i}"));
        fs::create_dir(&holder)?;
        fs::create_dir(holder.join("outbox"))?;
        fs::write(holder.join("plan.borsh"), &encoded)?;
        let fee_key = PalwDrillKeyV1::derive(&salt, PalwDrillKeyRoleV1::Bond, i);
        for (name, bytes) in
            [("signing.seed", [i as u8 + 1; 32]), ("storage.key", [i as u8 + 56; 32]), ("ready-fee.seed", fee_key.seed)]
        {
            fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(holder.join(name))?.write_all(&bytes)?;
        }
        let mut points: [[Option<String>; 4]; 2] = Default::default();
        let p = palw_t12_drill_fee_float_outpoint_v1(&salt, i);
        let mut preparation = None;
        if quorum {
            // Three holders per dealer and three dealers per round, with a
            // distinct spendable child of the holder's fee float for each row.
            let assigned: Vec<_> = points
                .iter_mut()
                .flat_map(|round| round[..3].iter_mut().enumerate())
                .filter(|(dealer, _)| *dealer != i as usize)
                .collect();
            let mut split = kaspa_pq_validator_core::ValidatorKey::from_seed(fee_key.seed).build_funded_split_tx(
                p,
                &genesis_utxos[&p],
                1_000_000,
                assigned.len() + usize::from(i == 0),
                params.storage_mass_parameter,
            )?;
            split.finalize();
            if i == 0 {
                preparation =
                    Some(serde_json::json!({"outpoint": format!("{}:{}", split.id(), assigned.len()), "dealer_masks":[7,7]}));
            }
            for (index, (_, point)) in assigned.into_iter().enumerate() {
                *point = Some(format!("{}:{index}", split.id()));
            }
            splits.push(serde_json::json!({"id":split.id().to_string(), "transaction":kaspa_rpc_core::RpcTransaction::from(&split)}));
        } else {
            points[(i % 2) as usize][i as usize] = Some(format!("{}:{}", p.transaction_id, p.index));
        }
        fs::write(
            holder.join("ready-fees.json"),
            serde_json::to_vec(&serde_json::json!({"outpoints":points,"maximum_fee_sompi":1_000_000,"preparation":preparation}))?,
        )?;
        enroll_private_tb1_holder(&params, &holder)?;
    }
    let domain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
        params.net.to_string().as_bytes(),
        Some(params.genesis.hash),
    );
    let rounds = plan.rounds(domain.as_bytes())?.map(|round| Hash64::from_bytes(round.id()).to_string());
    let heartbeat = PalwDrillKeyV1::derive(&salt, PalwDrillKeyRoleV1::Heartbeat, 0);
    println!(
        "{}",
        serde_json::json!({"genesis":params.genesis.hash.to_string(), "genesisMs":params.genesis.timestamp, "registrationFromDaa":params.private_moe2_registration_from(),"splits":splits, "rounds":rounds,
        "consensusParamsId": params.consensus_params_id().to_string(), "pay":heartbeat.address(kaspa_addresses::Prefix::Testnet).to_string()})
    );
    Ok(())
}
