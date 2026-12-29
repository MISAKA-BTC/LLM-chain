//! Offline private v6, v7 and v8 preparation. No DB, RPC, signing or activation.
//! The native node still validates the complete policy against the paid
//! genesis, GC2 predecessor and actual selected adoption parent.
use kaspa_consensus_core::{
    Hash64,
    config::gc2_input::{read_pinned_bytes, sha256_reader},
    palw_gc2::minimal_activation_v1::{MAX_BYTES, T13_MARKET_1_VERSION, VERSION, WALLET_POSITION_VERSION, load_isolated_policy},
    palw_state_v2::moe3_order::{batch::Profile, provisional::MarketLimitsV1},
    palw_tx_profile::TxProfile,
};
use serde_json::{Value, json};
use std::path::Path;

fn review(p: Profile, limits: Option<MarketLimitsV1>) -> Result<Value, String> {
    if p.listing.is_none() || !p.valid() {
        return Err("invalid v6 market, time, order, price, lot, MDC or native resource bound".into());
    }
    let budget = |n| p.budget(n).ok_or("native market budget unavailable");
    let (fixed, one, all) = (budget(0)?, budget(1)?, budget(p.max_orders.into())?);
    let peak = p.simultaneous_peak(all.orders).ok_or("simultaneous market peak unavailable")?;
    let mut report = json!({
        "scope":"isolated-v6-market-only","activationDaa":p.activation_daa,
        "publicDeployment":false,"predecessorChecked":false,"rollingMdc":p.mdc.is_some(),
        "fixed":fixed,"atCapacity":all,"simultaneousPeak":peak,
    });
    // Same axes as Profile::fits. The native verdict below is authoritative.
    let axes = [
        ("max_orders", all.orders, limits.map(|l| l.max_orders)),
        ("max_ram_bytes", all.workspace_with_counters().ok_or("market workspace overflow")?, limits.map(|l| l.max_ram_bytes)),
        ("max_delta_bytes", all.delta_bytes, limits.map(|l| l.max_delta_bytes)),
        ("max_changed_keys", all.changed_keys, limits.map(|l| l.max_changed_keys)),
        ("max_replay_ops", all.replay_ops().ok_or("market replay charge overflow")?, limits.map(|l| l.max_replay_ops)),
        ("reserve_bytes_per_order", one.delta_bytes - fixed.delta_bytes, limits.map(|l| l.reserve_bytes_per_order)),
        ("reserve_keys_per_order", one.changed_keys - fixed.changed_keys, limits.map(|l| l.reserve_keys_per_order)),
    ];
    let mut enough = true;
    for (name, required, available) in axes {
        let short = available.map(|n| required.saturating_sub(n));
        enough &= short == Some(0);
        report["axes"][name] = json!({"required":required,"available":available,"short":short});
    }
    if let Some(l) = limits {
        let fits = p.fits(l);
        if fits != (l.valid() && enough) {
            return Err("capacity diagnostic differs from native admission".into());
        }
        report["limitsValid"] = json!(l.valid());
        report["fits"] = json!(fits);
    }
    Ok(report)
}

// load_isolated_policy has checked the inner TX envelope and schedule.
// A book alone cannot opt the release into a different reward contract.
fn wrapper_version(version: u16, network: Hash64, genesis: Hash64, tx: &TxProfile, book: &Profile) -> Result<u16, &'static str> {
    match version {
        VERSION if tx.t13_market_1.is_none() => Ok(6),
        T13_MARKET_1_VERSION | WALLET_POSITION_VERSION => {
            tx.check_market_1_book(network, genesis, book)?;
            Ok(version)
        }
        _ => Err("unsupported or mismatched Minimal and TX versions"),
    }
}

