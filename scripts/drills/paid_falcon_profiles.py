"""Recheck an isolated trial's public files with native offline parsers.

Use the outputs of paid_devnet_checkpoint_four.py --falcon-terms. No DB
access, network, recovery signing, or changes to the original descriptor.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
from paid_devnet_checkpoint_four import digest, save, space
from protected_claim_observation import require


def variants(policy):
    keys = policy["recovery_roster"]
    return [
        ("genesis", dict(genesis="10"*64), "does not match this paid genesis"),
        ("prior", dict(prior_params_id="01"*32), "does not match this paid genesis"),
        ("schedule", dict(prior_schedule_id="02"*32), "does not match this paid genesis"),
        ("registration", dict(register_from=policy["activation_daa"]-1), "expected paid protocol"),
        ("spending", dict(spend_from=policy["register_from"]), "expected paid protocol"),
        ("suite", dict(suite=0), "expected paid protocol"),
        ("roster", dict(recovery_roster=[keys[1], *keys[1:]]), "distinct nonzero SLH"),
        ("seat", dict(recovery_roster=["00"*64, *keys[1:]]), "distinct nonzero SLH"),
        ("unknown", dict(legacy_reserved=[]), "unknown field"),
        ("pin", {}, "SHA256 pin mismatch"),
    ]


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--directory", type=Path, required=True)
    p.add_argument("--node", type=Path, required=True)
    p.add_argument("--economics", type=Path, required=True)
    args = p.parse_args()
    home = args.directory.resolve(strict=True)
    inspect = json.loads((home/"inspection.json").read_text())
    expected = inspect["manifest"]
    node = args.node.resolve(strict=True)
    descriptor = home/"paid-falcon.json"
    genesis = home/"paid-genesis-short-court.borsh"
    require(expected["network"] == "devnet-1" and expected["falconTrial"]["publicDeployment"] is False
            and digest(node) == inspect["node"] and digest(descriptor) == expected["falconTrial"]["inputSha256"]
            and digest(genesis) == expected["manifestSha256"], "changed trial or executable")
    policy = json.loads(descriptor.read_text())
    require(policy["activation_daa"] > 0 and policy["spend_from"] + 1 < 2**64 - 1, "need room for boundary probes")
    cmd = [node, "--print-paid-devnet-genesis", "devnet-1", genesis, expected["manifestSha256"],
           args.economics.resolve(strict=True), "--paid-falcon"]
    os.umask(0o077)
    result = dict(source=expected["build"]["sourceCommit"], inputSha256=digest(descriptor), refused={})
    with tempfile.TemporaryDirectory(dir=home) as tmp:
        def run(label, changes, reason=None):
            space(home)
            path = Path(tmp)/(label+".json")
            save(path, dict(policy, **changes))
            pin = digest(path) if label != "pin" else "0"*64
            out = subprocess.run([*cmd, path, pin], text=True, capture_output=True, cwd=tmp, timeout=180,
                                 env=dict(PATH=os.defpath, HOME=tmp, RUST_MIN_STACK="67108864"))
            if reason:
                require(out.returncode > 0 and reason in out.stderr, f"{label}: expected {reason}, got {out.stderr[:300]}")
                result["refused"][label] = dict(exit=out.returncode, reason=reason)
                return
            require(out.returncode == 0, out.stderr[:300])
            view = json.loads(out.stdout)
            require(view["genesis"] == expected["genesis"] and view["build"] == expected["build"]
                    and view["utxoCommitment"] == expected["utxoCommitment"]
                    and view["falconTrial"]["inputSha256"] == pin, "unrelated metadata changed")
            result[label] = [view["consensusParamsId"], view["consensusScheduleId"]]
        run("original", {})
        require(result["original"] == [expected["consensusParamsId"], expected["consensusScheduleId"]], "different original")
        # Registration may coincide with PQ launch. Select another valid
        # registration cut without changing the spending cut if possible.
        if policy["activation_daa"] + 1 < policy["spend_from"]:
            cut = policy["activation_daa"] + int(policy["activation_daa"] == policy["register_from"])
            run("registrationCut", dict(register_from=cut))
            require(all(a != b for a,b in zip(result["original"],result["registrationCut"])), "missing registration boundary")
        run("later", dict(spend_from=policy["spend_from"]+1))
        require(all(a != b for a,b in zip(result["original"],result["later"])), "missing spending boundary")
        run("reordered", dict(recovery_roster=list(reversed(policy["recovery_roster"]))))
        require(result["reordered"][0] != result["original"][0] and result["reordered"][1] == result["original"][1],
                "recovery seats must change full params only")
        for label, changes, reason in variants(policy):
            run(label, changes, reason)
    print(json.dumps(result, sort_keys=True, indent=2))


if __name__ == "__main__":
    main()
