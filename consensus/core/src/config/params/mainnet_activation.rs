//! Mainnet accepts a reviewed sequence of public contracts only. The native
//! experiment override surface stays disabled, including inside the P2 parent.
use super::{CertifiedSuccessorFenceV4, Hash, OverrideParams, Params};
use crate::network::{NetworkId, NetworkType};
use serde_json::{Value, json};
use std::{fs::File, io::Read, path::Path};

mod network;
pub use network::{contract_at, network_history, shipped_network};
#[cfg(feature = "devnet-prealloc")]
mod preallocation;
#[cfg(feature = "devnet-prealloc")]
pub use preallocation::{apply_preallocation, checked_preallocated_history};

// Same bound as the offline public GC2 export.
const MAX_BYTES: u64 = 4 << 20;

pub fn load(base: Params, path: &Path) -> Result<Params, String> {
    let bytes = read_file(path).map_err(|err| format!("cannot read Mainnet activation {}: {err}", path.display()))?;
    resolve_bytes(base, &bytes)
}

/// Common ingress for the daemon, wallet, and offline Court/P2 preparation.
/// Always start at the release root. The offline inspector may supply a
/// previously reviewed prefix, but no field is inherited from that input.
pub fn resolve_bytes(base: Params, bytes: &[u8]) -> Result<Params, String> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err("Mainnet activation exceeds the CLI export bound".into());
    }
    if !base.uses_genesis_contract() || base.is_paid_devnet() {
        return Err("Mainnet public activation requires the shipped Mainnet network".into());
    }
    let mut shipped = shipped_network(base.net)?;
    if base.genesis.hash != shipped.genesis.hash {
        return Err("Mainnet activation requires the shipped Genesis".into());
    }
    let card = shipped.mainnet_paid_tb1_profile().ok_or("shipped Mainnet Genesis has no paid TB1 contract")?;
    if !shipped.autonomous_model_governance_at(card.activation_daa) || !shipped.mainnet_paid_tb1_matches_genesis() {
        return Err("Mainnet public activation requires autonomous Genesis governance and funded TB1 terms".into());
    }
    let root = (0, shipped.consensus_params_id(), shipped.consensus_schedule_id());
    let prior = history_from(&base, root)?;
    let input = reviewed_input(&shipped, bytes)?;
    let generation = input.palw_tb1_generation.ok_or("missing Mainnet TB1 generation contract")?;
    generation.check_public_successor(&shipped)?;
    if shipped.palw_tb1_generation.is_some_and(|old| old != generation) {
        return Err("cannot replace the shipped Mainnet generation".into());
    }
    // Apply the exact native installers in order. In particular do not
    // reconstruct the initial paid card via a generic native overlay.
    shipped.palw_tb1_generation = Some(generation);
    shipped.validate_palw_v2().map_err(|err| format!("invalid Mainnet generation predecessor or terms: {err}"))?;
    if shipped.mainnet_tb1_generation_profile_at(generation.activation_daa).is_none() {
        return Err("no authorized Mainnet generation handover at the configured boundary".into());
    }
    if let Some(stage) = input.palw_public_court {
        shipped.install_public_court_activation(stage)?;
    }
    if let Some(p2) = input.palw_public_gc2 {
        shipped.install_public_gc2_profile(p2, shipped.clone())?;
    }
    if let Some(minimal) = input.palw_public_minimal_gc2 {
        shipped.install_public_minimal_activation(minimal)?;
    }
    if let Some(fence) = input.palw_certified_successor_v4 {
        shipped.install_certified_successor_v4(fence)?;
    }
    let configured = shipped.validated_runtime_params()?;
    if !history_from(&configured, root)?.starts_with(&prior) {
        return Err("Mainnet activation cannot replace or remove a prior public contract".into());
    }
    Ok(configured)
}

/// Inclusive start DAA, full parameters ID and full schedule ID. The Falcon
/// registration and spending cuts are committed by the initial release, even
/// when they occur after a ROLE cut. They are not extra configuration layers.
pub type HistoryEntry = (u64, Hash, Hash);

