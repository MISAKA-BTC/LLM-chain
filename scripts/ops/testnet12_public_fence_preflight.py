"""Offline diagnostic for the staged public T12 candidate. Never authorizes a cut."""
import argparse
from datetime import datetime
from hashlib import sha256
import json
from pathlib import Path
import re
import sys

PROFILE_SHA256 = "39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9"
BEFORE_SHA256 = "9d5a1bb205c8e88895086b9352da2bad3ce41794473eaced297ad0c052fffb04"
IDENTITY = {
    "genesis": ("a27f8f44fe4d91a5bed940be9dbd6d260ccb95cc00d948b1c08ddb6bd1a5f025"
                "42a6cf35c7a4d959ba4863ac1557861671763e5cc22937c697870283a8ca1f23"),
    "params": "448983ffa0f2894f09516b529a3734fdaeea071d888859185d5a0ef7d146623d",
    "schedule": "771fa22b4d09b7c2d1de5065a973bf7c68645aaa81a38d879cbb9f4eeb551669",
}
OLD_CUT = 24618
ORIGINAL_SERVICE_END = 28714
SERVICE_BOND_SOMPI = 20_165_333_013
SELECTED_CANDIDATE_LEAD_DAA = 100


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def unique_object(pairs):
    obj = dict(pairs)
    require(len(obj) == len(pairs), "duplicate_json_key")
    return obj


def uint(n):
    return type(n) is int and 0 <= n < 2**64


def digest64(value):
    return isinstance(value, str) and re.fullmatch("[0-9a-f]{128}", value) and int(value, 16)


def selected_snapshot(report, *, require_peer_daa=True):
    at = datetime.fromisoformat(report["observedAt"])
    require(at.tzinfo is not None, "missing_timezone")
    cp = report["checkpoint"]
    require(uint(cp["daa"]) and uint(cp["blue"]), "invalid_selected_scores")
    for field in ("block", "parent", "palwCommitment", "utxoCommitment", "parentStateRoot"):
        require(digest64(cp[field]), "invalid_" + field)
    require(cp["block"] != cp["parent"] and cp["parentStateRoot"] == cp["palwCommitment"],
            "checkpoint_root_or_parent_mismatch")
    nodes = report["nodes"]
    require(isinstance(nodes, list) and len(nodes) == 4, "expected_four_nodes")
    for row in [cp, *nodes]:
        require(all(row[k] == value for k, value in IDENTITY.items()), "profile_identity_mismatch")
    peers = {}
    virtual = {}
    for node in nodes:
        peer = node["peer"]
        require(isinstance(peer, str) and peer.strip() and peer not in peers, "invalid_or_duplicate_peer")
        require(uint(node["importEpoch"]), "invalid_import_epoch")
        peers[peer] = node["importEpoch"]
        require(node["sink"] == cp["block"], "sink_mismatch")
        if require_peer_daa:
            require(uint(node.get("selectedDaa")) and node["selectedDaa"] == cp["daa"],
                    "selected_daa_mismatch")
        require(uint(node.get("virtualDaa")) and cp["daa"] <= node["virtualDaa"], "virtual_daa_mismatch")
        virtual[peer] = node["virtualDaa"]
    return at, peers, virtual


def snapshot(report):
    at, peers, virtual = selected_snapshot(report, require_peer_daa=False)
    require(len(set(virtual.values())) == 1, "virtual_daa_mismatch")
    return at, peers, next(iter(virtual.values()))


# Match first_raw, never_enrolled and anchored in palw_state_v2/mad2_first.rs.
# A historical row counts even when its value is empty. The native code
# still owns the activation anchor, predecessor and all enrollment checks.
MAD2_EXACT = {"authority": b"mad2-authority", "registration": b"MAD2/first-registration/v1",
              "boundary": b"MAD2/first-boundary/v1"}
MAD2_PREFIX = {"generation": b"MAD2/generation/", "opening": b"MAD2/generation-keys/",
               "seat": b"MAD2/service-seat/", "due": b"MAD2/service-release/", "activity": b"MAD2/member-activity/"}


