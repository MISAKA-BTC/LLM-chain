//! Read-only projection of the ordinary native capacity owners. This is not
//! an admission token: the next Job/lease still uses its normal exact checks.
use super::*;
use crate::palw_tb1::{common_role::handover::generation::shared_job_capacity_at, stage_capacity, winner_capacity::ServiceVector};
use serde_json::{Value, json};

fn resources(value: Resources) -> [String; 6] {
    value.0.map(|n| n.to_string())
}
fn service(value: ServiceVector) -> Value {
    json!({"computeMass": value.compute_mass.to_string(),
        "transientMass": value.transient_mass.to_string(),
        "verificationUnits": value.verification_units.to_string()})
}
fn material_breakdown(
    all: (u128, u128), minimal: (u128, u128), shared: Option<(u128, u64)>,
) -> io::Result<Value> {
    let other = (all.0.checked_sub(minimal.0), all.1.checked_sub(minimal.1));
    let (Some(other_pending), Some(other_assigned)) = other else {
        return Err(invalid("native minimal Court material exceeds its encompassing total"));
    };
    let total = all.0.checked_add(all.1).ok_or_else(|| invalid("native winner material sum overflow"))?;
    let minimal_total = minimal.0.checked_add(minimal.1).ok_or_else(|| invalid("native minimal material sum overflow"))?;
    let mut material = json!({
        "winnerMaterialBytes": {"registered": all.0.to_string(), "assigned": all.1.to_string(), "total": total.to_string()},
        "minimalCourtStockBytes": {"pending": minimal.0.to_string(), "assigned": minimal.1.to_string(), "total": minimal_total.to_string()},
        "otherWinnerMaterialBytes": {"registered": other_pending.to_string(), "assigned": other_assigned.to_string()},
        "otherWinnerMaterialSource": "native total less minimal Court shares; includes legacy winners, permanent faults and signer recovery"
    });
    if let Some((retained, limit)) = shared {
        // The minimal Court shares are already included in the winner total.
        let used = retained.checked_add(total).ok_or_else(|| invalid("native shared Job stock overflow"))?;
        let limit = u128::from(limit);
        material["sharedJobStockBytes"] = json!({
            "tb1AndGc2": retained.to_string(), "winner": total.to_string(),
            "used": used.to_string(), "limit": limit.to_string(),
            "remaining": limit.saturating_sub(used).to_string(), "overage": used.saturating_sub(limit).to_string(),
        });
    }
    Ok(material)
}
fn court(state: &PalwChainStateV2, params: &Params, daa: u64) -> io::Result<Value> {
    let (legacy, marker) = state.fast_court_legacy_service(daa).map_err(invalid)?;
    let (owners, reserved) = state.fast_court_reserved_service()?;
    let material = material_breakdown(
        state.winner_work_material_totals(daa).map_err(invalid)?,
        state.fast_court_reserved_stock()?,
        shared_job_capacity_at(params, daa).then(|| state.fast_job_shared_stock(daa)).transpose()?,
    )?;
    Ok(json!({
        "evaluationDaa": daa,
        "nativeServiceSupply": params.palw_winner_service_capacity_at(daa).map(service),
        "legacyService": service(legacy), "legacyMarkerHeld": marker,
        "minimalReservedOwnerCount": owners, "minimalReservedService": service(reserved),
        "material": material,
        "source": "fast_court_legacy_service / fast_court_reserved_service / winner_work_material_totals / fast_court_reserved_stock",
        "qualification": "All quantities are evaluated over the same retained source state. Elapsed clocks do not release a funded or unresolved native owner. A held legacy marker is not quantified free capacity."
    }))
}
struct CycleUsage {
    view: Value,
    active_signed: Resources,
    closed: u64,
}
fn cycle_usage(state: &PalwChainStateV2) -> io::Result<CycleUsage> {
    let total = stock::total(state)?;
    let mut active_used = 0u64;
    let mut active_signed = Resources([0; 6]);
    let mut leases = Vec::new();
    for row in state.fast_cycle_leases()? {
        let id = row.id();
        let used = retained_stock(state, id)?;
        let protected = super::protected::remaining(state, id)?;
        let remaining = available_retained_stock(state, id)?;
        active_used = active_used.checked_add(used).ok_or_else(|| invalid("native active cycle stock overflow"))?;
        active_signed = add(active_signed, row.lease.resources)?;
        let mut entry = json!({"id": id, "retainedUsedBytes": used.to_string(),
            "protectedRemainingBytes": protected.to_string(), "availableRetainedBytes": remaining.to_string(),
            "signedResources": resources(row.lease.resources)});
        if row.lease.independent() {
            let held = super::super::fast_vss::prepared_stock(state, id)?;
            entry["preparationReservedBytes"] = json!(held.to_string());
            let listing=super::super::moe3_order::batch::venue::supply::reserved_bytes(state,id)?;
            if listing!=0{entry["listingPublicationReservedBytes"]=json!(listing.to_string());}
            entry["nextPreparationFloorBytes"] = json!(super::super::fast_vss::independent_stock_floor().to_string());
        }
        leases.push(entry);
    }
    let closed = total.checked_sub(active_used).ok_or_else(|| invalid("native cycle total is below active retained stock"))?;
    Ok(CycleUsage { active_signed, closed, view: json!({
        "nativeTotalBytes": total.to_string(), "activeUsedBytes": active_used.to_string(),
        "closedRetainedBytes": closed.to_string(),
        "nativeAdmissionMetadataReserveBytes": stock::GLOBAL_OVERHEAD.to_string(),
        "activeSignedResources": resources(active_signed), "activeLeaseCount": leases.len(), "activeLeases": leases,
        "source": "native stock total / fast_cycle_leases / retained_stock / protected::remaining / available_retained_stock",
        "qualification": "Closed rows remain charged. Signed lease stock includes actual rows and protected future Court rows; the native metadata reserve is an admission deduction, not a claim about measured physical file size."
    }) })
}
fn tb1_usage(state: &PalwChainStateV2, params: &Params) -> io::Result<Value> {
    let point = state.last_point().ok_or_else(|| invalid("native capacity review lacks a selected point"))?;
    let bounds = stage_capacity::SelectedPositionBounds {
        blue_min: point.blue_score, blue_max: point.blue_score, daa_min: point.daa_score, daa_max: point.daa_score,
    };
    let mut at = stage_capacity::selected_position_upper_bounds(state, &[bounds])?;
    let current = at.pop().ok_or_else(|| invalid("native TB1 point projection is missing"))?;
    let future_mass = stage_capacity::future_mass_peak(state, point.blue_score, point.daa_score, None)?;
    Ok(json!({
        "installedPartition": params.palw_tb1_stage_capacity_policy().map(|p| resources(p.partition)),
        "maxOpenAssignments": params.palw_tb1_stage_capacity_policy().map(|p| p.max_open_assignments),
        "selectedPointReservationUpperBound": resources(current),
        "remainingFutureMassPeak": future_mass.map(|n| n.to_string()),
        "remainingFutureNonMassPeak": Value::Null,
        "source": "stage_capacity::selected_position_upper_bounds at the exact source point; stage_capacity::future_mass_peak with no proposed reservation",
        "qualification": "Native conservative calendar reservations, including pending cases. Future non-Mass peak is not exposed by this projection. These values are not a global free-capacity quote."
    }))
}
fn schedule_usage(
    params: &Params, native: &dyn ConsensusApi, state: &PalwChainStateV2, daa: u64, cycle: &CycleUsage,
) -> io::Result<Option<Value>> {
    let Some(policy) = params.palw_exec_schedule else { return Ok(None) };
    let point = state.last_point().ok_or_else(|| invalid("native SCHEDULE review lacks selected parent"))?;
    let history = policy.history_stock_bytes().ok_or_else(|| invalid("native SCHEDULE history reservation is invalid"))?;
    let outside = params.palw_tb1_stage_capacity_policy().and_then(|p| p.partition.subtract(policy.schedule_partition));
    let old_duties_fit = outside.map(|remaining| stage_capacity::existing_duties_fit(state, remaining)).transpose()?;
    let mut view = json!({
        "policyId": Params::fast_final600_schedule_id(&policy), "planAnchor": policy.plan_anchor,
        "activationDaa": policy.activation_daa, "activeAtEvaluation": daa >= policy.activation_daa,
        "schedulePartition": resources(policy.schedule_partition), "historyReservationBytes": history.to_string(),
        "legacyTb1PartitionOutsideSchedule": outside.map(resources), "legacyDutiesFitOutsideSchedule": old_duties_fit,
        "planAccounting": Value::Null,
        "source": "actual installed Params.palw_exec_schedule only; no proposed descriptor is used",
        "unavailable": ["SCHEDULE is configured but not active at the candidate DAA"]
    });
    if let Some(rules) = params.palw_tb1_carriage.filter(|r| r.per_edge()) {
        let position = state.tb1_selected_position(params.genesis.hash, rules.id())?;
        view["selectedEdge"] = json!({
            "rulesId":rules.id(), "genesis":params.genesis.hash, "parent":point.block,
            "position":position.to_string(), "next":position.checked_add(1).map(|n| n.to_string()),
            "marketCustodyRequired":rules.version == crate::palw_tb1::carriage::EDGE_MARKET_VERSION,
            "authorization":false
        });
    }
    if daa < policy.activation_daa { return Ok(Some(view)); }
    let plans = if params.resident_service_v3_active_at(daa) {
        SchedulePlan::read_all_resident(native, &policy, point.block)?
    } else {
        if point.block != policy.plan_anchor && !native.is_chain_ancestor_of(policy.plan_anchor, point.block).map_err(io::Error::other)? {
            return Err(invalid("native SCHEDULE anchor is outside the selected history"));
        }
        SchedulePlan::read_all(native, &policy, point.block)?
    };
    if plans.is_empty() {
        view["unavailable"] = json!(["No authenticated SCHEDULE plans; no admission residual is reported"]);
        return Ok(Some(view));
    }
    // Exactly the existing lease-admission projection: history plus each signed
    // plan's retained stock, including the W12 remaining Blue calendar.
    let available = schedule_available(&policy, &plans, params.palw_tb1_carriage.filter(|r| r.per_edge()).map(|_| point.blue_score))?;
    let reserved = policy.schedule_partition.subtract(available).ok_or_else(|| invalid("native SCHEDULE subtraction differs"))?;
    let mut plan_peak = reserved;
    plan_peak.0[5] = plan_peak.0[5].checked_sub(history).ok_or_else(|| invalid("native plan stock is below history reservation"))?;
    let fixed_stock = cycle.closed.checked_add(stock::GLOBAL_OVERHEAD).ok_or_else(|| invalid("native cycle fixed stock overflow"))?;
    let fixed = Resources([0, 0, 0, 0, 0, fixed_stock]);
    let cycle_reserved = add(cycle.active_signed, fixed)?;
    let total_reserved = add(reserved, cycle_reserved)?;
    let residual = available.subtract(cycle_reserved);
    view["planAccounting"] = json!({
        "authenticatedPlanCount": plans.len(), "conservativePlanPeakAndRetainedResources": resources(plan_peak),
        "historyAndPlanReservations": resources(reserved), "remainingAfterHistoryAndPlans": resources(available),
        "activeLeaseSignedReservations": resources(cycle.active_signed),
        "closedLeaseAndMetadataStockBytes": fixed_stock.to_string(),
        "totalAccountedReservations": resources(total_reserved),
        "accountedReservationsFitPartition": residual.is_some(), "arithmeticResidual": residual.map(resources),
        "source": "schedule_available plus the existing fast_cycle_resources_fit deductions",
        "qualification": "Arithmetic under the actual installed policy. An active-lease count limit, overlapping range, owner, signature, Court, source or funding check can still refuse any new lease or Job."
    });
    view["unavailable"] = json!([]);
    Ok(Some(view))
}