/// Reopen the exact preimages checked by the native validators. Use the same
/// writer identity that native rows retain when resolving old obligations.
/// No selected parent, endorsement or actual execution is implied here.
pub fn history(p: &Params) -> Result<Vec<HistoryEntry>, String> {
    if !p.uses_genesis_contract() { return Err("expected a reviewed public Genesis contract".into()); }
    let root = shipped_network(p.net)?;
    history_from(p, (0, root.consensus_params_id(), root.consensus_schedule_id()))
}

fn history_from(p: &Params, root: HistoryEntry) -> Result<Vec<HistoryEntry>, String> {
    if !p.uses_genesis_contract() || p.is_paid_devnet() {
        return Err("Mainnet activation history requires the exact public network".into());
    }
    super::startup_genesis::verify_shipped(p)?;
    p.validate_startup_registry().map_err(|e| e.to_string())?;
    super::pq_fence::mainnet::checked(p)?;
    p.validate_palw_v2().map_err(|e| e.to_string())?;
    let rows = collect_history(p)?;
    if rows.first() != Some(&root) {
        return Err("Mainnet history does not start at the exact shipped parameters and schedule".into());
    }
    network::check_writers(p, &rows)?;
    if let Some(generation) = p.palw_tb1_generation {
        // Reopening an already materialized Params must not skip the same
        // launch requirements enforced on the original public export.
        generation.check_public_successor(p)?;
        let at = generation.activation_daa;
        if p.mainnet_tb1_generation_profile_at(at.checked_sub(1).ok_or("generation must follow Genesis")?).is_some() || p.mainnet_tb1_generation_profile_at(at).is_none() {
            return Err("Mainnet generation changed before its authorized cut or did not open".into());
        }
    }
    if let Some(stage) = p.palw_public_court {
        // Court can precommit a future cycle. Only its P2 parent opens
        // resident leases. Minimal and V4 have separate admission cuts.
        let minimal = p.palw_public_gc2.and_then(|gc2| gc2.public_minimal_activation());
        for at in [Some(stage.profile.activation_daa), minimal.map(|m| m.activation_daa), p.palw_certified_successor_v4]
            .into_iter().flatten()
        {
            let before = at.checked_sub(1).ok_or("missing Mainnet transition predecessor")?;
            let after = at.checked_add(1).ok_or("invalid Mainnet transition sentinel")?;
            for daa in [before, at, after] {
                check_opening(p, daa)?;
            }
        }
    }
    Ok(rows)
}

/// Exercise the ordinary admission readers, including the earlier clock
/// used by an Original whose liability survives the configured transition.
fn check_opening(p: &Params, daa: u64) -> Result<(), String> {
    use crate::palw_fast_final600::cycle::CycleLeaseV1;
    use crate::palw_gc2::court_schedule;

    let stage = p.palw_public_court.ok_or("missing public Court")?;
    let profile = p.palw_public_gc2.filter(|gc2| daa >= gc2.manifest().activation_daa);
    let prior = p.palw_winner_court_clock.ok_or("missing original Mainnet Court clock")?;
    let opening = profile.and_then(|gc2| gc2.public_activation()).map_or(prior, |a| a.rules.court);
    if court_schedule::opening_policy(p, daa)? != opening
        || p.isolated_gc2_profile_at(daa) != profile
        || p.palw_fast_final600_at(daa) != profile.map(|_| stage.profile)
        || p.palw_active_exec_schedule_at(daa) != profile.map(|_| stage.schedule)
        || p.resident_service_v3_active_at(daa) != profile.is_some()
        || p.admits_new_cycle_version(CycleLeaseV1::RESIDENT, daa) != profile.is_some()
        || p.admits_new_cycle_version(1, daa) != profile.is_none()
        || p.admits_new_cycle_version(CycleLeaseV1::INDEPENDENT, daa)
        || p.admits_new_cycle_version(CycleLeaseV1::CERTIFIED_SUCCESSOR, daa)
            != p.palw_certified_successor_v4.is_some_and(|at| daa >= at)
    {
        return Err(format!("Mainnet Court, P2, resident service or EXEC terms differ at DAA {daa}"));
    }
    let market = profile.and(stage.market);
    let minimal = profile.and_then(|gc2| gc2.public_minimal_activation()).filter(|m| daa >= m.activation_daa);
    if p.palw_tx_profile_at(daa) != market.map(|m| m.tx)
        || p.palw_market_book_at(daa) != market.map(|m| m.book)
        || p.market_1_history_at(daa) != market.is_some_and(|m| m.tx.t13_market_1.is_some())
        || stage.market.is_some()
            && (p.moe3_burn_only_at(daa) != market.is_some() || p.moe3_market_burn_active(daa) != market.is_some())
        || p.market_external_payout_policy(daa) != minimal.and(market).and_then(|m| m.tx.external_payout)
        || profile.is_some_and(|gc2| gc2.exec_annex_at(daa)) != minimal.is_some_and(|m| m.is_market_exec())
        || p.realtime_exec_active_at(daa) != minimal.is_some_and(|m| m.is_market_exec())
    {
        return Err(format!("Mainnet market, fee, external payment or Minimal EXEC terms differ at DAA {daa}"));
    }
    Ok(())
}