def history_counts(rows):
    counts = {label: int(key in rows) for label, key in MAD2_EXACT.items()}
    counts.update({label: sum(key.startswith(prefix) for key in rows) for label, prefix in MAD2_PREFIX.items()})
    return counts


def parent_history(row, cp):
    if "mad2History" not in row:
        return None
    counts = row["mad2History"]
    require(isinstance(counts, dict) and set(counts) == MAD2_EXACT.keys() | MAD2_PREFIX.keys()
            and all(uint(n) for n in counts.values()) and all(counts[k] <= 1 for k in MAD2_EXACT)
            and sum(counts.values()) <= row["count"], "invalid_mad2_history_counts")
    return dict(parent=cp["parent"], stateRoot=cp["parentStateRoot"], counts=counts,
                markersPresent=any(counts.values()), enrollmentEligibilityProven=False)


def committed_parent_scores(row, capture):
    """Compare four selected parent headers with both child carriage reads."""
    point = row.get("selectedParent")
    require(isinstance(point, dict) and uint(point.get("daa")) and uint(point.get("blue")),
            "missing_mad2_parent_scores")
    for sample in (capture["before"], capture["after"]):
        cp = sample["checkpoint"]
        require(point.get("block") == cp["parent"] and uint(cp.get("parentDaa"))
                and point["daa"] == cp["parentDaa"] <= cp["daa"] and point["blue"] < cp["blue"]
                and all(uint(n.get("selectedDaa")) and n["selectedDaa"] == cp["daa"] for n in sample["nodes"]),
                "mad2_parent_header_mismatch")
    return dict(daa=point["daa"], blue=point["blue"])


def check_committee(live, cp, reasons):
    facts = live["committedParent"]
    require(isinstance(facts, list) and len(facts) == 4, "expected_four_parent_views")
    require(len({json.dumps(row, sort_keys=True, allow_nan=False) for row in facts}) == 1,
            "parent_views_disagree")
    row = facts[0]
    require(uint(row["count"]) and row["count"] > 0, "missing_committed_rows")
    view = row["committee"]
    require(view["network"] == "testnet-12" and all(uint(view[k]) for k in
            ("nowDaa", "selectedTipBlueScore", "commonRolesActivationDaa")) and view["commonRolesActivationDaa"] == OLD_CUT
            and view["selectedTip"] == cp["block"] and view["selectedTipBlueScore"] == cp["blue"]
            and view["nowDaa"] == cp["daa"], "committee_checkpoint_mismatch")
    recovery = recovery_observation(view["initialRecovery"])
    if recovery == "legacy_receipt_observed":
        reasons.append("common_recovery_receipt_missing")
    elif recovery != "common_receipt_observed":
        reasons.append("initial_recovery_not_authorized")
    if row["round"] is None:
        reasons.append("current_handover_missing")
    else:
        require(digest64(row["round"]) and digest64(row["assignment"]) and uint(row["epoch"]),
                "invalid_handover")
    if row.get("freezePresent") is not True or row.get("selected") is not True:
        reasons.append("selected_freeze_missing")
    if not digest64(row.get("successor")) or row["successor"] == row.get("assignment") or (
            row.get("keys") != [] or row.get("keyPoints") != [] or row.get("consents") != [] or row.get("commitments") != []):
        reasons.append("unsigned_successor_unconfirmed")
    return row


def validate_model_ids(ids):
    require(isinstance(ids, list) and ids and all(digest64(k) for k in ids)
            and len(set(ids)) == len(ids), "invalid_or_duplicate_model_id")


def check_authority_receipt(mad):
    # The RPC serializes AdmissionAuthorityReceipt, not the service ledger.
    enrolled, receipt = mad["authorityEnrolled"], mad["authority"]
    require(type(enrolled) is bool and enrolled == (receipt is not None), "authority_enrollment_unavailable")
    if enrolled:
        require(isinstance(receipt, dict) and uint(receipt.get("version"))
                and all(digest64(receipt.get(k)) for k in ("block", "rosterMarker", "policy")),
                "invalid_mad2_authority_receipt")


