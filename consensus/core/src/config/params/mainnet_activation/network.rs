//! Release and writer selection used by startup and by the management store.
//! This is configuration history, never evidence that a branch was selected.
use super::{Hash, HistoryEntry, NetworkId, NetworkType, Params, history};
use crate::config::params::{startup_genesis, try_mainnet_shipped_params};

/// Resolve only a compiled release. In particular, an independent network
/// has no predecessor on testnet-12. A private manifest supplies its own
/// Params and must not enter through the suffix-based public constructor.
pub fn shipped_network(net: NetworkId) -> Result<Params, String> {
    match (net.network_type(), net.suffix) {
        (NetworkType::Mainnet, None) => try_mainnet_shipped_params(),
        (NetworkType::Testnet, Some(10 | 11 | 12)) | (NetworkType::Devnet | NetworkType::Simnet, None) => Ok(Params::from(net)),
        (NetworkType::Testnet, Some(13)) => super::super::t13::shipped(),
        _ => Err(format!("no shipped network for {net}")),
    }
}

/// Resolve afresh for each selection or original receipt. This deliberately
/// has no cursor: a reorg can undo more than one activation in one step.
pub fn contract_at(rows: &[HistoryEntry], daa: u64) -> Result<HistoryEntry, String> {
    if rows.first().is_none_or(|r| r.0 != 0)
        || rows.iter().any(|&(cut, params, schedule)| cut == u64::MAX || params == Hash::default() || schedule == Hash::default())
        || rows.windows(2).any(|pair| pair[0].0 >= pair[1].0)
    {
        return Err("invalid activation history: expected a Genesis row and ordered, finite contracts with both IDs".into());
    }
    Ok(rows[rows.partition_point(|r| r.0 <= daa) - 1])
}

/// Reopen a runtime configuration after its native installers and validators
/// have run. A drill's own allocations remain checked by its importer.
pub fn network_history(p: &Params) -> Result<Vec<HistoryEntry>, String> {
    if p.uses_genesis_contract() {
        return history(p);
    }
    verify_genesis(p)?;
    if cfg!(feature = "private-integration-config")
        && p.net == crate::config::drill::palw_drill_network_v1()
        && (p.has_t12_drill_genesis_v1() || p.has_isolated_g14_genesis_v1())
    {
        // The exact private factory checks its own armed Rule E profile.
        // A history lookup cannot grant or revoke that authorization.
        p.validate_public_predecessor_pins().map_err(|e| e.to_string())?;
    } else {
        p.validate_palw_v2().map_err(|e| e.to_string())?;
    }
    writer_history(p)
}

fn verify_genesis(p: &Params) -> Result<(), String> {
    let genesis = &p.genesis;
    if genesis.hash != crate::header::Header::from(genesis).hash
        || genesis.hash_merkle_root != crate::merkle::calc_hash_merkle_root(genesis.build_genesis_transactions().iter())
    {
        return Err(format!("{} Genesis header or payload mismatch", p.net));
    }
    #[cfg(feature = "private-integration-config")]
    if p.paid_devnet.is_some() || p.net == crate::config::paid_devnet::NETWORK {
        // load_pinned already recomputed the registry and outputs. Match its
        // immutable hash without constructing another process-wide manifest.
        p.paid_devnet_manifest().ok_or("paid Devnet requires the exact network and Genesis manifest")?;
        return Ok(());
    }
    match (p.net.network_type(), p.net.suffix) {
        (NetworkType::Devnet, None) if p.has_isolated_native_calibration_v34() => p.validate_isolated_native_calibration_v34(),
        (NetworkType::Devnet, None) | (NetworkType::Testnet, Some(10 | 11 | 12)) | (NetworkType::Simnet, None)
            if p.has_isolated_g14_genesis_v1() || p.has_t12_drill_genesis_v1() =>
        {
            Ok(())
        }
        _ => startup_genesis::verify_shipped(p),
    }
}

// Enumerate the configuration layers removed by with_writer_at_role_cut.
// Policy fences committed from Genesis (including Falcon spend/register)
// stay in that schedule. They do not authorize appending a new DB contract.
pub(super) fn writer_history(p: &Params) -> Result<Vec<HistoryEntry>, String> {
    let mut cuts = vec![0];
    cuts.extend(
        [
            p.palw_certified_successor_v4,
            p.palw_resident_service_v3,
            p.palw_t12_model_authority.map(|v| v.activation_daa),
            p.palw_first_lead_t12.map(|v| v.activation_daa),
            p.palw_tb1_generation.map(|v| v.activation_daa),
            p.evm_pq_launch.filter(|_| p.t12_pq_rules.is_some()).map(|v| v.activation_daa),
            p.palw_mad2_first.map(|v| v.activation_daa),
            p.palw_public_court.map(|v| v.activation_daa),
            p.palw_public_gc2.map(|v| v.manifest().activation_daa),
            p.palw_public_gc2.and_then(|v| v.public_minimal_activation()).map(|v| v.activation_daa),
            p.palw_common_role_release_v2_cut(),
        ]
        .into_iter()
        .flatten(),
    );
    cuts.sort_unstable();
    cuts.dedup();
    let mut rows = Vec::with_capacity(cuts.len());
    for at in cuts {
        if at == u64::MAX {
            return Err("invalid activation at the never sentinel".into());
        }
        let ids = p.consensus_ids_at_role_cut(at);
        if rows.last().is_none_or(|&(_, params, schedule)| (params, schedule) != ids) {
            rows.push((at, ids.0, ids.1));
        }
    }
    check_writers(p, &rows)?;
    Ok(rows)
}

