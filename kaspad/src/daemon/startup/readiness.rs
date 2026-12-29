//! Local facts only. No stage grants an assignment, a spend or permission to sign.
//! A branch observation must come from one current consensus session.
use super::*;
use kaspa_consensus_core::network::NetworkId;
use kaspa_hashes::{Hash, Hash64};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Stage {
    Release,
    Genesis,
    Models,
    Enrollment,
    Duties,
    Handover,
    Resources,
    Job,
    G14,
    Court,
    Gc2,
    Minimal,
    Reward,
    Exec,
    Market,
    FalconRegister,
    FalconSpend,
    NonRewardQf1,
    Mwa1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Status {
    Configured,
    AwaitingSelection,
    AwaitingActivation,
    IsolatedOnly,
    NotApplicable,
    NotAdopted,
    Missing,
    Invalid,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Check {
    pub stage: Stage,
    pub contract: &'static str,
    pub version: Option<u16>,
    pub from_daa: Option<u64>,
    pub required: bool,
    pub status: Status,
    pub reason: &'static str,
    pub resume: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selected {
    pub genesis: Hash64,
    pub block: Hash64,
    pub daa: u64,
    pub params: Hash,
    pub schedule: Hash,
    pub importing: bool,
}

#[derive(Debug)]
pub struct Report {
    pub network: NetworkId,
    pub genesis: Hash64,
    pub params: Hash,
    pub schedule: Hash,
    pub isolated: bool,
    pub falcon_generation: Option<u64>,
    pub falcon_suite: Option<u32>,
    pub point: Option<Selected>,
    pub effective: Option<mainnet_activation::HistoryEntry>,
    pub checks: Vec<Check>,
}

impl Report {
    pub fn require_requested(&self) -> Result<(), String> {
        let failures = self
            .checks
            .iter()
            .filter(|c| c.required && matches!(c.status, Status::Missing | Status::Invalid))
            .map(|c| format!("{:?} ({}) {}. {}", c.stage, c.contract, c.reason, c.resume))
            .collect::<Vec<_>>();
        if failures.is_empty() { Ok(()) } else { Err(failures.join(" / ")) }
    }

    fn add(
        &mut self,
        stage: Stage,
        contract: &'static str,
        version: Option<u16>,
        from: Option<u64>,
        required: bool,
        status: Status,
        reason: &'static str,
        resume: &'static str,
    ) {
        self.checks.push(Check { stage, contract, version, from_daa: from, required, status, reason, resume });
    }

    fn scheduled(
        &mut self,
        stage: Stage,
        contract: &'static str,
        version: Option<u16>,
        from: Option<u64>,
        required: bool,
        resume: &'static str,
    ) {
        let cut = from.filter(|&at| at != u64::MAX);
        let (status, reason) = match (cut, self.effective, self.point) {
            (None, _, _) if required => (Status::Missing, "no usable activation in this release"),
            (None, _, _) => (Status::NotApplicable, "no activation in this release"),
            (Some(at), Some(_), Some(point)) if point.daa < at => (Status::AwaitingActivation, "selected DAA precedes the cut"),
            (Some(_), None, _) => (Status::AwaitingSelection, "no stable selected contract"),
            _ => (Status::AwaitingSelection, "boundary reached, live eligibility still required"),
        };
        self.add(stage, contract, version, cut, required, status, reason, resume);
    }
}

// The annex and market can be installed after the payload fence. Reuse the
// producer's predicate at the last prerequisite, never probe a fictional tip.
fn exec_cut(p: &Params) -> Option<u64> {
    let mut at = p.palw_exec_payload_v2_fence()?.daa_score().max(p.palw_winner_schedule_policy()?.activation_daa);
    if p.palw_tx_profile.is_some() || p.isolated_gc2_profile().is_some() || p.mainnet_paid_tb1_profile().is_some() {
        at = at.max(p.palw_tx_profile?.activation_daa).max(p.isolated_gc2_profile()?.exec_annex_activation_daa()?);
    }
    (at != u64::MAX && p.realtime_exec_active_at(at)).then_some(at)
}

// A release flag, the current activation and an individual reservation
// are three separate facts. A transitional import supplies no selected DAA.
fn role_control(setting: Option<(bool, u64)>, selected: Option<u64>, active: impl FnOnce(u64) -> bool) -> (Status, &'static str) {
    match (setting, selected) {
        (None, _) => (Status::NotApplicable, "no generation contract in this release"),
        (Some((false, _)), _) => (Status::Missing, "not selected by this generation"),
        (Some((true, u64::MAX)), _) => (Status::NotApplicable, "no usable activation in this release"),
        (Some((true, _)), None) => (Status::AwaitingSelection, "configured, no stable selected contract"),
        (Some((true, at)), Some(daa)) if daa < at => (Status::AwaitingActivation, "selected DAA precedes the generation cut"),
        (Some((true, _)), Some(daa)) => {
            if active(daa) {
                (Status::Configured, "enabled at selected DAA, candidate not checked")
            } else {
                (Status::AwaitingActivation, "generation prerequisites inactive at selected DAA")
            }
        }
    }
}

fn selected_contract(
    p: &Params,
    rows: &[mainnet_activation::HistoryEntry],
    point: Option<Selected>,
) -> Result<Option<mainnet_activation::HistoryEntry>, String> {
    let Some(s) = point else { return Ok(None) };
    if s.genesis != p.genesis.hash {
        return Err("selected Genesis differs from this release".into());
    }
    if s.importing {
        return Ok(None);
    }
    let row = mainnet_activation::contract_at(rows, s.daa)?;
    if s.block == Hash64::default() || (row.1, row.2) != (s.params, s.schedule) {
        return Err("selected writer or schedule differs from the activation history".into());
    }
    Ok(Some(row))
}

/// Recompute from the resolved Params and a fresh selection, never from a previous report.
pub fn evaluate(args: &Args, config: &Config, point: Option<Selected>) -> Result<Report, String> {
    use Stage::*;
    use Status::*;
    let p = &config.params;
    args.check_release_inputs(p)?;
    #[cfg(feature = "devnet-prealloc")]
    let preallocated = !config.initial_utxo_set.is_empty();
    #[cfg(not(feature = "devnet-prealloc"))]
    let preallocated = false;
    #[cfg(feature = "devnet-prealloc")]
    let history =
        if preallocated { mainnet_activation::checked_preallocated_history(config)? } else { mainnet_activation::network_history(p)? };
    #[cfg(not(feature = "devnet-prealloc"))]
    let history = mainnet_activation::network_history(p)?;
    let effective = selected_contract(p, &history, point)?;
    let isolated = preallocated
        || p.is_paid_devnet()
        || p.has_t12_drill_genesis_v1()
        || p.has_isolated_g14_genesis_v1()
        || p.has_isolated_native_calibration_v34()
        || p.isolated_gc2_profile().is_some_and(|v| v.public_activation_id().is_none());
    let pq = p.evm_pq_launch;
    let falcon = pq.and_then(|v| v.falcon);
    let mut r = Report {
        network: p.net,
        genesis: p.genesis.hash,
        params: p.consensus_params_id(),
        schedule: p.consensus_schedule_id(),
        falcon_generation: falcon.map(|f| f.generation),
        falcon_suite: falcon.map(|f| f.suite),
        point,
        effective,
        checks: Vec::new(),
        isolated,
    };
    let paid = paid_requested(args);
    let v2 = matches!(p.palw_consensus_mode, PalwConsensusMode::ConsensusV2(_));
    let funded = !preallocated && v2 && (!p.uses_genesis_contract() || p.mainnet_paid_tb1_profile().is_some());
    r.add(
        Release,
        "release",
        None,
        Some(0),
        true,
        if isolated { IsolatedOnly } else { Configured },
        "Genesis and writer history checked",
        "Recheck on every startup and database replacement",
    );
    r.add(
        Genesis,
        "PALW",
        v2.then_some(2),
        Some(0),
        paid,
        if funded {
            AwaitingSelection
        } else if paid {
            Missing
        } else {
            NotApplicable
        },
        if funded { "bond ownership and spendability require the selected ledger" } else { "no funded Genesis for paid duties" },
        "Use a reviewed funded Genesis and verify collateral or the unseated BASE route",
    );
    let models = p.autonomous_genesis_models().is_some();
    let inputs = args.palw_class_artifact.iter().all(|name| !name.trim().is_empty() && Path::new(name).is_file());
    let model_status = if p.validate_startup_registry().is_err() {
        Invalid
    } else if !inputs {
        Missing
    } else if funded {
        AwaitingSelection
    } else {
        NotApplicable
    };
    r.add(
        Models,
        "registry / artifact / TIR",
        None,
        models.then_some(0),
        models || args.palw_produce || args.palw_register_class.is_some(),
        model_status,
        match model_status {
            Invalid => "invalid Genesis registry or TIR openings",
            Missing => "declared artifact is not accessible",
            _ => "selected model admission, installation and execution capacity require live checks",
        },
        "Supply the matching artifact and TIR openings, then recheck model admission",
    );
    let mad = p.palw_mad2_first;
    r.scheduled(
        Enrollment,
        "MAD2 first roster",
        mad.map(|m| m.version),
        mad.map(|m| m.activation_daa),
        false,
        "Check the original roster, capacity anchor and approval threshold",
    );
    if let Some(g) = p.palw_tb1_generation {
        r.scheduled(
            Handover,
            "TB1 generation",
            None,
            Some(g.activation_daa),
            false,
            "Verify the actual receipt, ROLE controls and original restart windows",
        );
        for (present, name) in [
            (g.receipt_calendar, "receipt calendar"),
            (g.restart.is_some(), "restart windows"),
            (g.shared_job_capacity, "shared Job capacity"),
        ] {
            if !present {
                r.add(
                    Handover,
                    name,
                    None,
                    None,
                    false,
                    Missing,
                    "not selected by this generation",
                    "Keep the accepted terms until a reviewed successor is installed",
                );
            }
        }
    } else {
        r.scheduled(Handover, "TB1 generation", None, None, false, "Supply an approved generation contract");
    }
    {
        use kaspa_consensus_core::palw_tb1::common_role::{funded as role_funding, handover::generation::key_intake};
        let rules = p.palw_tb1_generation;
        let selected = r.effective.and(r.point).map(|point| point.daa);
        let mut control = |name, enabled: bool, active: fn(&Params, u64) -> bool| {
            let (status, reason) = role_control(rules.map(|g| (enabled, g.activation_daa)), selected, |daa| active(p, daa));
            r.add(
                Handover,
                name,
                None,
                rules.filter(|_| enabled).map(|g| g.activation_daa).filter(|&at| at != u64::MAX),
                false,
                status,
                reason,
                "Recheck the selected election, original deadline and local JOIN and KEY fee reservations",
            );
        };
        control("ROLE candidate intent", rules.is_some_and(|g| g.candidate_intent), |p, daa| {
            p.palw_tb1_generation.is_some_and(|g| g.candidate_intent && daa >= g.activation_daa)
        });
        control("funded ROLE controls", rules.is_some_and(|g| g.bounded_role_controls), role_funding::active);
        control("protected KEY intake", rules.is_some_and(|g| g.protected_key_intake), key_intake::enabled);
    }
    let duty = if funded && paid { crate::palw_duties::palw_duty_preflight_v1(args, p) } else { Ok(()) };
    r.add(
        Duties,
        "TB1 / PANEL",
        None,
        p.palw_tb1_common_roles_cut(),
        paid,
        if duty.is_err() {
            Missing
        } else if paid {
            AwaitingSelection
        } else {
            NotApplicable
        },
        duty.err().unwrap_or("assignments and original deadlines follow the selected roster"),
        "Recheck the declared role, custody plan and selected funding",
    );
    let identity = args.palw_produce
        || args.palw_exec_realtime
        || args.palw_register_bond
        || args.palw_register_class.is_some()
        || args.palw_producer_bond.is_some();
    if identity && args.palw_producer_key.as_deref().is_none_or(|key| key.trim().is_empty()) {
        r.add(
            Duties,
            "producer identity",
            None,
            None,
            true,
            Missing,
            "missing --palw-producer-key",
            "Supply a signing identity matching the selected collateral",
        );
    }
    if let PalwConsensusMode::ConsensusV2(bundle) = &p.palw_consensus_mode
        && (args.palw_produce || args.palw_exec_realtime)
        && args.palw_producer_bond.is_none()
        && !kaspa_consensus_core::config::params::palw_genesis_objects_have_no_bond_v1(&bundle.genesis_objects)
    {
        r.add(
            Genesis,
            "bond",
            None,
            None,
            true,
            Missing,
            "missing --palw-producer-bond",
            "Supply the registered bond for this signing identity",
        );
    }
    let metered = args.palw_native_logical_admission_v1 || args.palw_native_resource_admission_v1;
    let empty = metered && (args.palw_native_memory_budget.unwrap_or(0) == 0 || args.palw_native_database_budget.unwrap_or(0) == 0);
    r.add(
        Resources,
        "native reservations",
        None,
        None,
        args.palw_produce || args.palw_exec_realtime,
        if empty {
            Missing
        } else if paid {
            AwaitingSelection
        } else {
            NotApplicable
        },
        if empty {
            "native memory or database budget is zero"
        } else {
            "physical capacity and concurrent reservations are live inputs"
        },
        "Check memory, database, Mass and verification reservations before intake",
    );
    let fast = p.palw_fast_final600.map(|v| v.activation_daa).filter(|at| *at != u64::MAX && p.palw_fast_final600_at(*at).is_some());
    // An upcoming FastFinal upgrade does not move the original Ticket or
    // Panel cut. Report each independently so a prior receipt stays readable.
    let ticket = p.palw_full_protocol_v1_fence().map(|v| v.daa_score()).or_else(|| p.palw_paid_registration_target(0).map(|_| 0));
    let qualified = p.palw_ticket_qualified_panel_v1.map(|v| v.daa_score()).filter(|at| *at != u64::MAX);
    r.scheduled(Job, "paid Ticket", None, ticket, false, "Check the selected Ticket, allocation, target and fees");
    r.scheduled(
        Job,
        "FastFinal600",
        None,
        fast,
        args.palw_moe3_source_only,
        "Check the original clock, intake capacity and selected Job",
    );
    r.scheduled(
        Job,
        "common admission",
        None,
        p.palw_common_admission_v1_fence().map(|v| v.daa_score()).or_else(|| p.palw_common_admission_active_at(0).then_some(0)),
        false,
        "Check work identity, committed resources and existing reservations",
    );
    if args.palw_moe3_source_only && (!args.palw_produce || fast.is_none()) {
        r.add(
            Job,
            "MOE3 source",
            None,
            fast,
            true,
            Missing,
            "source production needs --palw-produce and FastFinal600",
            "Supply the approved schedule and producer inputs",
        );
    }
    let court = p.palw_public_court;
    r.scheduled(
        G14,
        "G14 route",
        Some(1),
        p.palw_g14_route_required_v1
            .map(|v| v.daa_score())
            .filter(|at| *at != u64::MAX && p.palw_g14_route_required_v1_active_at(*at)),
        false,
        "Check the accepted Claim contract, independent seat, materials and original deadlines",
    );
    r.scheduled(
        G14,
        "Ticket-qualified PANEL",
        None,
        qualified,
        false,
        "Check the registration block, materials, seat and accepted verification contract",
    );
    r.scheduled(
        Court,
        "public Court",
        court.map(|c| c.version),
        court.map(|c| c.activation_daa),
        false,
        "Check PANEL policy, public evidence, capacity and funding",
    );
    r.scheduled(
        Court,
        "winner clock",
        None,
        p.palw_winner_court_clock.map(|c| c.from_daa),
        false,
        "Retain the filing clock and deadlines of the original registration",
    );
    r.scheduled(
        Court,
        "staged public Court",
        Some(1),
        p.palw_staged_public_court_v1_fence().map(|f| f.daa_score()),
        false,
        "Check the accepted filing contract",
    );
    let gc = p.isolated_gc2_profile();
    let minimal = gc.and_then(|g| {
        g.public_minimal_activation()
            .map(|m| (m.activation_daa, m.version))
            .or_else(|| g.minimal_activation().map(|m| (m.activation_daa, m.version)))
    });
    let annex = args.palw_exec_realtime && (p.palw_tx_profile.is_some() || p.palw_public_gc2.is_some());
    r.scheduled(
        Gc2,
        "GC2 / P2",
        gc.map(|g| g.public_activation().map_or(g.manifest().version, |v| v.version)),
        gc.map(|g| g.manifest().activation_daa),
        annex,
        "Verify predecessor inventory, publication and independent rounds",
    );
    r.scheduled(
        Minimal,
        "Minimal GC2",
        minimal.map(|m| m.1),
        minimal.map(|m| m.0),
        annex && p.palw_public_gc2.is_some(),
        "Verify the pinned Minimal profile and selected publication",
    );
    r.scheduled(
        Reward,
        "deferred award",
        None,
        p.palw_deferred_award_fence().map(|v| v.daa_score()),
        false,
        "Check natural award and the selected settlement frontier",
    );
    r.scheduled(
        Reward,
        "GC2 maturity",
        None,
        gc.and_then(|v| v.manifest().maturity.map(|m| m.from_daa)),
        false,
        "Check original maturity, outstanding liability and settlement UTXO",
    );
    r.scheduled(
        Reward,
        "liability horizon",
        Some(1),
        p.palw_reward_liability_horizon_v1
            .map(|f| f.daa_score())
            .filter(|at| *at != u64::MAX && p.palw_reward_liability_horizon_v1_active_at(*at)),
        false,
        "Reopen the original liability and dispute window",
    );
    r.scheduled(
        Exec,
        "EXEC",
        Some(2),
        exec_cut(p),
        args.palw_exec_realtime,
        "Supply the payload fence, approved schedule and applicable TX and GC2 annex, then check the selected permit",
    );
    r.scheduled(
        Market,
        "TX / MOE3 / POSITION",
        None,
        p.palw_tx_profile.map(|v| v.activation_daa),
        annex,
        "Verify the approved market, position balance and selected settlement frontier",
    );
    if pq.is_some_and(|v| v.validate_pins().is_err()) || falcon.is_some_and(|f| f.genesis != p.genesis.hash) {
        r.add(
            FalconRegister,
            "Falcon",
            None,
            None,
            true,
            Invalid,
            "invalid Falcon pins",
            "Supply the approved Genesis-bound schedule",
        );
    }
    r.scheduled(
        FalconRegister,
        "Falcon registration",
        None,
        falcon.map(|f| f.register_from),
        false,
        "Check the native generation, suite and registration state",
    );
    r.scheduled(
        FalconSpend,
        "Falcon spend",
        None,
        falcon.map(|f| f.spend_from),
        false,
        "Recheck registration, authority, nonce and spend policy at the selected block",
    );
    r.add(NonRewardQf1, "non-reward QF1", None, None, false, NotApplicable, "REVIEW_HOLD", "Separate approval required");
    r.add(Mwa1, "MWA1", None, None, false, NotAdopted, "proposal only", "No adopted activation");
    Ok(r)
}

mod offline;
pub use offline::check_release;

#[cfg(test)]
mod tests {
    use super::*;
    use Stage::*;
    use Status::*;

    fn profiles() -> [Args; 3] {
        let mut dev = Args::default();
        dev.devnet = true;
        let mut test = Args::default();
        test.testnet = true;
        test.testnet_suffix = 10;
        [dev, test, Args::default()]
    }

    fn point(p: &Params, daa: u64, block: u8) -> Selected {
        let (params, schedule) = p.consensus_ids_at_role_cut(daa);
        Selected { genesis: p.genesis.hash, block: Hash64::from_bytes([block; 64]), daa, params, schedule, importing: false }
    }

    #[test]
    fn role_controls_require_an_effective_contract_and_the_live_prerequisites() {
        let on = Some((true, 40));
        for (setting, daa, expected) in [
            (None, Some(60), NotApplicable),
            (Some((false, 40)), Some(60), Missing),
            (Some((true, u64::MAX)), Some(60), NotApplicable),
            (on, None, AwaitingSelection),
            (on, Some(39), AwaitingActivation),
        ] {
            assert_eq!(role_control(setting, daa, |_| panic!("no stable effective contract")).0, expected);
        }
        assert_eq!(role_control(on, Some(40), |_| false).0, AwaitingActivation);
        assert_eq!(role_control(on, Some(40), |daa| daa == 40).0, Configured);
    }

    #[test]
    fn three_releases_agree_on_idle_startup_and_refuse_unconfigured_exec() {
        let app = tempfile::tempdir().unwrap();
        for mut args in profiles() {
            let cfg = Config::new(resolve(&args, None).unwrap());
            let report = evaluate(&args, &cfg, None).unwrap();
            report.require_requested().unwrap();
            assert!(report.effective.is_none());
            for name in ["ROLE candidate intent", "funded ROLE controls", "protected KEY intake"] {
                let mut rows = report.checks.iter().filter(|c| c.stage == Handover && c.contract == name);
                let check = rows.next().unwrap();
                assert!(!check.required && check.status != Configured && rows.next().is_none());
            }
            assert_eq!(report.genesis, cfg.params.genesis.hash);
            assert_eq!(report.schedule, cfg.params.consensus_schedule_id());
            for stage in [
                Release,
                Genesis,
                Models,
                Duties,
                Resources,
                Job,
                G14,
                Court,
                Gc2,
                Minimal,
                Reward,
                Exec,
                Market,
                FalconRegister,
                FalconSpend,
            ] {
                assert!(report.checks.iter().any(|c| c.stage == stage));
            }
            assert!(report.checks.iter().any(|c| c.stage == Mwa1 && c.status == NotAdopted));
            assert!(report.checks.iter().any(|c| c.stage == NonRewardQf1 && c.reason == "REVIEW_HOLD"));
            assert!(!inspect(&args, &cfg, app.path(), None).unwrap().realtime_exec);
            args.palw_exec_realtime = true;
            let rejected = evaluate(&args, &cfg, None).unwrap();
            assert!(rejected.checks.iter().any(|c| c.stage == Exec && c.required && c.status == Missing));
            assert!(inspect(&args, &cfg, app.path(), None).is_err());
        }
    }

    #[test]
    fn enrollment_and_normal_preflight_use_the_same_release_before_custody() {
        let app = tempfile::tempdir().unwrap();
        for mut args in profiles() {
            let cfg = Config::new(resolve(&args, None).unwrap());
            for enrollment in [false, true] {
                assert!(!prepare(&args, &cfg, app.path(), enrollment).unwrap().base_recovery_only);
            }
            args.palw_tb1_enroll_dir = Some(app.path().join("missing-plan").display().to_string());
            let first = prepare(&args, &cfg, app.path(), true).unwrap_err();
            let restart = prepare(&args, &cfg, app.path(), false).unwrap_err();
            assert_eq!(first, restart);
            assert!(first.contains("funded Genesis") || first.contains("bootstrap plan"));
            assert!(fs::read_dir(app.path()).unwrap().next().is_none());
        }
    }

    #[test]
    fn a_foreign_effective_config_is_not_a_local_preflight() {
        let profiles = profiles();
        for (index, args) in profiles.iter().enumerate() {
            let cfg = Config::new(resolve(args, None).unwrap());
            let other = &profiles[(index + 1) % profiles.len()];
            assert!(evaluate(other, &cfg, None).is_err());
            assert!(resolve(other, Some(&cfg)).is_err());
        }
    }

    #[test]
    fn public_profiles_refuse_drill_inputs_before_any_release_or_key_access() {
        for testnet in [false, true] {
            let mut args = Args::default();
            args.testnet = testnet;
            args.testnet_suffix = 13;
            assert!(!super::super::has_drill_settings(&args));
            args.palw_improve_evaluate = true;
            assert!(resolve(&args, None).err().unwrap().contains("drill"));
            args.palw_improve_evaluate = false;
            args.palw_shard_licensing_devnet_daa = Some(3);
            assert!(resolve(&args, None).err().unwrap().contains("drill"));
            args.palw_shard_licensing_devnet_daa = None;
            args.palw_drill_challenge_all = true;
            assert!(resolve(&args, None).err().unwrap().contains("drill"));
            args.palw_drill_challenge_all = false;
            args.palw_drill_fence_at = Some(0);
            assert!(resolve(&args, None).err().unwrap().contains("drill"));
        }
    }

    #[test]
    fn retired_producer_inputs_are_rejected_before_setters_or_worker_readiness() {
        let legacy: [fn(&mut Args); 14] = [
            |a| a.palw_shard_licensing_devnet_daa = Some(0),
            |a| a.palw_verification_v2_devnet_daa = Some(1),
            |a| a.palw_verification_s2_devnet_daa = Some(2),
            |a| a.palw_verification_s3_devnet_daa = Some(3),
            |a| a.palw_vertex_full_refs = true,
            |a| a.palw_improve_evaluate = true,
            |a| a.palw_tir_shard_declare = Some(String::new()),
            |a| a.palw_drill_vertex_at = Some(1),
            |a| a.palw_drill_vertex_equivocate_at = Some(1),
            |a| a.palw_drill_improve_at = Some(1),
            |a| a.palw_drill_tir_shard_at = Some(1),
            |a| a.palw_drill_audit_mesh_at = Some(1),
            |a| a.palw_drill_capped_at = Some(1),
            |a| a.palw_drill_tamper_eval = Some(String::new()),
        ];
        let p = resolve(&Args::default(), None).unwrap();
        let mut config = Config::new(p.clone());
        let before = (config.utxoindex, p.consensus_params_id(), p.consensus_schedule_id());
        for enable in legacy {
            let mut args = Args::default();
            args.utxoindex = !before.0;
            enable(&mut args);
            assert!(resolve(&args, None).is_err());
            assert!(runtime_config(&args, p.clone()).is_err());
            assert!(evaluate(&args, &config, None).is_err());
            assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| args.apply_to_config(&mut config))).is_err());
            assert_eq!((config.utxoindex, config.params.consensus_params_id(), config.params.consensus_schedule_id()), before);
            args.testnet = true;
            args.testnet_suffix = 13;
            assert!(resolve(&args, None).err().unwrap().contains("drill"));
        }
    }

    #[test]
    fn a_private_build_cannot_redirect_setters_to_a_public_or_paid_genesis() {
        let mut dev = Args::default();
        dev.devnet = true;
        let public = Args::default();
        let local = resolve(&dev, None).unwrap();
        let shipped = resolve(&public, None).unwrap();
        assert!(dev.check_release_inputs(&shipped).is_err());
        assert!(public.check_release_inputs(&local).is_err());
        dev.palw_improve_evaluate = true;
        assert_eq!(dev.check_release_inputs(&local).is_ok(), cfg!(feature = "private-integration-config"));
        #[cfg(feature = "private-integration-config")]
        {
            dev.paid_devnet_manifest_selected = true;
            let mut paid = local;
            paid.net = dev.network();
            assert!(dev.check_release_inputs(&paid).is_err());
        }
    }

    #[test]
    fn direct_preflight_rejects_a_late_license_without_rewriting_the_shared_genesis_term() {
        use kaspa_consensus_core::config::params::ForkActivation;
        let args = Args::default();
        let mut cfg = Config::new(resolve(&args, None).unwrap());
        let at = ForkActivation::always();
        cfg.params.palw_verification_v2 = Some(at);
        args.check_release_inputs(&cfg.params).unwrap();
        cfg.params.palw_verification_s2 = Some(at);
        assert!(evaluate(&args, &cfg, None).unwrap_err().contains("retired"));
        cfg.params.palw_verification_s2 = None;
        cfg.params.palw_verification_v2 = Some(ForkActivation::new(17));
        assert!(evaluate(&args, &cfg, None).unwrap_err().contains("retired"));
        let mut historical = args;
        historical.testnet = true;
        historical.testnet_suffix = 12;
        let old = resolve(&historical, None).unwrap();
        historical.check_release_inputs(&old).unwrap();
    }

    #[test]
    fn direct_panel_launch_needs_an_installed_fixture_and_preserves_history_only_inputs() {
        use crate::args::check_panel_producers;
        let mut args = Args::default();
        let public = resolve(&args, None).unwrap();
        assert!(check_panel_producers(&public, false).is_ok());
        assert!(check_panel_producers(&public, true).is_err());
        args.testnet = true;
        args.testnet_suffix = 12;
        let old = resolve(&args, None).unwrap();
        assert!(check_panel_producers(&old, false).is_ok());
        assert!(check_panel_producers(&old, true).is_err());
        args.palw_drill_genesis_salt = Some("01".repeat(32));
        args.palw_vertex_full_refs = true;
        assert_eq!(args.check_install_inputs(&old).is_ok(), cfg!(feature = "private-integration-config"));
        assert!(args.check_release_inputs(&old).is_err());
    }

    #[test]
    fn t13_cannot_fall_back_to_t12_or_a_private_override() {
        let mut args = Args::default();
        args.testnet = true;
        args.testnet_suffix = 13;
        match resolve(&args, None) {
            Ok(p) => {
                assert_eq!(p.net, kaspa_consensus_core::config::params::t13::NETWORK);
                assert!(p.uses_genesis_contract());
                assert_eq!(p.genesis.hash, enrollment_params(&args).unwrap().genesis.hash);
            }
            Err(e) => {
                assert!(e.contains("independent Genesis"));
                assert!(enrollment_params(&args).is_err());
                assert!(configured(&args, None).is_err());
            }
        }
        args.testnet_suffix = 12;
        let prior = Config::new(resolve(&args, None).unwrap());
        args.testnet_suffix = 13;
        assert!(resolve(&args, Some(&prior)).is_err());
        args.devnet = true;
        assert!(resolve(&args, None).is_err());
    }

    #[test]
    fn same_daa_reorg_and_interrupted_import_do_not_reuse_a_selection() {
        for args in profiles() {
            let cfg = Config::new(resolve(&args, None).unwrap());
            let p = &cfg.params;
            let first = point(p, 18, 1);
            let next = point(p, 18, 2);
            let old = evaluate(&args, &cfg, Some(first)).unwrap();
            assert!(old.effective.is_some());
            let interrupted = evaluate(&args, &cfg, Some(Selected { importing: true, ..next })).unwrap();
            assert!(interrupted.effective.is_none());
            let resumed = evaluate(&args, &cfg, Some(next)).unwrap();
            assert_ne!(old.point, resumed.point);
            assert_eq!(old.effective, resumed.effective);
            for bad in [
                Selected { genesis: Hash64::default(), ..next },
                Selected { params: Hash::default(), ..next },
                Selected { schedule: Hash::default(), ..next },
                Selected { block: Hash64::default(), ..next },
            ] {
                assert!(evaluate(&args, &cfg, Some(bad)).is_err());
            }
        }
    }

    #[test]
    fn three_networks_keep_independent_registration_and_spend_boundaries() {
        for args in profiles() {
            let cfg = Config::new(resolve(&args, None).unwrap());
            for (daa, register, spend) in [
                (2, AwaitingActivation, AwaitingActivation),
                (3, AwaitingSelection, AwaitingActivation),
                (8, AwaitingSelection, AwaitingSelection),
                (99, AwaitingSelection, AwaitingSelection),
                (1, AwaitingActivation, AwaitingActivation),
            ] {
                let mut r = evaluate(&args, &cfg, Some(point(&cfg.params, daa, 7))).unwrap();
                for (stage, cut, want) in [(FalconRegister, 3, register), (FalconSpend, 8, spend), (Exec, u64::MAX, Missing)] {
                    r.scheduled(stage, "fixture", None, Some(cut), true, "wait for selection");
                    assert_eq!(r.checks.last().unwrap().status, want);
                }
            }
        }
    }

    #[test]
    fn incomplete_producer_configuration_reports_shortfalls_without_exposing_paths() {
        let dir = tempfile::tempdir().unwrap();
        let mut args = Args::default();
        args.devnet = true;
        let cfg = Config::new(resolve(&args, None).unwrap());
        args.palw_native_resource_admission_v1 = true;
        args.palw_native_memory_budget = Some(0);
        args.palw_native_database_budget = None;
        evaluate(&args, &cfg, None).unwrap().require_requested().unwrap();
        args.palw_produce = true;
        args.palw_moe3_source_only = true;
        args.palw_class_artifact.push(dir.path().join("private-artifact").display().to_string());
        let report = evaluate(&args, &cfg, None).unwrap();
        for stage in [Resources, Models, Duties, Job] {
            assert!(report.checks.iter().any(|c| c.stage == stage && c.required && c.status == Missing));
        }
        assert!(!format!("{report:?}").contains("private-artifact"));
        assert!(!report.require_requested().unwrap_err().contains("private-artifact"));
        assert!(inspect(&args, &cfg, dir.path(), None).is_err());
    }

    #[test]
    fn invalid_address_and_placeholder_are_refused_before_reading_producer_seed() {
        let mut args = Args::default();
        args.devnet = true;
        let cfg = Config::new(resolve(&args, None).unwrap());
        let dir = tempfile::tempdir().unwrap();
        args.palw_producer_key = Some(dir.path().join("absent-seed").display().to_string());
        args.palw_producer_pay_address = Some("invalid".into());
        assert!(check_identity(&args, &cfg, dir.path()).unwrap_err().contains("pay address"));
        let op = kaspa_consensus_core::config::params::palw_base_coinbase_recovery_bond_outpoint_v1();
        args.palw_fee_outpoint = Some(format!("{}:{}", op.transaction_id, op.index));
        assert!(check_identity(&args, &cfg, dir.path()).unwrap_err().contains("placeholder"));
    }
}
