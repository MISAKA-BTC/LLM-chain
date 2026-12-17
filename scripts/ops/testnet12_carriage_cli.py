"""Verify an ordinary T12 JSON checkpoint with the pinned candidate's native Borsh reader."""
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import tempfile

import testnet12_ledger_continuity as ledger
from testnet12_mad2_cli_probe import verify
from testnet12_public_fence_preflight import PROFILE_SHA256, digest64, require, uint, unique_object


def check_export(saved, report, target):
    cp, state = saved["checkpoint"], saved["carriage"]
    require(report["schema"] == "misaka.palw.state-carriage.export.v1"
            and report["verification"] == "pinned-header-committed-root"
            and report["out"] == str(target) and report["block"] == cp["block"]
            and report["parent"] == cp["parent"] and uint(report["parentDaa"])
            and report["parentDaa"] <= cp["daa"], "different native checkpoint")
    # The inner state root need not equal the header's fork-choice envelope.
    require(digest64(report["stateRoot"]) and report["committedRoot"] == cp["palwCommitment"],
            "wrong native root")
    require(target.is_file() and target.resolve() == target and type(report["bytes"]) is int
            and target.stat().st_size == report["bytes"] == state["bytes"]
            and sha256(target.read_bytes()).hexdigest() == state["sha256"], "different exported bytes")
    return {k: v for k, v in report.items() if k != "out"}


def check_refusal(refusal, inner, wrong):
    require(refusal.returncode == 1 and not refusal.stdout, "unexpected CLI response")
    message = json.loads(refusal.stderr, object_pairs_hook=unique_object)
    error = f"state carriage: the pinned header's state has ADR-0043 root {inner}, not the caller's --state-root {wrong}"
    require(inner != wrong and ledger.same(message, dict(ok=False, error=error, exitCode=1)),
            "different CLI rejection")


def probe(cli, digest, profile, port, raw, pin):
    require(type(port) is int and 0 < port < 65536 and sha256(profile).hexdigest() == PROFILE_SHA256,
            "wrong port or ordinary profile")
    saved = ledger.baseline(raw, pin)
    cli = cli.resolve(strict=True)
    verify(cli, digest)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        config = root / "profile.json"
        config.write_bytes(profile)
        target = root / "parent.bin"
        denied = root / "unexpected.bin"
        args = [cli, "--network", "testnet-12", "--rpc", f"127.0.0.1:{port}", "--output", "json",
                "--override-params-file", config, "model", "source", "carriage", "--block", saved["checkpoint"]["block"]]

        def run(*extra):
            return subprocess.run([*args, *extra], cwd=root, env={"HOME": str(root)}, capture_output=True,
                                  stdin=subprocess.DEVNULL, timeout=60)

        result = run("--out", target)
        require(result.returncode == 0, f"native carriage read failed ({result.returncode})")
        report = json.loads(result.stdout, object_pairs_hook=unique_object)
        receipt = check_export(saved, report, target)
        inner = receipt["stateRoot"]
        wrong = ("1" if inner[0] != "1" else "2") + inner[1:]
        refusal = run("--out", denied, "--state-root", wrong)
        check_refusal(refusal, inner, wrong)
        require(set(root.iterdir()) == {config, target} and config.read_bytes() == profile,
                "wrong-root read did not fail cleanly")
        check_export(saved, report, target)
    verify(cli, digest)
    return dict(export=receipt, cliSha256=digest, baselineSha256=pin, wrongRootExit=refusal.returncode,
                wrongRootOutputCreated=False, diagnosticOnly=True, activationAllowed=False)
