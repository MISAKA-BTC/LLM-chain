"""Derive a pinned TB1 descriptor from a private paid genesis inspection.

No credentials, signatures or networking. Only relative timing arrays are
imported from the trial. The isolated predecessor supplies all identities.
"""
from hashlib import sha256

import testnet12_tb1_generation as gen
from testnet12_mad2_payments import canonical, document, private_directory, retained
from testnet12_public_fence_preflight import require

tb = gen.tb


def descriptor(summary, manifest_sha256, trial, activation):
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
    for key in ("summary", "trial", "out"):
        parser.add_argument("--"+key, type=Path, required=True)
    parser.add_argument("--manifest-sha256", required=True)
    parser.add_argument("--activation-daa", type=int, required=True)
    parser.add_argument("--installed", type=Path)
    args = parser.parse_args()
    summary = document(args.summary.read_bytes())
    rules = descriptor(summary, args.manifest_sha256, document(args.trial.read_bytes()), args.activation_daa)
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
