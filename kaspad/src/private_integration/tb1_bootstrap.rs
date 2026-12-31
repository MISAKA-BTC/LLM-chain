//! Explicit bootstrap configuration for the feature-only loopback probe.
use kaspa_consensus_core::{
    Hash64,
    config::{
        drill::{PalwDrillSaltV1, palw_chain_params_v1, palw_drill_network_v1},
        params::Params,
    },
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_g14_gates_v1::palw_private_moe2_tb1_panel_genesis,
    palw_tb1::{bootstrap::Tb1BootstrapPlan, panel_policy::Tb1PanelPolicy, panel_reply_carrier::actor_id},
};
use std::{io::Read, path::Path};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tb1Profile {
    Legacy,
    Native,
    Short,
    PublicFinal,
    PaidQf1,
    PaidQf1Fast,
    PaidQf1FastLegacy,
    PaidQf1FastCourt520,
}

impl Tb1Profile {
    fn fast(self) -> bool {
        matches!(self, Self::PaidQf1Fast | Self::PaidQf1FastLegacy | Self::PaidQf1FastCourt520)
    }

    pub(super) fn of_params(params: &Params) -> Self {
        if params.has_private_paid_qf1_full_row_genesis() {
            Self::PaidQf1Fast
        } else if params.has_private_paid_qf1_fast_court_genesis() {
            Self::PaidQf1FastCourt520
        } else if params.private_paid_qf1_fast() {
            Self::PaidQf1FastLegacy
        } else if params.private_paid_qf1() {
            Self::PaidQf1
        } else if params.private_fow1_public_final() {
            Self::PublicFinal
        } else if params.palw_dns_retirement.is_none() {
            Self::Legacy
        } else if params.private_moe2_registration_from() == Some(1) {
            Self::Short
        } else {
            Self::Native
        }
    }
}