def recovery_observation(receipt):
    # getPalwFenceSchedule distinguishes a missing receipt from a failed read.
    # Neither an earlier profile nor a TB1 receipt confers MAD2 authority.
    require(isinstance(receipt, dict), "invalid_tb1_recovery")
    state = receipt.get("state")
    if state in ("absent", "unavailable", "inactive"):
        require(set(receipt) == {"state"}, "invalid_tb1_recovery")
        return state
    require(state == "authorized" and all(digest64(receipt.get(k)) for k in
            ("authorizationBlock", "stableAnchor", "suite", "roster")), "invalid_tb1_recovery")
    # Check only the RPC shape and schedule bounds. The selected chain validates
    # policy, commitments and eligibility. This reader never authorizes recovery.
    if "profile" not in receipt:
        rounds = receipt.get("rounds")
        require(digest64(receipt.get("successorPlanId")) and digest64(receipt.get("roundsCommitment"))
                and isinstance(rounds, list) and len(rounds) == 3, "invalid_tb1_recovery")
        for row, purpose in zip(rounds, ("EXEC", "PANEL", "ROLE")):
            require(isinstance(row, dict) and row.get("purpose") == purpose, "invalid_tb1_recovery")
            blue = row.get("vssAndFreezeBlue")
            start, end = row.get("releaseFromDaa"), row.get("deadlineExclusiveDaa")
            require(digest64(row.get("roundRef")) and digest64(row.get("freezePolicy"))
                    and uint(start) and uint(end) and start < end
                    and isinstance(blue, list) and len(blue) == 6 and all(uint(n) for n in blue)
                    and all(a < b for a, b in zip(blue, blue[1:])), "invalid_tb1_recovery")
        return "legacy_receipt_observed"
    require(receipt["profile"] == "commonBondDuties" and uint(receipt.get("generation"))
            and receipt["generation"] == 1 and digest64(receipt.get("assignment")), "invalid_tb1_recovery")
    return "common_receipt_observed"


def model_summary(ids, readings, mad):
    """Keep a missing field distinct from no effective vote (null) and a NO vote."""
    validate_model_ids(ids)
    require(isinstance(readings, dict) and set(readings) == set(ids), "model_set_changed")
    result = {}
    for key in ids:
        row = readings[key]
        require(isinstance(row, dict), "invalid_model_read")
        if row in ({"status": "unavailable"}, {"status": "not_found"}):
            result[key] = row
            continue
        check_authority_receipt(row)
        require(uint(row["selectedDaa"]) and uint(row["nowDaa"])
                and all(row[k] == mad[k] for k in ("kind", "selectedBlock", "selectedDaa", "nowDaa",
                                              "authorityEnrolled", "authority"))
                and row["authorityEnrolled"] is mad["authorityEnrolled"]
                and row["model"]["model"] == key, "model_point_or_authority_mismatch")
        model = row["model"]
        values = {}
        for field in ("effectiveAdmissionYes", "miningAuthorized"):
            if field in model:
                value = model[field]
                require(type(value) is bool or (field == "effectiveAdmissionYes" and value is None),
                        "invalid_model_admission_value")
                values[field] = value
        result[key] = dict(status="observed" if len(values) == 2 else "incomplete", **values)
    return result


