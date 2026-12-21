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


def descriptor(summary, manifest_sha256, trial, activation, *, restart=None):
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
    gen.rule_id(rules)
    _, _, profile, _ = gen.preview.inputs()
    rounds = {name: dict(vssAndFreezeBlue=cuts, releaseFromDaa=lo, deadlineExclusiveDaa=hi)
              for name, cuts, (lo, hi) in zip(gen.PURPOSES, trial["successor"], windows, strict=True)}
    require(rounds["ROLE"]["deadlineExclusiveDaa"] <= service, "outside candidate duty")
    tb.check_public_carriers(profile, dict(rounds=rounds))
    tb.single_assignment_capacity(profile, dict(rounds=rounds, validFromDaa=0, evidenceUntilExclusive=service+144))
    return rules


def compare(summary, rules, installed):
    binding = dict(rules=rules, id=gen.rule_id(rules), inputSha256=sha256(canonical(rules)).hexdigest())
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
    args = parser.parse_args()
    summary = document(args.summary.read_bytes())
    rules = descriptor(summary, args.manifest_sha256, document(args.trial.read_bytes()), args.activation_daa,
                       restart=document(args.restart.read_bytes()) if args.restart else None)
    raw = canonical(rules)
    path = args.out.absolute()
    private_directory(path.parent)
    if args.installed:
        require(path.read_bytes() == raw, "changed descriptor")
        compare(summary, rules, document(args.installed.read_bytes()))
    else:
        retained(path, raw)
    print(canonical(dict(ruleId=gen.rule_id(rules), inputSha256=sha256(raw).hexdigest(),
                         inspected=args.installed is not None, signingAuthorized=False, submitted=False)).decode())


if __name__ == "__main__":
    main()
