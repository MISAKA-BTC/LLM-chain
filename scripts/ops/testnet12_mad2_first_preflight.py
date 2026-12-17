"""Offline T12 first-enrollment review. Never constructs or approves a profile."""
import argparse
from hashlib import blake2b, sha256
import json
from pathlib import Path
import re

from review_smol_committee_terms import EVIDENCE_WINDOW, SERVICE_DURATION
import testnet12_public_fence_preflight as gate


MAX = 2**64 - 1
STAGE = "palw_mad2_first"
# Offline --check-profile with the pinned original override. See identity147
# in the Dec 17 four-peer evidence. Native validation of the new overlay
# and its other activation points is still required.
PRIOR_IDENTITY = "5de80e64b63572de0cbf1a09679034e3a1765166e8249d3a88f8e29891215bb5"


def document(raw):
    obj = json.loads(raw.decode("utf-8"), object_pairs_hook=gate.unique_object)
    gate.require(isinstance(obj, dict), "expected_object")
    # Also reject NaN and infinities, including numbers that overflow a float.
    json.dumps(obj, allow_nan=False)
    return obj


def network_domain(genesis):
    name = b"testnet-12"
    return blake2b(len(name).to_bytes(8, "little") + name + bytes.fromhex(genesis),
                   key=b"misaka-palw/attempt-v2/network-domain/v1").hexdigest()


def validate_overlay(prior, candidate):
    """Only the standalone addition to the pinned old override is in scope."""
    gate.require(set(candidate) == set(prior) | {STAGE}, "expected_only_first_enrollment_addition")
    old = {k: candidate[k] for k in prior}
    gate.require(json.dumps(old, sort_keys=True) == json.dumps(prior, sort_keys=True),
                 "predecessor_modified")
    stage = candidate[STAGE]
    gate.require(isinstance(stage, dict) and set(stage) == {
        "version", "genesis", "network", "activation_daa", "adoption_anchor", "admission_plan",
        "prior_params_id", "prior_schedule_id", "prior_identity_id"}, "invalid_first_enrollment_fields")
    governance = prior["palw_common_duty"]["model_governance"]
    gate.require(gate.uint(stage["version"]) and stage["version"] == 1
                 and stage["genesis"] == gate.IDENTITY["genesis"]
                 and stage["network"] == network_domain(gate.IDENTITY["genesis"])
                 and stage["admission_plan"] == governance["admission_plan"], "wrong_version_domain_or_plan")
    gate.require(stage["prior_params_id"] == gate.IDENTITY["params"]
                 and stage["prior_schedule_id"] == gate.IDENTITY["schedule"], "wrong_predecessor_ids")
    identity = stage["prior_identity_id"]
    gate.require(isinstance(identity, str) and re.fullmatch("[0-9a-f]{64}", identity)
                 and int(identity, 16), "invalid_identity_encoding")
    gate.require(identity == PRIOR_IDENTITY, "wrong_predecessor_identity")
    anchor = stage["adoption_anchor"]
    gate.require(isinstance(anchor, dict) and set(anchor) == {"block", "daa_score", "blue_score", "palw_state"}
                 and gate.digest64(anchor["block"]) and gate.digest64(anchor["palw_state"])
                 and gate.uint(anchor["blue_score"]) and anchor["blue_score"] < MAX, "invalid_anchor")
    daa = stage["activation_daa"]
    parent = anchor["daa_score"]
    gate.require(gate.uint(daa) and gate.uint(parent)
                 and governance["service_until_exclusive"] <= parent < daa
                 and daa + SERVICE_DURATION + EVIDENCE_WINDOW < MAX, "invalid_first_enrollment_window")


def check_overlay(prior, candidate, tip):
    validate_overlay(prior, candidate)
    stage = candidate[STAGE]
    anchor, daa = stage["adoption_anchor"], stage["activation_daa"]
    parent = anchor["daa_score"]
    # The selected header authenticates the state of its parent, not its own
    # post-state. Even matching the tip coordinates cannot verify the anchor.
    if daa <= tip["daa"]:
        return "activation_not_future_at_capture"
    if anchor["block"] == tip["parent"]:
        return "captured_parent_already_has_a_child"
    if (anchor["block"], parent, anchor["blue_score"]) != (tip["block"], tip["daa"], tip["blue"]):
        return "anchor_does_not_match_captured_tip"
    return "tip_coordinates_only"


def review(profile_raw, live_raw, candidate_raw=None):
    gate.require(sha256(profile_raw).hexdigest() == gate.PROFILE_SHA256, "wrong_old_profile_sha256")
    prior, live = document(profile_raw), document(live_raw)
    gate.require(live.get("admissionCaptureVersion") == 3, "need_v3_parent_observation")
    result = gate.mad2_diagnostic(prior, live)
    first = result["authorityChecks"]["firstEnrollment"]
    status = "no_candidate" if candidate_raw is None else check_overlay(
        prior, document(candidate_raw), live["before"]["checkpoint"])
    blockers = []
    if first["originalTermExpiredAtCommittedParent"] is not True:
        blockers.append("original_expiry_not_observed_at_parent")
    if first["parentHistoryMarkersPresent"] is not False or result["authorityObservation"]["enrolled"]:
        blockers.append("missing_or_used_first_enrollment_history")
    if status != "tip_coordinates_only":
        blockers.append(status)
    blockers.extend(["native_overlay_and_fences_unverified",
                     "prospective_parent_state_and_history_unverified", "crossing_edge_unverified"])
    return dict(diagnosticOnly=True, activationAuthorized=False, enrollmentAuthorized=False,
                captureSha256=sha256(live_raw).hexdigest(), observedAt=result["authorityObservation"]["observedAt"],
                candidateSha256=sha256(candidate_raw).hexdigest() if candidate_raw is not None else None,
                anchorComparison=status, firstEnrollment=first, blockers=blockers,
                predecessorIdentity=PRIOR_IDENTITY, authorityReasons=result["reasons"])


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", type=Path, required=True, help="Pinned original public profile")
    parser.add_argument("--live", type=Path, required=True, help="Saved v3 four-peer admission capture")
    parser.add_argument("--candidate", type=Path, help="Existing unsigned full override, read only")
    args = parser.parse_args(argv)
    try:
        report = review(args.profile.read_bytes(), args.live.read_bytes(),
                        args.candidate.read_bytes() if args.candidate else None)
    except (OSError, ValueError, TypeError, KeyError, IndexError, AttributeError, OverflowError, RecursionError) as exc:
        reason = str(exc) if type(exc) is ValueError and re.fullmatch("[a-z0-9_]+", str(exc)) else "invalid_input"
        print(json.dumps(dict(diagnosticOnly=True, activationAuthorized=False, enrollmentAuthorized=False, error=reason)))
        return 2
    print(json.dumps(report, indent=2, sort_keys=True))
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
