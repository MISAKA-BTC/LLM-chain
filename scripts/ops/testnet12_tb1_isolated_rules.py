"""Derive a pinned TB1 descriptor from a private paid genesis inspection.

No credentials, signatures or networking. Only relative timing arrays are
imported from the trial. The isolated predecessor supplies all identities.
"""
from hashlib import sha256

import testnet12_tb1_generation as gen
from testnet12_mad2_payments import canonical, document, private_directory, retained
from testnet12_public_fence_preflight import require

tb = gen.tb


def candidate_trial(record):
    """Accept a relative trial or a complete unsigned common-search witness."""
    if "candidate" not in record:
        return record
    require(record.get("stop") == "witness" and isinstance(record["candidate"], dict)
            and all(record.get(key) is False for key in (
                "accepted", "signingAuthorized", "publicTimingConfirmed", "nativeAdmissionConfirmed",
            )), "expected an unsigned common-search witness")
    return record["candidate"]


# Shared with the ordinary launch reader; no dependency on the public
# signing or publication flow when decoding a private descriptor.
CONTROLS = tb.ISOLATED_CONTROLS
follow_bytes = tb.isolated_follow_bytes
isolated_id = tb.isolated_generation_rule_id
generation_bytes = tb.isolated_generation_bytes


def descriptor(summary, manifest_sha256, trial, activation, *, restart=None, edge=None, controls=None, succession=None):
    trial = candidate_trial(trial)
    tb.digest(manifest_sha256, 32)
    require(summary["network"] == "devnet-1" and summary["genesis"] != tb.GENESIS
            and summary["predecessorPlan"] != tb.PREDECESSOR and summary["manifestSha256"] == manifest_sha256
            and summary["capacityPolicy"] == tb.ADOPTED_STAGE_POLICY_ID
            and summary["shortCourtProfile"] is False and summary["build"]["privateIntegrationConfig"] is True
            and "tb1Generation" not in summary and tb.uint(summary["recoveryDaa"]) < tb.uint(activation) < 2**64-1,
            "expected an unmodified ordinary paid devnet predecessor")
    tb.digest(summary["predecessorPlan"], 64)
    windows = trial.get("successor_windows", trial["windows"])
    service = tb.uint(trial.get("service", 368))
    require(16 < service <= 368 and tb.uint(trial["windows"][-1][-1]) <= service, "outside initial duty")
    rules = dict(genesis=summary["genesis"], prior_params=summary["consensusParamsId"],
                 prior_schedule=summary["consensusScheduleId"], activation_daa=activation,
                 blue_after_result=trial["successor"], daa_after_start=windows, max_shift=15)
    if restart is not None:
        rules.update(receipt_calendar=True, restart=restart)
    if edge is not None:
        tb.fields(edge, "edge_commitments follow_plan")
        rules.update(edge)
    if controls is not None:
        require(type(controls) is dict and set(controls) <= {k for k, _ in CONTROLS}, "unexpected ROLE control")
        rules.update(controls)
    if succession is not None:
        rules["succession"] = succession
    isolated_id(rules)
    tb.check_role_release_order(rules, summary.get("commonRoleReleaseV2"))
    _, _, profile, _ = gen.preview.inputs()
    rounds = {name: dict(vssAndFreezeBlue=cuts, releaseFromDaa=lo, deadlineExclusiveDaa=hi)
              for name, cuts, (lo, hi) in zip(gen.PURPOSES, trial["successor"], windows, strict=True)}
    require(rounds["ROLE"]["deadlineExclusiveDaa"] <= service, "outside candidate duty")
    tb.check_public_carriers(profile, dict(rounds=rounds))
    tb.single_assignment_capacity(profile, dict(rounds=rounds, validFromDaa=0, evidenceUntilExclusive=service+144))
    return rules


def reproduce(before, pin, trial, installed):
    """Recreate the outer descriptor on every isolated consumer."""
    rules = installed['tb1Generation']['rules']
    edge = None
    if 'edge_commitments' in rules or 'follow_plan' in rules:
        require('edge_commitments' in rules and 'follow_plan' in rules, "incomplete selected calendar")
        edge = {key: rules[key] for key in ('edge_commitments', 'follow_plan')}
    result = descriptor(before, pin, trial, rules['activation_daa'], restart=rules.get('restart'), edge=edge,
                        controls={k:rules[k] for k, _ in CONTROLS if k in rules}, succession=rules.get("succession"))
    compare(before, result, installed)
    return result


def compare(summary, rules, installed):
    tb.check_role_release_order(rules, summary.get("commonRoleReleaseV2"))
    if "edge_commitments" in rules or "succession" in rules:
        require(summary["network"] == "devnet-1" and summary["build"]["privateIntegrationConfig"] is True
                and summary["genesis"] == rules["genesis"] and summary["shortCourtProfile"] is False
                and rules["prior_params"] == summary["consensusParamsId"]
                and rules["prior_schedule"] == summary["consensusScheduleId"], "wrong edge predecessor")
    binding = dict(rules=rules, id=isolated_id(rules))
    if 'firstExecV4Daa' in installed['tb1Generation']:
        binding['firstExecV4Daa'] = installed['tb1Generation']['firstExecV4Daa']
    binding['inputSha256'] = sha256(generation_bytes(binding)).hexdigest()
    expected = dict(summary, tb1Generation=binding)
    for field in ("consensusParamsId", "consensusScheduleId"):
        tb.digest(installed[field], 32)
        require(installed[field] != expected[field], "unchanged isolated activation")
        expected[field] = installed[field]
    require(canonical(expected) == canonical(installed), "different isolated deployment or rules")


def main():
    import argparse
    from pathlib import Path
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--summary", type=Path, required=True)
    parser.add_argument("--trial", type=Path, required=True, help="relative trial or unsigned common-search JSON")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--manifest-sha256", required=True)
    parser.add_argument("--activation-daa", type=int, required=True)
    parser.add_argument("--installed", type=Path)
    parser.add_argument("--restart", type=Path, help="private receipt calendar and explicit three-offset restart JSON")
    parser.add_argument("--edge", type=Path, help="unsigned private service commitments and TB1FPL01 plan")
    parser.add_argument("--role-controls", type=Path, help="explicit isolated ROLE control flags in JSON")
    parser.add_argument("--succession", type=Path, help="isolated paired and return schedule in JSON")
    args = parser.parse_args()
    summary = document(args.summary.read_bytes())
    rules = descriptor(summary, args.manifest_sha256, document(args.trial.read_bytes()), args.activation_daa,
                       restart=document(args.restart.read_bytes()) if args.restart else None,
                       edge=document(args.edge.read_bytes()) if args.edge else None,
                       controls=document(args.role_controls.read_bytes()) if args.role_controls else None,
                       succession=document(args.succession.read_bytes()) if args.succession else None)
    raw = canonical(rules)
    path = args.out.absolute()
    private_directory(path.parent)
    if args.installed:
        require(path.read_bytes() == raw, "changed descriptor")
        compare(summary, rules, document(args.installed.read_bytes()))
    else:
        retained(path, raw)
    print(canonical(dict(ruleId=isolated_id(rules), inputSha256=sha256(raw).hexdigest(),
                         inspected=args.installed is not None, signingAuthorized=False, submitted=False)).decode())


if __name__ == "__main__":
    main()