// Only called after authenticating the descriptors and their predecessor pairs.
pub(super) fn collect_history(p: &Params) -> Result<Vec<HistoryEntry>, String> {
    let mut rows = Vec::with_capacity(6);
    let mut from = 0;
    let mut predecessor = |name: &str, cut: u64, params: Hash, schedule: Hash| -> Result<(), String> {
        if cut <= from
            || cut == u64::MAX
            || params == Hash::default()
            || schedule == Hash::default()
            || p.consensus_ids_at_role_cut(cut - 1) != (params, schedule)
        {
            return Err(format!("invalid Mainnet {name} boundary or predecessor at DAA {cut}"));
        }
        rows.push((from, params, schedule));
        from = cut;
        Ok(())
    };
    if let Some(g) = p.palw_tb1_generation {
        predecessor("generation", g.activation_daa, g.prior_params, g.prior_schedule)?;
    }
    if let Some(c) = p.palw_public_court {
        if !c.is_mainnet() || p.palw_tb1_generation.is_none() {
            return Err("Mainnet Court requires its funded generation".into());
        }
        predecessor("Court", c.activation_daa, c.prior_params_id, c.prior_schedule_id)?;
    }
    if let Some(profile) = p.palw_public_gc2 {
        let public = profile.public_activation().ok_or("missing Mainnet P2 descriptor")?;
        let adoption = public.adoption_v2.ok_or("missing staged Mainnet P2 parent")?;
        let manifest = profile.manifest();
        if !public.is_mainnet() || p.palw_public_court.is_none() {
            return Err("Mainnet P2 requires its selected Court".into());
        }
        predecessor("P2", manifest.activation_daa, adoption.prior_params_id, manifest.bootstrap.legacy_schedule)?;
        if let Some(m) = profile.public_minimal_activation() {
            predecessor("Minimal", m.activation_daa, m.prior_params_id, m.prior_schedule_id)?;
        }
    }
    if let Some(v4) = CertifiedSuccessorFenceV4::installed(p) {
        predecessor("certified successor", v4.activation_daa, v4.prior_params_id, v4.prior_schedule_id)?;
    }
    rows.push((from, p.consensus_params_id(), p.consensus_schedule_id()));
    Ok(rows)
}

fn read_file(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind};
    if !path.metadata()?.is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "expected a regular file"));
    }
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "expected a regular file"));
    }
    let mut raw = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_BYTES {
        return Err(Error::new(ErrorKind::InvalidData, "Mainnet activation exceeds the CLI export bound"));
    }
    Ok(raw)
}