def authority_summary(capture, identity, not_before, until, reasons):
    # This is a separate observation. Never join UTXO eligibility or a vote
    # to the older checkpoint, even if both observations have identical peers.
    start, peers, virtual = snapshot(capture["before"])
    end, after_peers, final_virtual = snapshot(capture["after"])
    cp = capture["before"]["checkpoint"]
    require(capture["diagnosticOnly"] is True and start >= not_before and end >= start
            and virtual == final_virtual and peers == identity == after_peers
            and cp == capture["after"]["checkpoint"], "authority_capture_changed")
    views = capture["views"]
    require(len(views) == 4 and len({json.dumps(v, sort_keys=True, allow_nan=False) for v in views}) == 1,
            "authority_views_disagree")
    view = views[0]
    version = capture.get("admissionCaptureVersion", 1)
    require(uint(version) and version in (1, 2, 3), "unsupported_admission_capture")
    if version >= 2:
        require("modelIds" in capture and "mad2Funding" in view and "committedParent" in capture,
                "missing_service_funding_or_history")
    tb1, mad = view["tb1"], view["mad2"]
    # palw_next_block_daa_for_reads prices admission at the next possible block.
    next_daa = max(virtual, min(cp["daa"] + 1, 2**64 - 1))
    require(all(uint(v) for v in (tb1["nowDaa"], tb1["commonRolesActivationDaa"], mad["selectedDaa"], mad["nowDaa"]))
            and tb1["nowDaa"] == mad["selectedDaa"] == cp["daa"] and mad["nowDaa"] == next_daa
            and tb1["selectedTip"] == mad["selectedBlock"] == cp["block"]
            and tb1["commonRolesActivationDaa"] == OLD_CUT and tb1["timingInput"] == "verified_plan"
            and mad["kind"] == "palwMad2Admission", "authority_tip_or_plan_mismatch")
    check_authority_receipt(mad)
    # This describes only the pinned original service term. The absence of a
    # current authority cannot establish eligibility for a first-enrollment fence.
    if mad["authorityEnrolled"]:
        enrollment = "authority_present"
    elif next_daa >= until:
        enrollment = "original_term_closed_unenrolled"
        reasons.append("no_mad2_authority_before_original_expiry")
    else:
        enrollment = "original_term_not_expired_unenrolled"
    probes, matches = {}, {}
    exposures = ["1", "100000000"]
    if "additionalExposureSompi" in capture:
        diagnostic = capture["additionalExposureSompi"]
        require(uint(diagnostic) and diagnostic > 0 and str(diagnostic) in view, "invalid_additional_exposure")
        exposures.append(str(diagnostic))
    for exposure in exposures:
        entry = view[exposure]
        if "modelIds" in capture:
            require(entry["point"] == cp["block"] and uint(entry["nowDaa"]) and entry["nowDaa"] == cp["daa"]
                    and uint(entry["exposureSompi"]) and entry["exposureSompi"] == int(exposure),
                    "candidate_capture_mismatch")
        require(entry["active"] is True and uint(entry["seats"]) and entry["seats"] <= 4096
                and re.fullmatch("[0-9a-f]{64}", entry["digest"]), "invalid_candidate_probe")
        probes[exposure] = entry["seats"]
        if "matchingProvisionalSeats" in entry:
            seats = entry["matchingProvisionalSeats"]
            require(all(uint(i) and i < 4 for i in seats) and len(set(seats)) == len(seats) <= entry["seats"],
                    "invalid_provisional_seats")
            matches[exposure] = sorted(seats)
    extra = {}
    if "modelIds" in capture or "modelAdmissions" in view:
        require(until == ORIGINAL_SERVICE_END and capture.get("additionalExposureSompi") == SERVICE_BOND_SOMPI,
                "wrong_original_service_terms")
        models = model_summary(capture["modelIds"], view["modelAdmissions"], mad)
        if any(item["status"] != "observed" for item in models.values()):
            reasons.append("incomplete_model_admission_observation")
        extra = dict(originalTermExpiredAtNextDaa=next_daa >= until,
                     originalTermExpiredAtSelectedDaa=cp['daa'] >= until,
                     originalEnrollmentBlocker=("authority_present" if mad["authorityEnrolled"] else
                                                "original_service_term_expired" if next_daa >= until else None),
                     serviceBondSompi=SERVICE_BOND_SOMPI,
                     candidatesAtServiceBond=probes[str(SERVICE_BOND_SOMPI)], modelAdmissions=models)
        if "mad2Funding" in view:
            from testnet12_mad2_funding import review
            extra["mad2Funding"] = review(view["mad2Funding"], view[str(SERVICE_BOND_SOMPI)], cp, virtual, OLD_CUT, reasons)
    if "modelIds" in capture and "committedParent" in capture:
        parent = check_committee(capture, cp, [])
        history = parent_history(parent, cp)
        require(version == 1 or history is not None, "missing_service_funding_or_history")
        if history is not None:
            if version == 3:
                history.update(committed_parent_scores(parent, capture))
            extra["parentMad2History"] = history
            if history["markersPresent"] and not mad["authorityEnrolled"]:
                reasons.append("parent_mad2_history_requires_review")
    return dict(observedAt=end.isoformat(), block=cp["block"], daa=cp["daa"], virtualDaa=virtual,
                nextDaa=next_daa, recovery=tb1["initialRecovery"]["state"], enrolled=mad["authorityEnrolled"],
                originalServiceUntilExclusive=until, originalEnrollmentStatus=enrollment,
                candidateCountsByExposureSompi=probes, matchedProvisionalSeats=matches, candidateSelectionProven=False,
                **extra)