/// Recreate the full policy from the same salt and the two genesis commitments.
/// Network peers need only the public configuration files.
pub(super) fn params_for_ids(salt: &PalwDrillSaltV1, plan: Hash64, panel: Hash64, profile: Tb1Profile) -> Result<Params, String> {
    let mut params = palw_chain_params_v1(palw_drill_network_v1(), Some(salt)).map_err(|e| format!("salted T12: {e}"))?;
    // Keep the salted UTXO commitment and the complete coinbase script. The
    // two TB1 commitments replace the generic drill miner-data label so the
    // genesis transaction fits the ordinary coinbase payload limit.
    params.genesis.coinbase_payload = params
        .genesis
        .coinbase_payload
        .strip_suffix(b"misaka-palw-t12-drill")
        .ok_or("TB1 requires an ordinary drill salt without another private genesis profile")?;
    let short_schedule = profile.fast() || matches!(profile, Tb1Profile::Short | Tb1Profile::PublicFinal | Tb1Profile::PaidQf1);
    let paid = profile.fast() || profile == Tb1Profile::PaidQf1;
    if profile != Tb1Profile::Legacy {
        // Commit the choice of native-settlement rules into the genesis as well
        // as the consensus fingerprint. The original enrollment cannot reopen here.
        let marker = match profile {
            Tb1Profile::PaidQf1Fast => b"TB1SHT3",
            Tb1Profile::PaidQf1FastCourt520 => b"TB1SHT2",
            _ if short_schedule => b"TB1SHT1",
            _ => b"TB1NAT1",
        };
        params.genesis.coinbase_payload = Box::leak([params.genesis.coinbase_payload, marker].concat().into_boxed_slice());
    }
    params.genesis = if profile.fast() {
        kaspa_consensus_core::palw_g14_gates_v1::palw_private_paid_qf1_fast_genesis_for_ids(&params.genesis, plan, panel)
    } else if profile == Tb1Profile::PaidQf1 {
        kaspa_consensus_core::palw_g14_gates_v1::palw_private_paid_qf1_genesis_for_ids(&params.genesis, plan, panel)
    } else if profile == Tb1Profile::PublicFinal {
        kaspa_consensus_core::palw_g14_gates_v1::palw_private_fow1_public_final_genesis_for_ids(&params.genesis, plan, panel)
    } else {
        palw_private_moe2_tb1_panel_genesis(&params.genesis, plan, panel)
    }
    .map_err(str::to_owned)?;
    if profile.fast() {
        params = kaspa_consensus_core::config::params::private_paid_fast_card(salt, params.genesis)?;
    }
    if params.genesis.coinbase_payload.len() > params.max_coinbase_payload_len {
        return Err("TB1 genesis exceeds coinbase payload limit".into());
    }
    if params.private_tb1_bootstrap_plan() != Some(plan) || params.private_tb1_panel_policy() != Some(panel) {
        return Err("TB1 genesis did not commit the exact plan and PANEL policy".into());
    }
    if paid {
        // The short rehearsal must register the real TIR class before its first EXEC close.
        let activation = kaspa_consensus_core::config::params::ForkActivation::new(0);
        params.palw_tir_v1 = Some(kaspa_consensus_core::palw_tir_v1::PalwTirFenceV1::testnet12_v1(activation));
        params.sync_palw_tir_v1();
        (kaspa_consensus_core::palw_tir_fence2_v1::PALW_T12_TIR_FENCE2_ENTRY.set)(&mut params, Some(activation));
    }
    if short_schedule {
        use kaspa_consensus_core::config::params::{
            ForkActivation, PALW_T12_FULL_BOND_BUDGET_ENTRY, PALW_T12_FULL_GATE_C_ENTRY, PALW_T12_FULL_MODEL_TIER_ENTRY,
            PALW_T12_FULL_PROBABILISTIC_CONSTRAINTS_ENTRY, PALW_T12_G14_GATE_C_ATTESTOR_LIABILITY_ENTRY,
            PALW_T12_G14_MODEL_BOND_ALLOCATION_ENTRY,
        };
        let first = Some(ForkActivation::new(1));
        params.palw_model_market = Some(ForkActivation::new(params.palw_model_evm.map_or(1, |f| f.daa_score().min(1))));
        params.palw_reorg_strict_economic_win = Some(ForkActivation::new(0));
        for fence in [
            PALW_T12_FULL_BOND_BUDGET_ENTRY,
            PALW_T12_FULL_PROBABILISTIC_CONSTRAINTS_ENTRY,
            PALW_T12_G14_MODEL_BOND_ALLOCATION_ENTRY,
            PALW_T12_FULL_MODEL_TIER_ENTRY,
            PALW_T12_FULL_GATE_C_ENTRY,
            PALW_T12_G14_GATE_C_ATTESTOR_LIABILITY_ENTRY,
        ] {
            (fence.set)(&mut params, first);
        }
        if params.private_moe2_registration_from() != Some(1) {
            return Err("short TB1 schedule requires the private registration rules at DAA 1".into());
        }
    }
    params.validate_palw_v1().map_err(|e| format!("TB1 configuration: {e}"))?;
    params.validate_palw_v2().map_err(|e| e.to_string())?;
    if profile != Tb1Profile::Legacy {
        params = super::with_native_settlement_policy(params);
        params.validate_palw_v2_private_rule_e_v1().map_err(|e| e.to_string())?;
    }
    Ok(params)
}

fn read<T: borsh::BorshDeserialize>(path: &Path) -> Result<T, String> {
    let file = crate::open_regular_input(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("expected a regular TB1 configuration file".into());
    }
    let mut bytes = Vec::new();
    file.take(16385).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > 16384 {
        return Err("oversized TB1 configuration".into());
    }
    borsh::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}
pub fn private_tb1_params(salt: &PalwDrillSaltV1, directory: &Path) -> Result<Params, String> {
    bootstrap_params(salt, directory, Tb1Profile::Legacy)
}

pub fn private_tb1_native_params(salt: &PalwDrillSaltV1, directory: &Path) -> Result<Params, String> {
    bootstrap_params(salt, directory, Tb1Profile::Native)
}