// This is only the file-shape gate. Core checks every predecessor fingerprint,
// generation, activation boundary, assignment, clock and capacity contract.
fn reviewed_input(base: &Params, bytes: &[u8]) -> Result<OverrideParams, String> {
    let input: OverrideParams = serde_json::from_slice(bytes).map_err(|err| err.to_string())?;
    let raw: Value = serde_json::from_slice(bytes).map_err(|err| err.to_string())?;
    let generation = input.palw_tb1_generation.ok_or("Mainnet requires an explicit TB1 generation contract")?;
    if generation.genesis != base.genesis.hash {
        return Err("generation belongs to another Genesis".into());
    }
    // Before Court is installed the offline tool also accepts the exact
    // generation-only document. Do not silently ignore additional fields.
    if raw == json!({"palw_tb1_generation": generation}) {
        return Ok(input);
    }
    let mut expected = OverrideParams::from(base.clone());
    expected.palw_tb1_generation = Some(generation);
    if let Some(stage) = input.palw_public_court {
        if !stage.is_mainnet() || stage.genesis != base.genesis.hash {
            return Err("expected the Mainnet Court contract for this Genesis".into());
        }
        expected.palw_public_court = Some(stage);
    }
    if let Some(p2) = input.palw_public_gc2 {
        let stage = input.palw_public_court.ok_or("Mainnet P2 requires a prior Court")?;
        if !p2.is_mainnet() || p2.adoption_v2.is_none() || p2.manifest.genesis != stage.genesis {
            return Err("expected the staged Mainnet P2 contract".into());
        }
        expected.palw_public_gc2_predecessor = Some(Box::new(expected.clone()));
        expected.palw_public_gc2 = Some(p2);
        expected.palw_exec_schedule = Some(stage.schedule);
        expected.palw_tx_profile = stage.market.map(|market| market.tx);
    }
    if let Some(minimal) = input.palw_public_minimal_gc2 {
        if !minimal.is_mainnet() || minimal.genesis != base.genesis.hash || input.palw_public_gc2.is_none() {
            return Err("Mainnet Minimal requires its original Mainnet P2".into());
        }
        expected.palw_public_minimal_gc2 = Some(minimal);
    }
    if let Some(fence) = input.palw_certified_successor_v4 {
        if input.palw_public_minimal_gc2.is_none() {
            return Err("certified successor V4 requires the original Mainnet Minimal activation".into());
        }
        expected.palw_certified_successor_v4 = Some(fence);
    }
    if raw != serde_json::to_value(&expected).map_err(|err| err.to_string())? {
        return Err("Mainnet accepts only the complete reviewed public contract, without native or T12 overrides".into());
    }
    Ok(input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::params::{mainnet_shipped_params, palw_t12_shipped_params},
        palw_tb1::common_role::handover::generation::Rules,
    };

    // File shape only. This artificial descriptor has no authorized predecessor
    // and must fail the actual startup path even if the Genesis is funded.
    fn generation(base: &Params) -> Rules {
        Rules {
            prior_params: Default::default(),
            prior_schedule: Default::default(),
            genesis: base.genesis.hash,
            activation_daa: 17,
            blue_after_result: [[0; 6]; 3],
            daa_after_start: [[0; 2]; 3],
            max_shift: 0,
            receipt_calendar: false,
            candidate_intent: false,
            bounded_role_controls: false,
            protected_key_intake: false,
            shared_job_capacity: false,
            edge_commitments: None,
            follow_plan: None,
            restart: None,
        }
    }

    #[test]
    fn only_generation_or_exact_export_reaches_core_validation() {
        let base = mainnet_shipped_params();
        let rule = generation(&base);
        let parse = |v: &Value| reviewed_input(&base, &serde_json::to_vec(v).unwrap());
        let one = json!({"palw_tb1_generation": rule});
        assert_eq!(parse(&one).unwrap().palw_tb1_generation, Some(rule));
        let mut full = OverrideParams::from(base.clone());
        full.palw_tb1_generation = Some(rule);
        let exported = serde_json::to_value(full).unwrap();
        assert!(parse(&exported).is_ok());
        for mut v in [one, exported] {
            let original = v.clone();
            v["unknown"] = json!(true);
            assert!(parse(&v).is_err());
            v = original.clone();
            v["skip_proof_of_work"] = json!(!base.skip_proof_of_work);
            assert!(parse(&v).is_err());
            v = original;
            v["palw_public_gc2_predecessor"] = json!({"palw_tb1_generation": rule});
            assert!(parse(&v).is_err());
        }
        assert!(parse(&json!({"palw_tb1_generation": generation(&palw_t12_shipped_params())})).is_err());
        assert!(parse(&json!({})).is_err());
    }

    #[test]
    fn exact_export_preserves_nested_predecessor_and_refuses_duplicate_keys() {
        // Synthetic wire only. The release root and the native installers
        // independently reject these unapproved terms.
        let (stage, public, minimal) = crate::palw_gc2::mainnet_contract_tests::chain();
        let mut base = mainnet_shipped_params();
        base.genesis.hash = stage.genesis;
        let rule = generation(&base);
        let mut parent = OverrideParams::from(base.clone());
        parent.palw_tb1_generation = Some(rule);
        parent.palw_public_court = Some(stage);
        let mut full = parent.clone();
        full.palw_public_gc2_predecessor = Some(Box::new(parent));
        full.palw_public_gc2 = Some(public);
        full.palw_exec_schedule = Some(stage.schedule);
        full.palw_public_minimal_gc2 = Some(minimal);
        let raw = serde_json::to_value(full).unwrap();
        let parse = |v: &Value| reviewed_input(&base, &serde_json::to_vec(v).unwrap());
        assert_eq!(parse(&raw).unwrap().palw_public_minimal_gc2, Some(minimal));
        let key = "palw_public_gc2_predecessor";
        for field in ["palw_public_court", "palw_tb1_generation", "max_block_mass"] {
            let mut bad = raw.clone();
            bad[key].as_object_mut().unwrap().remove(field);
            assert!(parse(&bad).is_err());
        }
        let mut bad = raw.clone();
        bad[key]["palw_tb1_generation"]["activation_daa"] = json!(rule.activation_daa + 1);
        assert!(parse(&bad).is_err());
        let bytes = serde_json::to_string(&raw).unwrap();
        let nested = bytes.replace(r#""palw_public_gc2_predecessor":{"#, r#""palw_public_gc2_predecessor":{"max_block_mass":null,"#);
        let root = format!(r#"{{"palw_public_court":null,{}"#, &bytes[1..]);
        for duplicate in [root, nested] {
            assert_eq!(serde_json::from_str::<Value>(&duplicate).unwrap(), raw);
            assert!(reviewed_input(&base, duplicate.as_bytes()).is_err());
        }
        assert!(resolve_bytes(base, bytes.as_bytes()).is_err());
    }

    #[test]
    fn court_alone_preserves_prior_clock_and_grants_no_market_or_cycle() {
        let (stage, _, _) = crate::palw_gc2::mainnet_contract_tests::market_exec_chain();
        let cut = stage.profile.activation_daa;
        let mut p = mainnet_shipped_params();
        p.palw_public_court = Some(stage);
        p.palw_winner_court_clock = None;
        assert!(check_opening(&p, cut - 1).is_err());
        p.palw_winner_court_clock = Some(stage.court);
        for daa in [cut - 1, cut, cut + 1, cut - 1] {
            check_opening(&p, daa).unwrap();
        }
        let mut altered = p.clone();
        altered.palw_moe3_market_burn_v2 = Some(super::super::ForkActivation::new(cut));
        assert!(check_opening(&altered, cut - 1).is_ok());
        assert!(check_opening(&altered, cut).is_err());
        p.palw_fast_final600 = Some(stage.profile);
        assert!(check_opening(&p, cut - 1).is_ok());
        assert!(check_opening(&p, cut).is_err());
    }

    #[test]
    fn stable_mainnet_root_and_no_cross_network_history() {
        let p = mainnet_shipped_params();
        let rows = history(&p).unwrap();
        assert_eq!(rows, vec![(0, p.consensus_params_id(), p.consensus_schedule_id())]);
        assert_eq!(rows, history(&Params::from(NetworkType::Mainnet)).unwrap());
        let mut changed = p.clone();
        changed.genesis.timestamp += 1;
        assert!(history(&changed).is_err());
        let mut changed = p.clone();
        changed.max_block_mass += 1;
        assert!(history(&changed).is_err());
        for other in [palw_t12_shipped_params(), Params::from(NetworkType::Devnet)] {
            assert!(history(&other).is_err());
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn startup_refuses_unapproved_handover_and_unbounded_input() {
        let base = mainnet_shipped_params();
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), serde_json::to_vec(&json!({"palw_tb1_generation": generation(&base)})).unwrap()).unwrap();
        assert!(load(base, file.path()).is_err());
        assert!(load(palw_t12_shipped_params(), file.path()).is_err());
        assert!(read_file(file.path()).is_ok());
        file.as_file().set_len(MAX_BYTES + 1).unwrap();
        assert!(read_file(file.path()).is_err());
        assert!(read_file(file.path().parent().unwrap()).is_err());
    }
}