def mad2_diagnostic(profile, live):
    """Read the original service terms without selecting any activation height."""
    duty = profile["palw_common_duty"]
    governance = duty["model_governance"]
    require(duty["recovery_daa"] == duty["winner_registration_daa"] == governance["activation_daa"] == OLD_CUT
            and governance["service_bond_sompi"] == SERVICE_BOND_SOMPI and "modelIds" in live,
            "wrong_mad2_profile_or_capture")
    start, peers, _ = snapshot(live["before"])
    reasons = []
    require("committedParent" in live, "missing_committee_observation")
    parent = check_committee(live, live["before"]["checkpoint"], [])
    summary = authority_summary(live, peers, start, governance["service_until_exclusive"], reasons)
    # Compare the two independent reads as JSON: True is not generation 1.
    recovery = parent["committee"]["initialRecovery"]
    require(json.dumps(recovery, sort_keys=True, allow_nan=False) ==
            json.dumps(live["views"][0]["tb1"]["initialRecovery"], sort_keys=True, allow_nan=False),
            "committee_recovery_mismatch")
    require(json.dumps(live.get("authorityObservation", summary), sort_keys=True, allow_nan=False) ==
            json.dumps(summary, sort_keys=True, allow_nan=False) and live.get("reasons", reasons) == reasons,
            "mad2_summary_changed")
    # Preserve the existing capture schema. These are derived at review
    # time so a v1/v2 capture with a stored summary can still be replayed.
    receipt = live["views"][0]["mad2"]["authority"]
    models = summary["modelAdmissions"]
    history = summary.get("parentMad2History", {})
    # A historical parent cannot authenticate a future activation. The
    # original term must have ended at that parent, not merely at nextDaa.
    expired = history["daa"] >= ORIGINAL_SERVICE_END if "daa" in history else None
    first = dict(originalTermExpiredAtCommittedParent=expired,
                 parentHistoryMarkersPresent=history.get("markersPresent"),
                 crossingParentVerified=False, enrollmentEligibilityProven=False)
    checks = dict(tb1InitialRecovery=recovery_observation(recovery),
                  firstEnrollment=first,
                  matchesConfiguredPolicy=None if receipt is None else receipt["policy"] == governance["policy_id"],
                  currentServiceTermVerified=False, producerEligibilityVerified=False,
                  effectiveYes=sum(row.get("effectiveAdmissionYes") is True for row in models.values()),
                  miningAuthorized=sum(row.get("miningAuthorized") is True for row in models.values()),
                  incompleteModels=sum(row["status"] != "observed" for row in models.values()))
    return dict(authorityObservation=summary, authorityChecks=checks, reasons=reasons)