pub fn private_tb1_short_params(salt: &PalwDrillSaltV1, directory: &Path) -> Result<Params, String> {
    bootstrap_params(salt, directory, Tb1Profile::Short)
}

pub fn private_fow1_public_final_params(salt: &PalwDrillSaltV1, directory: &Path) -> Result<Params, String> {
    bootstrap_params(salt, directory, Tb1Profile::PublicFinal)
}

pub fn private_paid_qf1_params(salt: &PalwDrillSaltV1, directory: &Path) -> Result<Params, String> {
    bootstrap_params(salt, directory, Tb1Profile::PaidQf1)
}

// Leave time for original preparation and signing after EXEC release. PANEL's release
// follows its close by more than one pruning depth plus a finality sample interval.
pub const PRIVATE_PAID_FAST_ROUNDS: [[u64; 3]; 2] = [[65, 1850, 2560], [2000, 3800, 4802]];
const PRIVATE_PAID_FAST_COURT520_ROUNDS: [[u64; 3]; 2] = [[65, 1850, 2560], [2000, 3800, 4801]];
const PRIVATE_PAID_FAST_LEGACY_ROUNDS: [[u64; 3]; 2] = [[65, 1850, 2560], [2000, 3800, 4800]];

fn paid_profile(plan: &Tb1BootstrapPlan) -> Tb1Profile {
    match plan.rounds {
        PRIVATE_PAID_FAST_ROUNDS => Tb1Profile::PaidQf1Fast,
        PRIVATE_PAID_FAST_COURT520_ROUNDS => Tb1Profile::PaidQf1FastCourt520,
        PRIVATE_PAID_FAST_LEGACY_ROUNDS => Tb1Profile::PaidQf1FastLegacy,
        _ => Tb1Profile::PaidQf1,
    }
}

pub fn private_paid_qf1_fast_params(salt: &PalwDrillSaltV1, directory: &Path) -> Result<Params, String> {
    let plan: Tb1BootstrapPlan = read(&directory.join("plan.borsh"))?;
    let policy: Tb1PanelPolicy = read(&directory.join("panel.borsh"))?;
    let profile = paid_profile(&plan);
    if !profile.fast() {
        return Err("fast paid node requires a short paid schedule".into());
    }
    validate_bootstrap(salt, &plan, &policy, profile)
}

/// Stopped readers receive the persisted plan, not a live node's CLI. Both generated
/// paid schedules have distinct windows and the resulting private genesis commits the plan ID.
pub fn private_paid_qf1_config_params(salt: &PalwDrillSaltV1, directory: &Path) -> Result<Params, String> {
    let plan: Tb1BootstrapPlan = read(&directory.join("plan.borsh"))?;
    let policy: Tb1PanelPolicy = read(&directory.join("panel.borsh"))?;
    let profile = paid_profile(&plan);
    validate_bootstrap(salt, &plan, &policy, profile)
}

pub fn private_paid_qf1_fast_plan_params(
    salt: &PalwDrillSaltV1,
    plan: &Tb1BootstrapPlan,
    policy: &Tb1PanelPolicy,
) -> Result<Params, String> {
    validate_bootstrap(salt, plan, policy, Tb1Profile::PaidQf1Fast)
}

fn bootstrap_params(salt: &PalwDrillSaltV1, directory: &Path, profile: Tb1Profile) -> Result<Params, String> {
    let plan: Tb1BootstrapPlan = read(&directory.join("plan.borsh"))?;
    let policy: Tb1PanelPolicy = read(&directory.join("panel.borsh"))?;
    validate_bootstrap(salt, &plan, &policy, profile)
}

pub fn private_paid_qf1_plan_params(
    salt: &PalwDrillSaltV1,
    plan: &Tb1BootstrapPlan,
    policy: &Tb1PanelPolicy,
) -> Result<Params, String> {
    validate_bootstrap(salt, plan, policy, Tb1Profile::PaidQf1)
}