pub(super) fn check_writers(p: &Params, rows: &[HistoryEntry]) -> Result<(), String> {
    let (_, params, schedule) = contract_at(rows, u64::MAX)?;
    if (p.consensus_params_id(), p.consensus_schedule_id()) != (params, schedule) {
        return Err(format!("{} history does not reach the configured writer", p.net));
    }
    for &(cut, _, _) in rows {
        for daa in [cut.checked_sub(1), Some(cut), cut.checked_add(1)].into_iter().flatten() {
            let (_, params, schedule) = contract_at(rows, daa)?;
            if p.consensus_ids_at_role_cut(daa) != (params, schedule) {
                return Err(format!("{} writer parameters or schedule differ at DAA {daa}", p.net));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const T12: NetworkId = NetworkId::with_suffix(NetworkType::Testnet, 12);

    #[test]
    fn shipped_histories_reopen_the_same_genesis_and_writer_pair() {
        for net in [
            NetworkId::new(NetworkType::Mainnet),
            NetworkId::new(NetworkType::Devnet),
            NetworkId::with_suffix(NetworkType::Testnet, 10),
            NetworkId::with_suffix(NetworkType::Testnet, 11),
            T12,
            NetworkId::new(NetworkType::Simnet),
        ] {
            let p = shipped_network(net).unwrap();
            assert_eq!(p.net, net);
            let rows = network_history(&p).unwrap();
            let again = shipped_network(net).unwrap();
            assert_eq!(p.genesis.hash, again.genesis.hash);
            assert_eq!(network_history(&again).unwrap(), rows);
            for daa in [0, 1, u64::MAX, 0] {
                let (_, params, schedule) = contract_at(&rows, daa).unwrap();
                assert_eq!((params, schedule), again.consensus_ids_at_role_cut(daa));
                assert_eq!(params, p.consensus_params_id_at_role_cut(daa));
            }
        }
    }

    #[test]
    fn foreign_genesis_and_unapproved_suffix_cannot_inherit_t12_bootstrap() {
        let mut p = shipped_network(T12).unwrap();
        let at = p.palw_full_protocol_v1_fence().unwrap().daa_score();
        for daa in [at - 1, at, at + 1, at - 1] {
            assert_eq!(p.palw_tb1_bootstrap_plan_at(daa).is_some(), daa >= at);
            assert_eq!(p.palw_tb1_panel_policy_at(daa).is_some(), daa >= at);
        }
        assert!(p.uses_activated_holder_terms());
        let invalid = NetworkId::with_suffix(NetworkType::Testnet, 13);
        assert_eq!(shipped_network(invalid).is_ok(), super::super::super::t13::APPROVED.is_some());
        assert!(shipped_network(NetworkId::with_suffix(NetworkType::Devnet, 1)).is_err());
        p.net = invalid;
        assert!(!p.uses_activated_holder_terms());
        assert!(network_history(&p).is_err());
        assert!(p.palw_tb1_bootstrap_plan_at(at).is_none());
        assert!(p.palw_tb1_panel_policy_at(at).is_none());
        p.net = T12;
        p.genesis = shipped_network(NetworkId::new(NetworkType::Devnet)).unwrap().genesis;
        assert!(network_history(&p).is_err());
        assert!(!p.uses_activated_holder_terms());
        assert!(p.palw_tb1_bootstrap_plan_at(at).is_none());
        assert!(p.palw_tb1_panel_policy_at(at).is_none());
        let mut stale = shipped_network(T12).unwrap();
        stale.genesis.timestamp += 1;
        assert!(network_history(&stale).is_err());
        let mut partial = shipped_network(T12).unwrap();
        partial.palw_certified_successor_v4 = Some(at);
        assert!(network_history(&partial).is_err());
    }

    #[test]
    fn enrollment_writer_pins_survive_reopen_skip_retreat_and_old_receipts() {
        use crate::config::params::OverrideParams;
        let (prior, stage) = crate::palw_tb1::mad2_first::fixture();
        let at = stage.activation_daa;
        let old = (prior.consensus_params_id(), prior.consensus_schedule_id());
        let mut next = prior.clone();
        next.install_mad2_first_activation(stage).unwrap();
        let rows = network_history(&next).unwrap();
        let wire = serde_json::to_vec(&OverrideParams::from(next.clone())).unwrap();
        let restored = prior.override_params(serde_json::from_slice(&wire).unwrap()).unwrap();
        assert_eq!(network_history(&restored).unwrap(), rows);
        let new = (next.consensus_params_id(), next.consensus_schedule_id());
        for daa in [at - 1, at, at + 1, 0, at + 100, at - 1] {
            let expected = if daa < at { old } else { new };
            let (_, params, schedule) = contract_at(&rows, daa).unwrap();
            assert_eq!((params, schedule), expected);
            assert_eq!(restored.consensus_ids_at_role_cut(daa), expected);
            assert_eq!(restored.consensus_ids_at_role_cut(at - 1), old);
        }
        let mut mixed = rows.clone();
        mixed[0].2 = new.1;
        assert!(check_writers(&restored, &mixed).is_err());
    }

    #[test]
    fn selection_preserves_single_id_changes_and_rejects_malformed_chains() {
        let [a, b, c, d] = [1, 2, 3, 4].map(Hash::from_u64_word);
        let rows = [(0, a, b), (10, a, c), (20, d, c)];
        for (daa, i) in [(9, 0), (10, 1), (25, 2), (9, 0), (20, 2), (19, 1), (0, 0)] {
            assert_eq!(contract_at(&rows, daa).unwrap(), rows[i]);
        }
        assert!(contract_at(&[], 0).is_err());
        assert!(contract_at(&rows[1..], 20).is_err());
        for bad in [(10, d, c), (9, d, c), (u64::MAX, d, c), (20, Hash::default(), c), (20, d, Hash::default())] {
            assert!(contract_at(&[rows[0], rows[1], bad], 0).is_err());
        }
    }
}