def diagnose(profile, before, live, authority=None):
    duty = profile["palw_common_duty"]
    require(duty["recovery_daa"] == duty["winner_registration_daa"] == OLD_CUT, "wrong_old_cut")
    origin, fleet, base = snapshot(before)
    require(before["checkpoint"]["daa"] == 29212 and base == 29213, "wrong_candidate_origin")
    candidate = base + 200
    require(live["diagnosticOnly"] is True, "expected_diagnostic_observation")
    start, peers, virtual = snapshot(live["before"])
    end, final_peers, final_virtual = snapshot(live["after"])
    cp = live["before"]["checkpoint"]
    require(origin <= start <= end and base <= virtual <= final_virtual, "observation_regressed")
    require(fleet == peers == final_peers, "fleet_or_import_changed")
    require(cp == live["after"]["checkpoint"], "checkpoint_changed")
    reasons = []
    if final_virtual >= candidate:
        reasons.append("candidate_reached_reobserve_and_redecide")
    row = check_committee(live, cp, reasons)
    until = duty["model_governance"]["service_until_exclusive"]
    if cp["daa"] >= until:
        reasons.append("legacy_mad2_service_expired")
    elif candidate >= until:
        reasons.append("legacy_mad2_service_expires_before_cut")

    # RFC-Public-T12-Staged-Cutover, serial worst case on this pinned profile.
    # These lower bounds do not set deadlines or imply available shared supply.
    clock, local, split = duty["court_clock"], duty["local_evidence"], duty["split_filing"]
    period, width = 4, 180
    span = period * width
    cases = local["concurrent_cases"]
    fragments = (split["witness_bytes"] + split["chunk_bytes"] - 1) // split["chunk_bytes"]
    counts = dict(data=2 * cases * local["openings_per_case"],
                  filing=cases * (local["parameter_pieces_per_case"] + 1) + split["cases_per_claim"] * fragments,
                  adjudication=cases + split["cases_per_claim"])
    court = {}
    for phase, minimum in (("inclusion", span), ("daa_per_service_unit", span + duty["supplier_attribution"]["inclusion_delay_daa"])):
        court[phase] = dict(legacyDaa=clock[phase], lowerBoundDaa=minimum)
        if clock[phase] < minimum:
            reasons.append("legacy_court_" + phase + "_insufficient")
    for phase, opportunities in counts.items():
        window = clock[phase]
        minimum = opportunities * span + width - 1
        court[phase] = dict(legacyDaa=window, serialOpportunities=opportunities, lowerBoundDaa=minimum)
        if window < minimum:
            reasons.append("legacy_court_" + phase + "_insufficient")
    # The observer exports a selected snapshot, not ancestry or the native activation edge.
    reasons.extend(["activation_parent_unverified", "public_supply_and_cycle_unverified",
                    "activation_descriptor_unset"])
    if authority is None and "views" in live:
        authority = live
    summary = authority_summary(authority, fleet, start if authority is live else end, until, reasons) if authority is not None else None
    if summary and summary["virtualDaa"] >= candidate > final_virtual:
        reasons.append("candidate_reached_reobserve_and_redecide")
    return dict(candidateDaa=candidate, originVirtualDaa=base, observedAt=end.isoformat(), authorityObservation=summary,
                selectedCheckpoint=cp, virtualDaa=final_virtual, serviceUntilExclusive=until,
                committedView=row, court=court, reasons=reasons)


def pq_candidate(profile, live):
    """Freeze a diagnostic +200 observation. It cannot identify the future crossing parent."""
    duty = profile["palw_common_duty"]
    require(duty["recovery_daa"] == duty["winner_registration_daa"] == OLD_CUT, "wrong_old_cut")
    start, peers, base = snapshot(live["before"])
    end, final_peers, final_daa = snapshot(live["after"])
    cp = live["before"]["checkpoint"]
    require(live["diagnosticOnly"] is True and start <= end and cp == live["after"]["checkpoint"]
            and peers == final_peers and base == final_daa, "pq_observation_changed")
    require(OLD_CUT <= cp["daa"] and base + 200 < 2**64 - 1, "invalid_pq_candidate_height")
    legacy = []
    row = check_committee(live, cp, legacy)
    until = duty["model_governance"]["service_until_exclusive"]
    observation = authority_summary(live, peers, start, until, legacy)
    require(observation["recovery"] == row["committee"]["initialRecovery"]["state"],
            "recovery_observations_disagree")
    # In particular, neither the old MAD2 authority nor the current selected
    # block can stand in for the PQ recovery roster or the actual transition.
    return dict(candidateDaa=base + 200, originVirtualDaa=base, observedAt=end.isoformat(),
                selectedCheckpoint=cp, authorityObservation=observation, legacyFindings=legacy,
                activationParent=None, activationDescriptor=None,
                reasons=["pq_activation_descriptor_unverified", "pq_crossing_parent_unverified",
                         "pq_migration_and_order_drain_unverified", "pq_recovery_and_capacity_unverified",
                         "pq_release_acceptance_unverified"])