fn validate_bootstrap(
    salt: &PalwDrillSaltV1,
    plan: &Tb1BootstrapPlan,
    policy: &Tb1PanelPolicy,
    profile: Tb1Profile,
) -> Result<Params, String> {
    if profile.fast()
        && (paid_profile(plan) != profile
            || [plan.exchange_blue, plan.complaint_blue, plan.reveal_blue, plan.consistent_blue, plan.ready_blue]
                != [49, 51, 52, 54, 61])
    {
        return Err("fast paid profile requires its fixed short schedule".into());
    }
    if profile == Tb1Profile::PaidQf1 && paid_profile(plan).fast() {
        return Err("fast paid plan requires its own private genesis".into());
    }
    if (profile.fast() || matches!(profile, Tb1Profile::PublicFinal | Tb1Profile::PaidQf1))
        && (plan.isolation == Hash64::default() || policy.seats != 1)
    {
        return Err("public Final requires an isolated TB1 plan and one selected replay seat".into());
    }
    let params = params_for_ids(salt, plan.id(), policy.id(), profile)?;
    if profile.fast() {
        for [close, release, deadline] in plan.rounds {
            let stable = close.checked_add(params.pruning_depth()).and_then(|n| n.checked_add(params.finality_depth()));
            if stable.is_none_or(|n| release < n) || release >= deadline {
                return Err("fast TB1 publication window does not cover native pruning and finality".into());
            }
        }
    }
    let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    plan.rounds(domain.as_bytes()).map_err(|e| e.to_string())?;
    use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey as PublicKey;
    let provider = actor_id(&PublicKey::new(policy.material_provider));
    let candidates = &policy.candidates;
    if !(1..=16).contains(&policy.max_originals)
        || !(1..=candidates.len()).contains(&(policy.seats as usize))
        || candidates.windows(2).any(|pair| pair[0].0 >= pair[1].0)
        || candidates.iter().any(|&(id, weight)| {
            id == Hash64::default()
                || id == provider
                || weight == 0
                || weight > kaspa_consensus_core::palw_panel_v2::PALW_DRAW_WEIGHT_MAX_MSK_V1
        })
        || plan.holder_keys.iter().any(|k| {
            let id = actor_id(&PublicKey::new(*k));
            id == provider || candidates.iter().any(|c| c.0 == id)
        })
    {
        return Err("invalid TB1 PANEL population or overlapping holder/provider identity".into());
    }
    Ok(params)
}

#[cfg(test)]
mod tests {
    use super::*;
    use libcrux_ml_dsa::ml_dsa_87::generate_key_pair;