/// Call only inside the existing checked native source read. This function
/// neither creates an admission witness nor reads a prospective configuration.
pub fn native_capacity_review_v1(
    params: &Params, native: &dyn ConsensusApi, state: &PalwChainStateV2, candidate_daa: u64,
) -> io::Result<Value> {
    let point = state.last_point().ok_or_else(|| invalid("native capacity review lacks selected source"))?;
    if candidate_daa < point.daa_score { return Err(invalid("native capacity review precedes selected source")); }
    let cycle = cycle_usage(state)?;
    let schedule = schedule_usage(params, native, state, candidate_daa, &cycle)?;
    Ok(json!({
        "schema": "misaka.gc2.native-capacity-usage.v1",
        "sourcePoint": {"block": point.block, "daaScore": point.daa_score, "blueScore": point.blue_score},
        "sourceInnerRoot": state.state_root(), "candidateDaa": candidate_daa,
        "units": {"integerQuantities": "decimal strings", "countsAndClocks": "native integer counts and DAA/blue scores",
            "materialAndStock": "bytes of native retained obligations, not disk free bytes",
            "resourceAxes": ["computeMassPerBlock", "transientMassPerBlock", "verificationUnitsPerBlock", "ioBytesPerBlock", "transportBytesPerBlock", "retainedBytes"],
            "courtService": "native compute Mass, transient Mass and verification units under the retained Court accounting interval"},
        "courtAtSource": court(state, params, point.daa_score)?,
        "courtAtNextCandidate": court(state, params, candidate_daa)?,
        "liveCourtScopes": state.fast_court_scope_review()?,
        "cycleStock": cycle.view, "legacyTb1": tb1_usage(state, params)?, "schedule": schedule,
        "qualification": "One checked source state only. Candidate-DAA accounting does not predict intervening blocks. No hypothetical profile capacity, signing, reservation or admission is performed."
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
    use crate::palw_state_v2::palw_court_capacity_fold_v1::{WINNER_MATERIAL_BYTES, WINNER_SERVICE_WINDOW};

    #[test]
    fn independent_round_capacity_accounts_for_prepared_packets_once() {
        use crate::palw_state_v2::fast_vss;
        use crate::palw_fast_final600::EXECUTION_CYCLE_MS;
        let keys = std::array::from_fn(|i| [1 + i as u8; 2592]);
        let (params, prior, id, extras) = super::super::tests::independent_fixture(keys);
        let mut b = TransitionBuilder::new(&prior, &params, false, false, false, false, &extras);
        let point = PalwBlockContextV2 { block: Hash64::from_u64_word(122), blue_score: 122, daa_score: 122, subsidy: 0 };
        fast_vss::advance(&mut b, &point, 100 * EXECUTION_CYCLE_MS + 10).unwrap();
        let usage = cycle_usage(&b.state).unwrap();
        let lease = &usage.view["activeLeases"][0];
        let read = |name: &str| lease[name].as_str().unwrap().parse::<u64>().unwrap();
        assert_eq!(read("nextPreparationFloorBytes"), fast_vss::independent_stock_floor());
        assert_eq!(read("preparationReservedBytes"), fast_vss::prepared_stock(&b.state, id).unwrap());
        assert!(read("preparationReservedBytes") > 0);
        assert_eq!(read("retainedUsedBytes") + read("protectedRemainingBytes") + read("preparationReservedBytes")
            + read("availableRetainedBytes"), usage.active_signed.0[5]);
    }

    fn legacy_window(first: u64, last: u64, deadline: u64, bytes: u64) -> PalwChainStateV2 {
        let h = Hash64::from_u64_word;
        let reservation = h(501);
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default());
        let window = [WINNER_SERVICE_WINDOW.as_slice(), &deadline.to_be_bytes(), reservation.as_byte_slice()].concat();
        let material = [WINNER_MATERIAL_BYTES.as_slice(), reservation.as_byte_slice()].concat();
        route.aux.insert((TABLE, window), borsh::to_vec(&(first, last)).unwrap());
        route.aux.insert((TABLE, material), borsh::to_vec(&bytes).unwrap());
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route);
        state
    }
    #[test]
    fn capacity_review_keeps_elapsed_legacy_stock_until_original_funded_deadline() {
        let state = legacy_window(5, 9, 18, 123);
        let before = state.kernel_route.clone();
        let params = &crate::config::params::TESTNET_PARAMS;
        let held = court(&state, params, 10).unwrap();
        assert_eq!(held["legacyMarkerHeld"], false);
        assert!(held["material"].get("sharedJobStockBytes").is_none());
        assert_eq!(held["material"]["winnerMaterialBytes"]["registered"], "123");
        assert_eq!(court(&state, params, 18).unwrap()["material"]["winnerMaterialBytes"]["registered"], "123");
        assert_eq!(court(&state, params, 19).unwrap()["material"]["winnerMaterialBytes"]["registered"], "0");
        assert_eq!(state.kernel_route, before);
    }
    #[test]
    fn capacity_review_empty_native_stock_differs_from_malformed_counter() {
        let mut state = PalwChainStateV2::genesis();
        assert_eq!(cycle_usage(&state).unwrap().view["nativeTotalBytes"], "0");
        let h = Hash64::from_u64_word;
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default());
        route.aux.insert((TABLE, b"FastCycle/v1/stock-total".to_vec()), vec![1]);
        state.kernel_route = Some(route);
        let before = state.kernel_route.clone();
        assert!(cycle_usage(&state).is_err());
        assert_eq!(state.kernel_route, before);
    }
    #[test]
    fn shared_job_stock_counts_minimal_once_and_preserves_prior_fields() {
        let old = material_breakdown((10, 20), (3, 5), None).unwrap();
        assert!(old.get("sharedJobStockBytes").is_none());
        for (limit, remaining, overage) in [(38, "1", "0"), (37, "0", "0"), (36, "0", "1")] {
            let mut value = material_breakdown((10, 20), (3, 5), Some((7, limit))).unwrap();
            let shared = value.as_object_mut().unwrap().remove("sharedJobStockBytes").unwrap();
            assert_eq!(value, old);
            assert_eq!(shared, json!({
                "tb1AndGc2": "7", "winner": "30", "used": "37", "limit": limit.to_string(),
                "remaining": remaining, "overage": overage,
            }));
        }
    }
    #[test]
    fn shared_job_stock_preserves_wide_totals_and_rejects_overflow() {
        let max = u128::from(u64::MAX);
        let value = material_breakdown((0, 1), (0, 1), Some((max, u64::MAX))).unwrap();
        let shared = &value["sharedJobStockBytes"];
        assert_eq!(shared["used"], (max + 1).to_string());
        assert_eq!(shared["remaining"], "0");
        assert_eq!(shared["overage"], "1");
        assert!(material_breakdown((1, 0), (0, 0), Some((u128::MAX, u64::MAX))).is_err());
    }
    #[test]
    fn capacity_review_material_subset_and_overflow_fail_instead_of_reporting_free() {
        assert!(material_breakdown((0, 1), (1, 0), None).is_err());
        assert!(material_breakdown((u128::MAX, 1), (0, 0), None).is_err());
        let value = material_breakdown((u128::MAX, 0), (0, 0), None).unwrap();
        assert_eq!(value["winnerMaterialBytes"]["total"], u128::MAX.to_string());
    }
}
