//! Audit an exported selected PALW carriage against its authenticated header root.
//! Arguments: optional audit mode, then --testnet12 or STATE_PARAMS.borsh, then CARRIAGE.borsh EXPECTED_PALW_ROOT.
use std::{
    collections::BTreeSet,
    env,
    fs::File,
    io::{self, BufReader},
};

use kaspa_consensus_core::{
    Hash64,
    palw_model_market_v1::moe3::POSITION_ATOMS_PER_WHOLE,
    palw_state_v2::{PalwStateCarriageV2, PalwStateParamsV2, moe3_order::batch::mdc::MigrationReplay},
    palw_user_views_v1::{palw_bond_key_text_v1, palw_claim_phase_text_v1},
    palw_vesting_v1::PalwVestingLegKindV1,
};
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let vesting_only = args.first().is_some_and(|arg| arg == "--vesting");
    let frozen_only = args.first().is_some_and(|arg| arg == "--frozen-positions");
    let mdc = match args.first().map(String::as_str) {
        Some("--mdc-awards") => Some(0),
        Some("--mdc-history") => Some(1),
        Some("--mdc-compare") => Some(2),
        _ => None,
    };
    let skip = mdc.map_or(usize::from(vesting_only || frozen_only), |n| 1 + n);
    let [params_file, carriage_file, expected_root] = args.get(skip..).unwrap_or_default() else {
        return Err(
            "usage: palw-market-migration-audit [--vesting | --frozen-positions | --mdc-awards | --mdc-history REPLAY.json | --mdc-compare A.json B.json] (--testnet12 | STATE_PARAMS.borsh) CARRIAGE.borsh EXPECTED_PALW_ROOT"
                .into(),
        );
    };
    let root: Hash64 = expected_root.parse()?;
    let carriage: PalwStateCarriageV2 = borsh::from_reader(&mut BufReader::new(File::open(carriage_file)?))?;
    let (lines, holders) = if mdc.is_some() {
        (BTreeSet::new(), Vec::new())
    } else {
        let lines: BTreeSet<_> = carriage
            .classes
            .keys()
            .chain(carriage.model_markets.keys())
            .chain(carriage.model_positions.keys().map(|(line, _)| line))
            .chain(carriage.model_lines.keys())
            .copied()
            .collect();
        let holders: Vec<_> = carriage
            .model_positions
            .iter()
            .map(|(&(line, owner), &units)| {
                json!({
                    "line": line, "legacyOwner": owner, "whole": units.to_string(),
                    "atoms": (u128::from(units) * POSITION_ATOMS_PER_WHOLE).to_string(),
                    "holdingSinceDaa": carriage.model_position_since.get(&(line, owner))
                })
            })
            .collect();
        (lines, holders)
    };
    let state = if params_file == "--testnet12" {
        use kaspa_consensus_core::{
            config::params::Params,
            network::{NetworkId, NetworkType},
            palw_mode_v2::PalwConsensusMode,
        };
        let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            return Err("testnet-12 requires PALW ConsensusV2".into());
        };
        let daa = carriage.last_point.as_ref().ok_or("carriage has no selected block")?.daa_score;
        let weightless = params.palw_uncertified_weightless.is_some_and(|f| f.is_active(daa));
        carriage.into_state_v3(&bundle.state, Some(root), weightless, params.palw_canonical_work_daa())
    } else {
        let params: PalwStateParamsV2 = borsh::from_reader(&mut BufReader::new(File::open(params_file)?))?;
        carriage.into_state(&params, Some(root))
    }
    .map_err(|error| format!("invalid carriage or selected root: {error}"))?;
    let point = state.last_point().ok_or("carriage has no selected block")?;
    if let Some(count) = mdc {
        let route = state.kernel_route_state_v1().ok_or("missing selected kernel route")?;
        let network = Hash64::from_bytes(route.header.policy.network_domain);
        let (digest, summary) = if count > 0 {
            let mut input: MigrationReplay = serde_json::from_reader(BufReader::new(File::open(&args[1])?))?;
            if count == 2 {
                let other = serde_json::from_reader(BufReader::new(File::open(&args[2])?))?;
                input.compare_replay(other)?;
            }
            let opening = input.opening;
            let terms = input.profile.mdc.ok_or("missing MDC profile")?;
            let mainnet_terms = kaspa_consensus_core::palw_state_v2::moe3_order::batch::mdc::Trial::MAINNET_V4;
            let limit = terms.supply_limit;
            let sources = input.sources.len();
            let digest = state.mdc24_migration_digest(input)?;
            let remaining = limit
                .checked_sub(opening.issued_total)
                .and_then(|n| n.checked_sub(opening.outstanding))
                .ok_or("old issues and unpaid debt exceed gross supply limit")?;
            (
                Some(digest),
                Some(json!({
                    "matchesMainnetV4MonetaryTerms":terms == mainnet_terms,
                    "supplyLimitSompi":limit.to_string(), "maturityDaa":terms.maturity_daa,
                    "cutMs":opening.cut_ms, "sourceCount":sources, "issuedSompi":opening.issued_total.to_string(),
                    "issued30dSompi":(opening.issued_total-opening.issued_before_window).to_string(),
                    "reserved30dSompi":opening.reserved_window.to_string(), "outstandingSompi":opening.outstanding.to_string(),
                    "remainingSupplySompi":remaining.to_string(),
                })),
            )
        } else {
            (None, None)
        };
        let awards = state.mdc24_legacy_awards()?;
        let total: u128 = awards.iter().map(|row| u128::from(row.issued_sompi)).sum();
        serde_json::to_writer(
            io::stdout().lock(),
            &json!({
                "version": 1, "network": network, "selectedBlock": point.block, "daa": point.daa_score, "blue": point.blue_score,
                "palwRoot": root, "parentRateClockMs": state.selected_rate_clock_ms()?,
                "retainedAwardSompi": total.to_string(), "retainedAwards": awards,
                "candidateDigest": digest, "replayInputs": count, "opening": summary, "activationAllowed": false, "ledgerWrites": false,
            }),
        )?;
        return Ok(());
    }
    if frozen_only {
        if params_file != "--testnet12" {
            return Err("frozen positions require the T12 profile".into());
        }
        let component = state.t12_frozen_whole_positions_v1()?;
        serde_json::to_writer(
            io::stdout().lock(),
            &json!({
                "version": 1, "selectedBlock": point.block, "daa": point.daa_score, "blue": point.blue_score,
                "palwRoot": root, "frozenWholePositions": component, "rows": holders.len(),
                "activationAllowed": false, "ledgerWrites": false,
            }),
        )?;
        return Ok(());
    }
    if vesting_only {
        // Preserve expiry order, each seat (including repeated payees), and the unowned reserve.
        // Payout payloads and queue keys are not migration authorizations.
        let mut rows = Vec::with_capacity(state.vesting_len());
        let mut total = 0u128;
        for row in state.vesting_iter_by_expiry() {
            if state.vesting_row(&row.claim_id) != Some(row) {
                return Err("vesting claim mismatch".into());
            }
            let mut amount = 0u128;
            let mut legs = Vec::new();
            for leg in row.legs() {
                let kind = match leg.kind {
                    PalwVestingLegKindV1::Producer => "producer",
                    PalwVestingLegKindV1::Seat => "seat",
                    PalwVestingLegKindV1::Reserve => "reserve",
                    PalwVestingLegKindV1::Reporter => return Err("unexpected reporter leg in native vesting row".into()),
                };
                amount = amount.checked_add(leg.amount.into()).ok_or("vesting overflow")?;
                legs.push(json!({
                    "kind": kind, "bond": leg.payee_bond.as_ref().map(palw_bond_key_text_v1),
                    "payout": leg.payee_bond.map(|_| leg.payload), "queueKey": leg.queue_key, "sompi": leg.amount.to_string(),
                }));
            }
            if amount != row.total_sompi_u128() {
                return Err("vesting legs mismatch".into());
            }
            total = total.checked_add(amount).ok_or("vesting sum overflow")?;
            rows.push(json!({
                "claim": row.claim_id, "class": row.class_id, "finalDaa": row.final_daa, "expiryDaa": row.expiry_daa,
                "maturedAt": row.matured_at, "sompi": amount.to_string(), "legs": legs,
            }));
        }
        if rows.len() != state.vesting_len() {
            return Err("vesting expiry index mismatch".into());
        }
        serde_json::to_writer(
            io::stdout().lock(),
            &json!({
                "version": 1, "selectedBlock": point.block, "daa": point.daa_score, "palwRoot": root,
                "liveSompi": total.to_string(), "nativeVesting": rows,
            }),
        )?;
        return Ok(());
    }
    let mut models = Vec::new();
    for line in lines {
        let materialized = state.model_market(&line);
        let amounts = match materialized {
            Some(m) if m.is_open() => Some(
                state
                    .moe3_amounts_from_whole_market(&line)
                    .map_err(|why| format!("{line}: invalid legacy holder or reserve accounting: {why:?}"))?
                    .ok_or("opened market disappeared")?,
            ),
            _ => None,
        };
        if amounts.is_none() && state.model_position_rows_of_line(&line) != 0 {
            return Err(format!("{line}: legacy holdings without an open market").into());
        }
        let class = state.class(&line);
        let pause = state.model_burn_receipt(line);
        models.push(json!({
            "line": line, "artifact": class.map(|c| c.artifact_root),
            "registrantBond": class.and_then(|c| c.registrant_bond).as_ref().map(palw_bond_key_text_v1),
            "materializedWholeMarket": materialized,
            "moe3AlreadyExists": state.moe3_market(line).is_some(),
            "controlStopped": state.common_model_stopped(line),
            "pause": pause.map(|r| json!({"operation": r.operation, "paused": r.paused(), "generation": r.generation()})),
            "convertedAmounts": amounts.map(|a| json!({
                "virtualSompi": a.virtual_cash.to_string(), "realSompi": a.real_cash.to_string(),
                "lockedSeedSompi": a.seed_floor.to_string(), "inventoryAtoms": a.inventory.to_string(),
                "holderAtoms": a.holders.to_string(), "retiredAtoms": a.retired.to_string(), "issuedAtoms": a.issued.to_string(),
            })),
        }));
    }
    let claims: Vec<_> = state
        .claims_iter()
        .map(|(id, c)| {
            let (phase, phase_daa, reason) = palw_claim_phase_text_v1(&c.phase);
            json!({"claim": id, "class": c.class_id, "acceptedBlock": c.accepted_block,
            "acceptedDaa": c.accepted_daa, "phase": phase, "phaseDaa": phase_daa, "reason": reason,
            "bond": palw_bond_key_text_v1(&c.bond), "originalReserved": c.reserved.to_string(),
            "originalEscrowedReward": c.escrowed_reward.to_string(),
            "canChangeLegacyReserve": c.can_change_legacy_reserve(c.class_id)})
        })
        .collect();
    let payouts: Vec<_> = state
        .pending_payouts_iter()
        .map(|(id, p)| {
            json!({
                "key": id, "payee": p.payload, "sompi": p.amount.to_string(),
            })
        })
        .collect();
    serde_json::to_writer(
        io::stdout().lock(),
        &json!({
            "version": 1, "selectedBlock": point.block, "daa": point.daa_score, "palwRoot": root,
            "models": models, "legacyHoldings": holders, "retainedClaims": claims, "queuedNativePayouts": payouts,
        }),
    )?;
    Ok(())
}