    #[test]
    fn peers_pin_both_files_and_first_enrollment_is_exclusive() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let keys = [1, 2, 3, 4, 5, 6, 7, 8].map(|i| generate_key_pair([i; 32]).verification_key);
        let mut candidates = [4, 5, 6].map(|i| (actor_id(&keys[i]), 1));
        candidates.sort();
        let mut policy =
            Tb1PanelPolicy { candidates, seats: 2, material_provider: keys[7].as_slice().try_into().unwrap(), max_originals: 1 };
        let plan = Tb1BootstrapPlan {
            isolation: Hash64::from_u64_word(17),
            holder_keys: [0, 1, 2, 3].map(|i| keys[i].as_slice().try_into().unwrap()),
            exchange_blue: 1,
            complaint_blue: 3,
            reveal_blue: 4,
            consistent_blue: 6,
            ready_blue: 13,
            rounds: [[17, 25, 48], [64, 78, 120]],
        };
        std::fs::write(path.join("plan.borsh"), borsh::to_vec(&plan).unwrap()).unwrap();
        let panel_file = path.join("panel.borsh");
        std::fs::write(&panel_file, borsh::to_vec(&policy).unwrap()).unwrap();
        let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
        let p = private_tb1_params(&salt, path).unwrap();
        let native = private_tb1_native_params(&salt, path).unwrap();
        let short = private_tb1_short_params(&salt, path).unwrap();
        assert!(private_fow1_public_final_params(&salt, path).is_err());
        let mut one_seat = policy.clone();
        one_seat.seats = 1;
        std::fs::write(&panel_file, borsh::to_vec(&one_seat).unwrap()).unwrap();
        let final_profile = private_fow1_public_final_params(&salt, path).unwrap();
        let paid = private_paid_qf1_params(&salt, path).unwrap();
        assert!(paid.private_paid_qf1() && paid.private_fow1_public_final());
        assert!(paid.palw_tir_fence2_active_at(1));
        assert_ne!(paid.genesis.hash, final_profile.genesis.hash);
        assert!(!final_profile.private_paid_qf1() && !short.private_paid_qf1() && !p.private_paid_qf1());
        assert_eq!(
            params_for_ids(&salt, plan.id(), one_seat.id(), Tb1Profile::of_params(&paid)).unwrap().consensus_params_id(),
            paid.consensus_params_id()
        );
        let fast_plan = Tb1BootstrapPlan {
            exchange_blue: 49,
            complaint_blue: 51,
            reveal_blue: 52,
            consistent_blue: 54,
            ready_blue: 61,
            rounds: PRIVATE_PAID_FAST_ROUNDS,
            ..plan.clone()
        };
        assert!(private_paid_qf1_fast_plan_params(&salt, &plan, &one_seat).is_err());
        let fast = private_paid_qf1_fast_plan_params(&salt, &fast_plan, &one_seat).unwrap();
        assert!(fast.private_paid_qf1() && fast.private_paid_qf1_fast());
        assert_ne!(paid.genesis.hash, fast.genesis.hash);
        assert_eq!(paid.genesis.utxo_commitment, fast.genesis.utxo_commitment);
        assert_eq!((fast.finality_depth(), fast.heartbeat_work_log2_for_genesis()), (50, 12));
        assert_eq!(fast.private_tb1_bootstrap_plan(), Some(fast_plan.id()));
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &fast.palw_consensus_mode else {
            panic!("short paid genesis requires a V2 bundle");
        };
        assert_eq!(bundle.court.max_close_bytes(), kaspa_consensus_core::palw_fp_devnet_v3::PRIVATE_PAID_QF1_CLOSE_BYTES);
        assert_eq!(bundle.court.max_close_chunks(), 52);
        assert!(bundle.court.max_terminal_macs() >= 4_194_304 && bundle.court.max_operand_count() >= 5);
        assert!(kaspa_consensus_core::palw_tir_admission_v1::palw_tir_carriable_close_bytes_v1(&bundle.court) >= 1_422_367);
        let prior = Tb1BootstrapPlan { rounds: PRIVATE_PAID_FAST_COURT520_ROUNDS, ..fast_plan.clone() };
        let prior_params = validate_bootstrap(&salt, &prior, &one_seat, paid_profile(&prior)).unwrap();
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(prior_bundle) = &prior_params.palw_consensus_mode
        else {
            panic!("previous short paid genesis requires a V2 bundle");
        };
        assert_eq!((prior_params.pruning_depth(), prior_bundle.state.window_court()), (1680, 520));
        assert!(fast.pruning_depth() > prior_params.pruning_depth());
        assert_eq!(bundle.state.window_court(), 528);
        assert_ne!(prior_params.genesis.hash, fast.genesis.hash);
        let old = Tb1BootstrapPlan { rounds: PRIVATE_PAID_FAST_LEGACY_ROUNDS, ..fast_plan.clone() };
        let old_params = validate_bootstrap(&salt, &old, &one_seat, paid_profile(&old)).unwrap();
        assert!(old_params.private_paid_qf1_fast() && !old_params.has_private_paid_qf1_fast_court_genesis());
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(old_bundle) = &old_params.palw_consensus_mode else {
            panic!("original fast genesis requires a V2 bundle");
        };
        assert_eq!(
            (old_params.pruning_depth(), old_bundle.state.window_court(), old_bundle.court.max_close_bytes()),
            (1602, 480, 107_288)
        );
        assert_ne!(fast.genesis.hash, old_params.genesis.hash);
        assert_ne!(fast.consensus_params_id(), old_params.consensus_params_id());
        assert_ne!(fast_plan.id(), old.id());
        assert!(private_paid_qf1_fast_plan_params(&salt, &old, &one_seat).is_err());
        assert!(fast.palw_rcore_conservative_classes.is_empty());
        assert!(bundle.state.rcore_conservative_classes().is_empty());
        let ordinary_cost = paid.palw_tir_frame_cost_v1.unwrap();
        let horizon =
            bundle.state.window_challenge_at(fast.palw_tir_public_conviction_v1.unwrap().daa_score()) + bundle.state.window_court();
        let mut expected_cost = ordinary_cost;
        expected_cost.clock.maximum_door_daa = horizon;
        assert!(horizon < ordinary_cost.clock.maximum_door_daa);
        assert_eq!(fast.palw_tir_frame_cost_v1, Some(expected_cost));
        assert_eq!(paid.palw_rcore_conservative_classes, &kaspa_consensus_core::config::params::PALW_T12_RCORE_CONSERVATIVE_CLASSES);