fn wrap(version: u16, market: &[u8], release: &[u8]) -> Result<Vec<u8>, String> {
    // Keep the pinned bytes of both inputs, including full-width integers.
    let header = format!(r#"{{"version":{version},"release":"#);
    let mut v = [header.as_bytes(), release, br#","market":"#, market, b"}"].concat();
    v.push(b'\n');
    if v.len() > MAX_BYTES {
        return Err(format!("v{version} policy exceeds native file size"));
    }
    Ok(v)
}

fn same_cut(p: Profile, minimal: u64, tx: u64, provisional: bool) -> Result<(), String> {
    if !provisional || tx != p.activation_daa || minimal != p.activation_daa {
        return Err("expected the same provisional activation DAA".into());
    }
    Ok(())
}

fn run(args: &[String]) -> Result<(), String> {
    let [path, pin, options @ ..] = args else {
        return Err("expected MARKET SHA256 [--limits FILE SHA256 | --t13-market-1 FILE SHA256 | --release FILE SHA256]".into());
    };
    let raw = read_pinned_bytes(Path::new(path), pin, MAX_BYTES)?;
    let p: Profile = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
    let mut candidate = None;
    let exact = matches!(options, [flag, _, _] if flag == "--t13-market-1");
    let limits = match options {
        [] => None,
        [flag, file, hash] if flag == "--limits" || exact => {
            let data = read_pinned_bytes(Path::new(file), hash, MAX_BYTES)?;
            Some(serde_json::from_slice(&data).map_err(|e| e.to_string())?)
        }
        [flag, file, hash] if flag == "--release" => {
            let file = Path::new(file);
            let (minimal, tx) = load_isolated_policy(file, hash)?;
            let tx = tx.ok_or("expected v2 or v3 TX release")?;
            same_cut(p, minimal.activation_daa, tx.activation_daa, tx.provisional)?;
            let version = wrapper_version(minimal.version, minimal.network, minimal.genesis, &tx, &p)?;
            let release = read_pinned_bytes(file, hash, MAX_BYTES)?;
            let envelope: Value = serde_json::from_slice(&release).map_err(|e| e.to_string())?;
            if !matches!(envelope.get("version").and_then(Value::as_u64), Some(2 | 3)) {
                return Err("expected v2 or v3 TX release".into());
            }
            candidate = Some((version, wrap(version, &raw, &release)?));
            Some(tx.market)
        }
        _ => return Err("expected one --limits, --t13-market-1 or --release with absolute path and SHA256".into()),
    };
    if exact {
        let supplied: MarketLimitsV1 = limits.ok_or("missing pinned T13-MARKET-1 limits")?;
        supplied.require_t13_market_1()?;
    }
    let mut report = review(p, limits)?;
    if exact {
        report["scope"] = json!("limits-comparison-only");
        report["requestedLimits"] = json!("T13-MARKET-1");
        report["measured"] = json!(false);
    }
    report["marketSha256"] = json!(pin);
    if let Some(hash) = options.last() {
        report["comparisonSha256"] = json!(hash);
    }
    if let Some((version, _)) = &candidate {
        report["scope"] = json!(format!("isolated-v{version}-market-only"));
    }
    if report["fits"] == false {
        eprintln!("{report}");
        return Err("insufficient or invalid TX market limits".into());
    }
    if let Some((_, bytes)) = candidate {
        use std::io::Write;
        report["candidateSha256"] = json!(sha256_reader(bytes.as_slice()).map_err(|e| e.to_string())?);
        eprintln!("{report}");
        std::io::stdout().lock().write_all(&bytes).map_err(|e| e.to_string())?;
    } else {
        println!("{report}");
    }
    Ok(())
}

fn main() -> Result<(), String> {
    run(&std::env::args().skip(1).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_state_v2::moe3_order::batch::{mdc::Trial, venue::Policy};

    fn trial() -> Profile {
        Profile {
            activation_daa: 10,
            max_step_ms: 500,
            lot_atoms: 1,
            max_tick: 512,
            max_orders: 64,
            max_lots: 4096,
            listing: Some(Policy { low: 95, reference: 100, high: 105, max_matches: 4 }),
            mdc: Some(Trial { base_7_days: 5_040, supply_limit: 1_000_000, maturity_daa: 2, max_events: 0 }),
        }
    }

    fn exact() -> MarketLimitsV1 {
        MarketLimitsV1 {
            max_blocks: 100,
            max_orders: 64,
            max_cash_flows: 64,
            max_account_orders: 64,
            max_model_orders: 64,
            max_delta_bytes: 2_752_512,
            max_changed_keys: 4888,
            max_ram_bytes: 2_428_928,
            max_disk_bytes: 3_145_728,
            max_io_bytes: 4_194_304,
            max_replay_ops: 36_552,
            max_replay_millis: 1000,
            reserve_bytes_per_order: 32_768,
            reserve_keys_per_order: 64,
        }
    }

    #[test]
    fn each_axis_must_fit_before_release() {
        let l = exact();
        let r = review(trial(), Some(l)).unwrap();
        assert_eq!(r["fits"], true);
        for (key, v) in r["axes"].as_object().unwrap() {
            assert_eq!(v["short"], 0);
            let mut changed = serde_json::to_value(l).unwrap();
            changed[key] = json!(changed[key].as_u64().unwrap() - 1);
            let limits = serde_json::from_value(changed).unwrap();
            let denied = review(trial(), Some(limits)).unwrap();
            assert_eq!(denied["fits"], false);
            assert_eq!(denied["axes"][key]["short"], 1);
        }
        let invalid = MarketLimitsV1 { max_disk_bytes: l.max_delta_bytes - 1, ..l };
        let denied = review(trial(), Some(invalid)).unwrap();
        assert_eq!(denied["limitsValid"], false);
        assert_eq!(denied["fits"], false);
    }

    #[test]
    fn idle_and_peak_include_listing_and_optional_rolling_costs() {
        let p = trial();
        let r = review(p, None).unwrap();
        assert!(r.get("fits").is_none());
        assert_eq!(r["fixed"]["changed_keys"], 792);
        assert_eq!(r["simultaneousPeak"]["round_steps"], 10240);
        assert_eq!(r["simultaneousPeak"]["continuous_fills"], 128);
        assert_eq!(r["simultaneousPeak"]["phase_workspace_bytes"], 524288);
        assert_eq!(r["axes"]["max_replay_ops"]["required"], 36552);
        assert_eq!(r["axes"]["max_ram_bytes"]["required"], 2428928);
        assert_eq!(r["atCapacity"]["signature_checks"], 128);
        let bare = review(Profile { mdc: None, ..p }, None).unwrap();
        assert_eq!(bare["fixed"]["changed_keys"], 512);
        assert_eq!(bare["atCapacity"]["delta_bytes"], 2_359_296);
        assert_eq!(bare["atCapacity"]["signature_checks"], 128);
        assert!(review(Profile { listing: None, ..p }, None).is_err());
        assert!(review(Profile { max_orders: 256, ..p }, None).is_err());
        assert!(review(Profile { max_lots: u64::MAX, ..p }, None).is_err());
        assert!(review(Profile { mdc: Some(Trial { max_events: 1, ..p.mdc.unwrap() }), ..p }, None).is_err());
    }

    #[test]
    fn wrapper_follows_the_explicit_minimal_version_and_exact_pinned_book() {
        use kaspa_consensus_core::palw_tx_profile::RecoveryPolicy;
        let network = Hash64::from_u64_word(11);
        let genesis = Hash64::from_u64_word(12);
        let book = Profile { mdc: Some(Trial::MAINNET_V4), ..trial() };
        let tx = TxProfile {
            activation_daa: book.activation_daa,
            permits: TxProfile::MARKET_1_PERMITS,
            provisional: true,
            market: MarketLimitsV1::T13_MARKET_1,
            recovery: RecoveryPolicy::T13_MARKET_1,
            t13_market_1: Some(TxProfile::market_1_book_id(network, genesis, &book)),
            external_lock: None,
            external_payout: None,
        };
        let legacy = TxProfile { t13_market_1: None, ..tx };
        assert_eq!(wrapper_version(VERSION, network, genesis, &legacy, &book), Ok(6));
        assert!(wrapper_version(VERSION, network, genesis, &tx, &book).is_err());
        assert!(wrapper_version(9, network, genesis, &tx, &book).is_err());
        let market = serde_json::to_vec(&book).unwrap();
        for version in [7, 8] {
            let outer = wrapper_version(version, network, genesis, &tx, &book).unwrap();
            assert_eq!(outer, version);
            let inner = serde_json::to_vec(&json!({"version":2,"minimal":{"version":version},"tx":tx})).unwrap();
            let bytes = wrap(outer, &market, &inner).unwrap();
            assert!(bytes.windows(inner.len()).any(|s| s == inner));
            let parsed: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(parsed["version"], parsed["release"]["minimal"]["version"]);
            assert_eq!(parsed["release"]["version"], 2);
            assert!(wrapper_version(version, network, genesis, &legacy, &book).is_err());
            assert!(wrapper_version(version, genesis, network, &tx, &book).is_err());
            assert!(wrapper_version(version, network, genesis, &tx, &Profile { max_lots: book.max_lots - 1, ..book }).is_err());
        }
    }

    #[test]
    fn wrapping_preserves_pinned_inputs_and_rejects_oversize() {
        assert!(same_cut(trial(), 10, 10, true).is_ok());
        assert!(same_cut(trial(), 10, 10, false).is_err());
        assert!(same_cut(trial(), 9, 10, true).is_err());
        assert!(same_cut(trial(), 10, 11, true).is_err());
        let market = serde_json::to_vec(&trial()).unwrap();
        let inner = b" { \"version\": 2 }\n";
        let data = wrap(6, &market, inner).unwrap();
        assert!(data.windows(inner.len()).any(|s| s == inner));
        let parsed: Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(parsed["version"], 6);
        assert_eq!(parsed["release"]["version"], 2);
        assert_eq!(serde_json::from_value::<Profile>(parsed["market"].clone()).unwrap(), trial());
        assert!(wrap(6, &market, &vec![b' '; MAX_BYTES]).is_err());
    }
}
