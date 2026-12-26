"""Recheck a fresh NativePqV1 trial and native rejection paths without starting nodes or reading custody."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

from mac_paid_devnet_genesis import RELEASE_PROFILE_SHA256
from paid_devnet_checkpoint_four import digest, save
from paid_native_pq_trial import verify_summary
from protected_claim_observation import require
from testnet12_role_recovery import node_stack_prefix


def inspect(home, node, commit):
    economics = Path(__file__).resolve().parents[2] / "misaka/apps/dnsseeder/tests/t12-24618.json"
    inspection = json.loads((home / "inspection.json").read_text())
    manifest = inspection["manifest"]
    base = json.loads((home / "base-manifest.json").read_text())
    path = home / "paid-native-pq.json"
    genesis = home / "paid-genesis-short-court.borsh"
    require(digest(economics) == RELEASE_PROFILE_SHA256 and digest(node) == inspection["node"]
            and digest(genesis) == manifest["manifestSha256"] and manifest["build"]["sourceCommit"] == commit
            and manifest["build"]["privateIntegrationConfig"] is True and manifest["network"] == "devnet-1",
            "trial binary or genesis differs")
    pin = digest(path)
    trial = json.loads(path.read_text())
    activation = trial["activation_daa"]
    verify_summary(base, manifest, activation, pin)
    cmd = [*node_stack_prefix(), node, "--print-paid-devnet-genesis", "devnet-1", genesis,
           manifest["manifestSha256"], economics]
    roster = trial["recovery_roster"]
    require(len(set(roster)) == len(roster) == 4, "expected four distinct recovery keys")
    cases = [
        ("wrong-pin", {}, "SHA256 pin mismatch"),
        ("wrong-prior", dict(prior_schedule_id="00"*32), "does not match the paid genesis or base profile"),
        ("before-recovery", dict(activation_daa=base["recoveryDaa"]-1), "requires recovery"),
        ("zero", dict(recovery_roster=["00"*64, *roster[1:]]), "invalid native PQ trial recovery roster"),
        ("duplicate", dict(recovery_roster=[roster[1], *roster[1:]]), "invalid native PQ trial recovery roster"),
        ("combined", {}, "native PQ trial excludes --paid-falcon"),
    ]
    results = {}
    with tempfile.TemporaryDirectory() as temp:
        def run(*args):
            return subprocess.run([*cmd, *args], cwd=temp, env=dict(HOME=temp, PATH=os.defpath,
                                  RUST_MIN_STACK="67108864", RAYON_NUM_THREADS="2"),
                                  capture_output=True, text=True, timeout=180)

        original = run()
        original.check_returncode()
        require(json.loads(original.stdout) == base, "base differs")
        current = run("--paid-native-pq", path, pin)
        current.check_returncode()
        require(json.loads(current.stdout) == manifest, "native trial differs")
        for name, changes, reason in cases:
            probe = Path(temp) / (name+".json")
            save(probe, dict(trial, **changes))
            sha = digest(probe)
            extra = ["--paid-falcon", probe, sha] if name == "combined" else []
            reply = run("--paid-native-pq", probe, "00"*32 if name == "wrong-pin" else sha, *extra)
            require(reply.returncode > 0 and reason in reply.stderr and not reply.stdout.strip(),
                    f"unexpected {name} result {reply.returncode} {reply.stderr[-300:]}")
            results[name] = dict(exit=reply.returncode, reason=reason)
        switched = Path(temp) / "reordered.json"
        save(switched, dict(trial, recovery_roster=roster[::-1]))
        changed = run("--paid-native-pq", switched, digest(switched))
        changed.check_returncode()
        other = json.loads(changed.stdout)
        verify_summary(base, other, activation, digest(switched))
        require(other["consensusParamsId"] != manifest["consensusParamsId"]
                and other["consensusScheduleId"] == manifest["consensusScheduleId"],
                "roster order must affect identity only")
    return dict(inputSha256=pin, baseMatched=True, trialMatched=True, rejected=results, rosterOrderBound=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--node", type=Path, required=True)
    parser.add_argument("--commit", required=True)
    args = parser.parse_args()
    print(json.dumps(inspect(args.directory.resolve(strict=True), args.node.resolve(strict=True), args.commit), indent=2))
