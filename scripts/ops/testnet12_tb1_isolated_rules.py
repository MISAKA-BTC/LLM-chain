"""Derive a pinned TB1 descriptor from a private paid genesis inspection.

No credentials, signatures or networking. Only relative timing arrays are
imported from the trial. The isolated predecessor supplies all identities.
"""
from hashlib import sha256
import struct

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


def follow_bytes(text):
    """Match Plan::decode including checked u64 endpoint arithmetic."""
    require(isinstance(text, str) and len(text) == 608, "invalid follow plan length")
    raw = tb.digest(text, 304)
    tag, phase, *words = struct.unpack("<8s37Q", raw)
    require(tag == b"TB1FPL01", "invalid follow plan tag")
    for offset in (0, phase):
        previous = None
        for i in range(0, 36, 12):
            lo, hi, width, marker = words[i:i+4]
            require(0 < lo <= hi and width and marker == 1, "invalid follow window")
            start = max(lo, hi - offset)
            require(previous is None or previous < start, "missing accepting child")
            previous = tb.uint(start + width)
    return raw


# Same ordered extensions as Rules::calendar_id. This is a private
# inspection tool. The public T12 signing contract remains unchanged.
CONTROLS = (
    ("candidate_intent", "intent/v1"),
    ("bounded_role_controls", "funded-controls/v1"),
    ("protected_key_intake", "protected-key-intake/v1"),
    ("shared_job_capacity", "shared-job-capacity/v1"),
)


def isolated_id(rules):
    """Inspection only. Do not change the legacy signing or public review path."""
    if not any(name in rules for name, _ in CONTROLS[2:]) and "edge_commitments" not in rules and "follow_plan" not in rules:
        return gen.rule_id(rules)
    base = dict(rules)
    require(base.get("receipt_calendar") is True and "restart" in base and base["genesis"] != tb.GENESIS,
            "isolated receipt and restart required")
    flags = [base.pop(k, False) for k, _ in CONTROLS]
    require(all(type(v) is bool for v in flags) and all(not b or a for a,b in zip(flags, flags[1:])),
            "missing ROLE protection prerequisite")
    ids = base.pop("edge_commitments", None)
    if "edge_commitments" in rules or "follow_plan" in rules:
        require(isinstance(ids, list) and len(ids) == 3 and all(isinstance(v, str) for v in ids)
                and len(set(ids)) == 3, "expected three distinct isolated service commitments")
    plan = follow_bytes(base.pop("follow_plan")) if "follow_plan" in base else None
    gen.rule_id(base)  # validate the complete original envelope, including restart
    restart = base.pop("restart")
    domain = "MISAKA/TB1/selected-generation/"
    if flags[2]:
        require(all(tb.uint(row[0] + base["max_shift"]) >= 11 for row in base["blue_after_result"]),
                "insufficient protected KEY positions")
    calendar = bytes.fromhex(gen.rule_id(base))
    if ids is not None:
        calendar = tb.hash_bytes(domain + "edges/v1", calendar + b"".join(tb.digest(v, 64) for v in ids))
    if plan is not None:
        calendar = tb.hash_bytes(domain + "follow/v1", calendar + plan)
    for enabled, (_, suffix) in zip(flags, CONTROLS, strict=True):
        if enabled:
            calendar = tb.hash_bytes(domain + suffix, calendar)
    offsets = struct.pack("<3Q", restart["normal_until_offset"], restart["from_offset"], restart["until_offset"])
    return tb.hash_bytes(domain + "restart/v1", calendar + offsets).hex()


def descriptor(summary, manifest_sha256, trial, activation, *, restart=None, edge=None, controls=None):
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
    isolated_id(rules)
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
                        controls={k:rules[k] for k, _ in CONTROLS if k in rules})
    compare(before, result, installed)
    return result


def generation_bytes(generation):
    """Pin both independent activations without reinterpreting old signed inputs."""
    rules = generation['rules']
    if 'firstExecV4Daa' not in generation:
        return canonical(rules)
    at = generation['firstExecV4Daa']
    require(type(at) is int and at == 142 and rules['activation_daa'] == 141
            and rules['genesis'] != tb.GENESIS and rules.get('receipt_calendar') is True
            and all(rules.get(k) for k in ('edge_commitments', 'follow_plan', 'restart')),
            'first EXEC requires fresh private TB1 edge rules')
    return canonical(dict(tb1=rules, first_exec_v4_daa=at))


def compare(summary, rules, installed):
    if "edge_commitments" in rules:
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
    args = parser.parse_args()
    summary = document(args.summary.read_bytes())
    rules = descriptor(summary, args.manifest_sha256, document(args.trial.read_bytes()), args.activation_daa,
                       restart=document(args.restart.read_bytes()) if args.restart else None,
                       edge=document(args.edge.read_bytes()) if args.edge else None,
                       controls=document(args.role_controls.read_bytes()) if args.role_controls else None)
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
