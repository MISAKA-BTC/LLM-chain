"""Read-only T12 CLI checks against an ordinary, pre-enrollment Borsh listener.

Only review commands are invoked. A stale pin prevents manifest processing.
Synthetic overrides live in a private temporary directory and are never installed.
"""
import argparse
import hashlib
import json
import mmap
from pathlib import Path
import subprocess
import tempfile

import testnet12_mad2_first_preflight as first
import testnet12_public_fence_preflight as gate
from testnet12_ordinary_launcher import CANDIDATE


def cases(profile):
    gate.require(hashlib.sha256(profile).hexdigest() == gate.PROFILE_SHA256, "wrong ordinary profile")
    prior = first.document(profile)
    identity = gate.IDENTITY
    stage = dict(version=1, network=first.network_domain(identity["genesis"]), genesis=identity["genesis"],
                 activation_daa=gate.ORIGINAL_SERVICE_END + 1,
                 adoption_anchor=dict(block="ab"*64, palw_state="cd"*64,
                                      daa_score=gate.ORIGINAL_SERVICE_END, blue_score=1),
                 prior_params_id=identity["params"], prior_schedule_id=identity["schedule"],
                 prior_identity_id=first.PRIOR_IDENTITY,
                 admission_plan=prior["palw_common_duty"]["model_governance"]["admission_plan"])
    overlay = {**prior, first.STAGE: stage}
    first.validate_overlay(prior, overlay)
    wrong = {**overlay, first.STAGE: dict(stage, prior_identity_id="11"*32)}
    return {
        "wrongPredecessor": (json.dumps(wrong).encode(), 31, "wrong T12 MAD2 predecessor"),
        "differentSchedule": (json.dumps(overlay).encode(), 3, "node and local consensus override fingerprints differ"),
        "ordinaryStalePin": (profile, 1, "MAD2_PIN_STALE_BEFORE_SIGNING: reviewed block differs from current selected sink"),
    }


def verify(cli, digest):
    with cli.open("rb") as stream:
        gate.require(hashlib.file_digest(stream, "sha256").hexdigest() == digest, "wrong CLI digest")
        with mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as binary:
            gate.require(binary.find(CANDIDATE.encode()) >= 0, "missing candidate commit")


def probe(cli, digest, profile, port):
    gate.require(type(port) is int and 0 < port < 65536, "invalid local Borsh port")
    cli = cli.resolve(strict=True)
    verify(cli, digest)
    checks = cases(profile)
    results = {}
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        pin = root / "pin"
        pin.write_bytes(b"0"*127 + b"1\n")
        config = root / "override.json"
        for op in ("review-mad2-enrollment", "review-mad2-service-bonds"):
            results[op] = {}
            for label, (raw, code, message) in checks.items():
                config.write_bytes(raw)
                args = [cli, "--network", "testnet-12", "--rpc", f"127.0.0.1:{port}",
                        "--override-params-file", config, "mining", op, "--pinned-block-file", pin,
                        "--manifest", root / "absent"]
                proc = subprocess.run(args, cwd=root, env={"HOME": str(root)}, timeout=20,
                                      stdin=subprocess.DEVNULL, capture_output=True)
                ready = b"MAD2_PIN_INPUT_READY" in proc.stderr
                gate.require(proc.returncode == code and message.encode() in proc.stderr and not proc.stdout
                             and ready == (label == "ordinaryStalePin"),
                             f"{op} {label} unexpected exit or diagnostic ({proc.returncode})")
                gate.require(set(root.iterdir()) == {pin, config} and config.read_bytes() == raw
                             and pin.read_bytes() == b"0"*127 + b"1\n", "unexpected local writes")
                results[op][label] = dict(exit=code, pinReady=ready, stderrSha256=hashlib.sha256(proc.stderr).hexdigest())
    verify(cli, digest)
    return dict(source=CANDIDATE, cliSha256=digest, checks=results, ordinaryProfileSha256=gate.PROFILE_SHA256,
                enrollmentProven=False, signingAuthorized=False, activationAllowed=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("sha256")
    parser.add_argument("profile", type=Path)
    parser.add_argument("port", type=int)
    args = parser.parse_args()
    print(json.dumps(probe(args.cli, args.sha256, args.profile.read_bytes(), args.port), sort_keys=True))