        assert!(private_paid_qf1_plan_params(&salt, &fast_plan, &one_seat).is_err());
        assert!(final_profile.private_fow1_public_final());
        assert!(!short.private_fow1_public_final());
        assert_ne!(short.genesis.hash, final_profile.genesis.hash);
        assert_eq!(final_profile.private_tb1_panel_policy(), Some(one_seat.id()));
        let reconstructed = params_for_ids(&salt, plan.id(), one_seat.id(), Tb1Profile::of_params(&final_profile)).unwrap();
        assert_eq!(reconstructed.consensus_params_id(), final_profile.consensus_params_id());
        std::fs::write(&panel_file, borsh::to_vec(&policy).unwrap()).unwrap();
        assert_eq!(short.private_moe2_registration_from(), Some(1));
        for older in [&native, &p] {
            assert!(older.private_moe2_registration_from().unwrap() > 1);
            assert_ne!(short.genesis.hash, older.genesis.hash);
            assert_ne!(short.consensus_params_id(), older.consensus_params_id());
            assert_eq!(short.genesis.utxo_commitment, older.genesis.utxo_commitment);
            assert_eq!(short.private_tb1_bootstrap_plan(), older.private_tb1_bootstrap_plan());
            assert_eq!(short.private_tb1_panel_policy(), older.private_tb1_panel_policy());
        }
        assert_ne!(native.genesis.hash, p.genesis.hash);
        assert_ne!(native.consensus_params_id(), p.consensus_params_id());
        assert!(p.palw_dns_retirement.is_none());
        assert_eq!(native.palw_dns_retirement.unwrap().activation.daa_score(), 1);
        assert_eq!(native.genesis.utxo_commitment, p.genesis.utxo_commitment);
        assert_eq!(native.private_tb1_bootstrap_plan(), Some(plan.id()));
        assert_eq!(native.private_tb1_panel_policy(), Some(policy.id()));
        assert_eq!(p.private_tb1_bootstrap_plan(), Some(plan.id()));
        assert_eq!(p.private_tb1_panel_policy(), Some(policy.id()));
        #[cfg(not(unix))]
        {
            let err = super::super::enroll_private_tb1_holder(&p, path).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
            assert!(!path.join("custody").exists());
        }
        #[cfg(unix)]
        {
            let enroll = |dir: &Path, seed, storage| {
                use std::os::unix::fs::PermissionsExt;
                std::fs::write(dir.join("plan.borsh"), borsh::to_vec(&plan).unwrap()).unwrap();
                for (name, secret) in [("signing.seed", [seed; 32]), ("storage.key", [storage; 32])] {
                    let file = dir.join(name);
                    std::fs::write(&file, secret).unwrap();
                    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
                }
                std::fs::create_dir(dir.join("outbox")).unwrap();
                super::super::enroll_private_tb1_holder(&p, dir).unwrap();
            };
            enroll(path, 1, 56);
            let other = tempfile::tempdir().unwrap();
            enroll(other.path(), 2, 57);
            use misaka_palw_remote::tb1_exposure::{
                Tb1ExposureJournal,
                vss_link::{BootstrapVssLink, Phase},
            };
            let custody = path.join("custody");
            let domain = palw_network_domain_v2_for(p.net.to_string().as_bytes(), Some(p.genesis.hash));
            let key = generate_key_pair([1; 32]);
            let recipient_key = generate_key_pair([2; 32]);
            assert_eq!(std::fs::read_dir(&custody).unwrap().count(), 4);
            for round in plan.rounds(domain.as_bytes()).unwrap() {
                let dealer = |recipient| BootstrapVssLink::new(&p, &plan, round.purpose, 0, 0, recipient, Phase::Dealer).unwrap();
                let reopen = || Tb1ExposureJournal::resume(&custody, &round.id(), &key.verification_key, 0).unwrap();
                let local = dealer(1).local_dealer_pair(&reopen(), &key, &[56; 32]).unwrap();
                assert_eq!(dealer(2).local_dealer_pair(&reopen(), &key, &[56; 32]).unwrap(), local);
                assert!(dealer(1).local_dealer_pair(&reopen(), &key, &[57; 32]).is_err());
                use std::{os::unix::net::UnixStream, time::Duration};
                let (mut sender, mut receiver) = UnixStream::pair().unwrap();
                for socket in [&sender, &receiver] {
                    socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                    socket.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
                }
                let peer_dir = other.path().join("custody");
                let peer_journal = || Tb1ExposureJournal::resume(&peer_dir, &round.id(), &recipient_key.verification_key, 1).unwrap();
                let link = dealer(1);
                let received = std::thread::scope(|s| {
                    let send = s.spawn(|| link.send_stored_dealer_pair(&mut sender, &mut reopen(), &key, &[56; 32]));
                    let received = link.receive_dealer_pair(&mut receiver, &mut peer_journal(), &recipient_key, &[57; 32]).unwrap();
                    send.join().unwrap().unwrap();
                    received
                });
                assert_eq!(link.reopen_dealer_pair(&peer_journal(), &recipient_key, &[57; 32]).unwrap(), received);
            }
            assert_eq!(super::super::enroll_private_tb1_holder(&p, path).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
            // Re-enrollment after a lost polynomial must never give an existing
            // round a second dealer secret. The surviving round is still readable.
            let polynomial = std::fs::read_dir(&custody)
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| p.extension().is_some_and(|e| e == "tb1-polynomial"))
                .unwrap();
            std::fs::remove_file(&polynomial).unwrap();
            assert_eq!(super::super::enroll_private_tb1_holder(&p, path).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
            let mut missing = 0;
            for round in plan.rounds(domain.as_bytes()).unwrap() {
                let link = BootstrapVssLink::new(&p, &plan, round.purpose, 0, 0, 1, Phase::Dealer).unwrap();
                let journal = Tb1ExposureJournal::resume(&custody, &round.id(), &key.verification_key, 0).unwrap();
                if let Err(error) = link.local_dealer_pair(&journal, &key, &[56; 32]) {
                    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
                    missing += 1;
                }
            }
            assert_eq!(missing, 1);
            assert!(!polynomial.exists());
        }
        policy.max_originals = 2;
        std::fs::write(&panel_file, borsh::to_vec(&policy).unwrap()).unwrap();
        assert_ne!(private_tb1_params(&salt, path).unwrap().genesis.hash, p.genesis.hash);
        policy.material_provider = plan.holder_keys[0];
        std::fs::write(&panel_file, borsh::to_vec(&policy).unwrap()).unwrap();
        assert!(private_tb1_params(&salt, path).err().unwrap().contains("overlapping"));
    }
}