def _selected_target(profile, live, scope):
    """Compute a target only. A selected checkpoint is not an activation anchor."""
    duty = profile["palw_common_duty"]
    require(duty["recovery_daa"] == duty["winner_registration_daa"] == OLD_CUT, "wrong_old_cut")
    start, peers, virtual_before = selected_snapshot(live["before"])
    end, final_peers, virtual_after = selected_snapshot(live["after"])
    cp = live["before"]["checkpoint"]
    require(live["diagnosticOnly"] is True and start <= end and cp == live["after"]["checkpoint"]
            and peers == final_peers, f"{scope}_selected_observation_changed")
    candidate = cp["daa"] + SELECTED_CANDIDATE_LEAD_DAA
    require(OLD_CUT <= cp["daa"] and candidate < 2**64 - 1, f"invalid_{scope}_candidate_height")
    return dict(candidateDaa=candidate, originSelectedDaa=cp["daa"], leadDaa=SELECTED_CANDIDATE_LEAD_DAA,
                candidateBasis="selected_daa", candidateOnly=True, observedAt=end.isoformat(),
                selectedCheckpoint=cp, virtualDaaBeforeByPeer=virtual_before, virtualDaaAfterByPeer=virtual_after,
                activationParent=None, activationDescriptor=None)


def release_selected_candidate(profile, live):
    """Ordinary binary cutover only. Do not select any consensus rule."""
    return dict(_selected_target(profile, live, "release"), scope="ordinary_release",
                deploymentAuthorized=False, activationAllowed=False,
                reasons=["release_acceptance_unverified", "deployment_approval_unverified"])


def pq_selected_candidate(profile, live):
    return dict(_selected_target(profile, live, "pq"),
                reasons=["pq_activation_descriptor_unverified", "pq_crossing_parent_unverified",
                         "pq_migration_and_order_drain_unverified", "pq_recovery_and_capacity_unverified",
                         "pq_release_acceptance_unverified"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", type=Path, required=True)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--before", type=Path)
    mode.add_argument("--pq-200", action="store_true", help="Review the historical virtual-DAA +200 observation")
    mode.add_argument("--release-100", action="store_true", help="Ordinary update target from four peers, selected DAA +100")
    mode.add_argument("--pq-100", action="store_true", help="Separate PQ diagnostic, selected DAA +100")
    mode.add_argument("--mad2", action="store_true", help="Inspect a four-node --model-id capture only")
    parser.add_argument("--live", type=Path, required=True)
    parser.add_argument("--authority", type=Path)
    args = parser.parse_args()
    if args.pq_200 and args.authority is not None:
        parser.error("--pq-200 requires authority data from the same capture")
    if args.release_100 and args.authority is not None:
        parser.error("--release-100 uses only the original profile and four-peer observation")
    if args.pq_100 and args.authority is not None:
        parser.error("--pq-100 requires the four-node selected-only capture")
    if args.mad2 and args.authority is not None:
        parser.error("--mad2 requires all observations in --live")
    paths = {k: v for k, v in vars(args).items() if isinstance(v, Path)}
    result = dict(diagnosticOnly=True, activationAllowed=False, sha256={})
    try:
        documents = {}
        for name, path in paths.items():
            raw = path.read_bytes()
            fingerprint = sha256(raw).hexdigest()
            result["sha256"][name] = fingerprint
            expected = {"profile": PROFILE_SHA256, "before": BEFORE_SHA256}.get(name)
            require(expected is None or fingerprint == expected, name + "_sha256_mismatch")
            documents[name] = json.loads(raw, object_pairs_hook=unique_object)
        diagnostic = diagnose
        if args.pq_200:
            diagnostic = pq_candidate
        if args.release_100:
            diagnostic = release_selected_candidate
        if args.pq_100:
            diagnostic = pq_selected_candidate
        if args.mad2:
            diagnostic = mad2_diagnostic
        result.update(diagnostic(**documents), status="blocked")
        output = json.dumps(result, sort_keys=True, allow_nan=False)
    except (OSError, KeyError, TypeError, ValueError, AttributeError, RecursionError) as error:
        print(json.dumps(dict(diagnosticOnly=True, activationAllowed=False, status="invalid_evidence",
                              reasons=[str(error)], sha256=result["sha256"])))
        return 2
    print(output)
    return 1


if __name__ == "__main__":
    sys.exit(main())
