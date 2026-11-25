//! Create public bootstrap files and four independent, valueless fixture enrollments.
use kaspa_consensus_core::{
    Hash64,
    config::drill::{PalwDrillKeyRoleV1, PalwDrillKeyV1, PalwDrillSaltV1, palw_t12_drill_fee_float_outpoint_v1},
    palw_tb1::{bootstrap::Tb1BootstrapPlan, panel_policy::Tb1PanelPolicy, panel_reply_carrier::actor_id},
};
use kaspad_lib::private_integration::{enroll_private_tb1_holder, private_tb1_native_params, private_tb1_params};
use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, path::Path};

fn main() -> Result<(), Box<dyn std::error::Error>> {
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
    let params = match std::env::args().nth(2).as_deref() {
        None | Some("tb1-v1") => private_tb1_params(&salt, path)?,
        Some("tb1-native-v1") => private_tb1_native_params(&salt, path)?,
        _ => return Err("unknown TB1 fixture profile".into()),
    };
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
        points[(i % 2) as usize][i as usize] = Some(format!("{}:{}", p.transaction_id, p.index));
        fs::write(
            holder.join("ready-fees.json"),
            serde_json::to_vec(&serde_json::json!({"outpoints":points,"maximum_fee_sompi":1_000_000}))?,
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
        serde_json::json!({"genesis":params.genesis.hash.to_string(), "genesisMs":params.genesis.timestamp, "rounds":rounds,
        "consensusParamsId": params.consensus_params_id().to_string(), "pay":heartbeat.address(kaspa_addresses::Prefix::Testnet).to_string()})
    );
    Ok(())
}
