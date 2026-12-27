//! Resolve the ordinary Testnet12 profile for the read-only paid Final audit.
//! The caller compares both resulting fingerprints to the selected four-node checkpoint.
use kaspa_consensus_core::{
    config::{
        gc2_input::sha256_reader,
        params::{OverrideParams, Params, palw_t12_shipped_params},
    },
    network::{NetworkId, NetworkType},
};
use std::{error::Error, fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt, path::Path};

const MAX_PROFILE_BYTES: u64 = 4 << 20;

pub(super) fn resolve(command: &str, config: &Path) -> Result<(Params, Option<String>), Box<dyn Error>> {
    // CONFIG is a placeholder for the other commands, including all signing and funding operations.
    if config == Path::new("-")
        || !matches!(
            command,
            "--read-t12-hex64-final"
                | "--read-t12-market"
                | "--read-t12-service"
                | "--read-t12-queue"
                | "--read-t12-sell-payout"
                | "--read-t12-position"
        )
    {
        return Ok((palw_t12_shipped_params(), None));
    }

    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(config)?;
    if !file.metadata()?.is_file() {
        return Err("expected a regular file for the public Testnet12 profile".into());
    }
    let mut raw = Vec::new();
    file.take(MAX_PROFILE_BYTES + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_PROFILE_BYTES {
        return Err("oversize public Testnet12 profile".into());
    }

    // OverrideParams also accepts native experiments and ignores unknown keys. Limit this
    // reader to the public paid profile and its supported successors. Decode the original
    // bytes directly with the node's types so duplicate fields cannot be collapsed.
    let input: serde_json::Value = serde_json::from_slice(&raw)?;
    let fields = input.as_object().ok_or("expected a public Testnet12 profile object")?;
    for key in fields.keys() {
        if !matches!(
            key.as_str(),
            "palw_common_duty" | "palw_mad2_first" | "palw_tb1_generation" | "palw_first_lead_t12" | "palw_t12_model_authority"
        ) {
            return Err(format!("unsupported public Testnet12 profile field {key}").into());
        }
    }
    let overrides: OverrideParams = serde_json::from_slice(&raw)?;
    let parsed = serde_json::to_value(&overrides)?;
    if overrides.palw_common_duty.is_none() || fields.iter().any(|(key, value)| parsed.get(key) != Some(value)) {
        return Err("missing public common duty or unrecognized Testnet12 profile data".into());
    }
    let base = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
    let params = base.override_params(overrides)?.validated_runtime_params()?;
    // The MAD2 boundary and all later fences extend the DAA 24,618 public contract.
    // Do not let an internally consistent alternate duty table replace that history.
    let prior = params.mad2_first_predecessor().unwrap_or(&params);
    if prior.consensus_params_id().to_string() != "448983ffa0f2894f09516b529a3734fdaeea071d888859185d5a0ef7d146623d"
        || prior.consensus_schedule_id().to_string() != "771fa22b4d09b7c2d1de5065a973bf7c68645aaa81a38d879cbb9f4eeb551669"
    {
        return Err("public Testnet12 common-duty predecessor differs".into());
    }
    Ok((params, Some(sha256_reader(raw.as_slice())?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        Hash64,
        config::ConfigBuilder,
        palw_bond_budget_v1::first_lead::{ExecHistory, Testnet12Fence},
        palw_gc2::capacity_v1::CapacityAnchorV1,
        palw_tb1::{common_role::handover::generation::Rules, mad2_first::FirstEnrollmentV1},
    };
    use serde_json::{Value, json};
    use std::fs;

    const FINAL: &str = "--read-t12-hex64-final";
    const PROFILE: &str = include_str!("../../../misaka/apps/dnsseeder/tests/t12-24618.json");

    #[test]
    fn only_paid_observations_apply_the_public_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        fs::write(&path, PROFILE).unwrap();
        let (shipped, digest) = resolve(FINAL, Path::new("-")).unwrap();
        assert!(digest.is_none());
        for command in ["--t12-assign-model-capital", "--t12-fund-recovery", "--t12-vote-hex64", "--execute-t12-hex64"] {
            let (params, digest) = resolve(command, &path).unwrap();
            assert!(digest.is_none());
            assert_eq!(params.consensus_params_id(), shipped.consensus_params_id());
        }
        for command in
            [FINAL, "--read-t12-market", "--read-t12-service", "--read-t12-queue", "--read-t12-sell-payout", "--read-t12-position"]
        {
            let (params, digest) = resolve(command, &path).unwrap();
            assert_eq!(digest.as_deref(), Some("39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9"));
            assert_ne!(params.consensus_params_id(), shipped.consensus_params_id());
            assert_ne!(params.consensus_schedule_id(), shipped.consensus_schedule_id());
            assert!(params.palw_post_final_policy_at(24_618).is_some());
        }
    }

    #[test]
    fn first_exec_v4_and_generation_extend_the_same_mad2_predecessor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        let mut input: Value = serde_json::from_str(PROFILE).unwrap();
        let mut prior = palw_t12_shipped_params().override_params(serde_json::from_str(PROFILE).unwrap()).unwrap();
        let h = Hash64::from_u64_word;
        let anchor = CapacityAnchorV1 { block: h(1), daa_score: 32_100, blue_score: 131_000, palw_state: h(2) };
        let stage = FirstEnrollmentV1::new(&prior, 32_101, anchor).unwrap();
        prior.install_mad2_first_activation(stage).unwrap();
        input["palw_mad2_first"] = json!(stage);
        let mut openings = [None; 7];
        openings[0] = Some((131_798, h(9)));
        let fence = Testnet12Fence {
            genesis: prior.genesis.hash,
            prior_params: prior.consensus_params_id(),
            prior_schedule: prior.consensus_schedule_id(),
            activation_daa: 33_620,
            openings,
            exec_history: Some(ExecHistory { through_daa: 33_619, selected_block: h(11), census: h(12), unused_mask: 0x7f }),
        };
        let generation = Rules {
            genesis: fence.genesis,
            prior_params: fence.prior_params,
            prior_schedule: fence.prior_schedule,
            activation_daa: fence.activation_daa,
            candidate_intent: false,
            bounded_role_controls: false,
            protected_key_intake: false,
            shared_job_capacity: false,
            edge_commitments: None,
            follow_plan: None,
            receipt_calendar: false,
            restart: None,
            blue_after_result: [[240, 304, 328, 352, 376, 400], [64, 128, 152, 176, 200, 418], [460, 524, 548, 572, 596, 620]],
            daa_after_start: [[100, 110], [112, 120], [160, 185]],
            max_shift: 3,
        };
        input["palw_first_lead_t12"] = json!(fence);
        input["palw_tb1_generation"] = json!(generation);
        let raw = serde_json::to_vec(&input).unwrap();
        fs::write(&path, &raw).unwrap();
        let (loaded, digest) = resolve(FINAL, &path).unwrap();
        // Build the same config that kaspad passes to getPalwNodeStatus. Profile IDs
        // describe all installed fences, even at a point preceding their activation.
        let base = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        let node = ConfigBuilder::new(base.override_params(serde_json::from_slice(&raw).unwrap()).unwrap()).build();
        assert_eq!(loaded.genesis.hash, node.params.genesis.hash);
        assert_eq!(loaded.consensus_params_id(), node.params.consensus_params_id());
        assert_eq!(loaded.consensus_schedule_id(), node.params.consensus_schedule_id());
        assert_ne!(loaded.consensus_params_id(), prior.consensus_params_id());
        assert_ne!(loaded.consensus_schedule_id(), prior.consensus_schedule_id());
        assert_eq!(loaded.palw_first_lead_t12, Some(fence));
        assert_eq!(loaded.palw_tb1_generation, Some(generation));
        assert_eq!(loaded.consensus_params_id_at_role_cut(33_619), prior.consensus_params_id());
        assert_eq!(digest, Some(sha256_reader(raw.as_slice()).unwrap()));
        // The heights alone cannot distinguish two proposed histories at the same cut.
        let mut other = input.clone();
        other["palw_first_lead_t12"]["exec_history"]["census"] = json!(h(13));
        fs::write(&path, serde_json::to_vec(&other).unwrap()).unwrap();
        let (other, _) = resolve(FINAL, &path).unwrap();
        assert_eq!(loaded.fence_schedule_v1(), other.fence_schedule_v1());
        assert_ne!(loaded.consensus_params_id(), other.consensus_params_id());
        assert_ne!(loaded.consensus_schedule_id(), other.consensus_schedule_id());
        input["palw_tb1_generation"]["prior_schedule"] = json!(loaded.consensus_schedule_id());
        fs::write(&path, serde_json::to_vec(&input).unwrap()).unwrap();
        assert!(resolve(FINAL, &path).is_err());
    }

    #[test]
    fn bad_public_profile_never_falls_back_to_compiled_parameters() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        assert!(resolve(FINAL, &path).is_err());
        assert!(resolve(FINAL, dir.path()).is_err());
        for raw in [
            "{}".to_owned(),
            "{".to_owned(),
            PROFILE.replacen('{', r#"{"skip_proof_of_work":true,"#, 1),
            PROFILE.replacen('{', r#"{"unknown":null,"#, 1),
            PROFILE.replacen('{', r#"{"palw_common_duty":null,"#, 1),
            PROFILE.replacen("\"model_governance\": {", r#""model_governance": {"unknown":1,"#, 1),
            PROFILE.replace("3783", "3782"),
        ] {
            fs::write(&path, raw).unwrap();
            assert!(resolve(FINAL, &path).is_err());
        }
        let file = fs::File::create(&path).unwrap();
        file.set_len(MAX_PROFILE_BYTES + 1).unwrap();
        assert!(resolve(FINAL, &path).is_err());
    }
}
