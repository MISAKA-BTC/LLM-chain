"""Replay the reviewed owner registration repair graph using its shipped public inputs."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parent
EVIDENCE = ROOT / "registration-funding-repair-v2-evidence"
BUNDLE = EVIDENCE / "registration-funding-repair-v2-reviewed.tar.gz"
BUNDLE_SHA256 = "a2116392a961708771d60867ff80871b943e003fcef6f9d950d3800cf544f858"


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    out = parser.parse_args().out.resolve()
    out.mkdir(mode=0o700, parents=False)
    if sha(BUNDLE) != BUNDLE_SHA256:
        raise ValueError("registration repair bundle digest differs")
    results = []
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        unpacked = Path(tmp)
        with tarfile.open(BUNDLE) as archive:
            archive.extractall(unpacked, filter="data")
        graph = unpacked / "registration_mass_repair_01"
        pacing = unpacked / "registration_pacing_v2"
        quote = unpacked / "registration_mass_audit_01"
        source = graph / "normal_owner_replacement_v2.py"
        planner = pacing / "prepare_replacement_pacing_plan_v2.py"
        for path in (source, planner, unpacked / "batch_registration_v11/normal_replacement_batch_locks_v11.py"):
            if sha(path) != sha(ROOT / path.name):
                raise ValueError("reviewed suite and checkout differ: " + path.name)
        # The original delivery named the source host's copies by absolute path.
        # Preserve each ledger path and content digest when locating the retained bytes.
        manifest = graph / "SAVED_PUBLIC_ADDITIONAL_SOURCES.json"
        rows = json.loads(manifest.read_bytes())
        for row in rows:
            local = graph / "actual" / Path(row["local"]).name
            if sha(local) != row["sha256"]:
                raise ValueError("additional public fixture digest differs")
            row["local"] = str(local)
        manifest.write_text(json.dumps(rows))
        for name, runner, arguments, expected in (
            ("graph", graph / "review_registration_funding_repair_v2.py", [], 59),
            ("quote", quote / "test_independent_repair_quote_boundaries_v1.py",
             ["--source", str(source), "--source-sha256", sha(source)], 54),
            ("pacing", pacing / "test_independent_consolidation_pacing_v2.py",
             ["--source-sha256", sha(planner)], 18),
        ):
            report = out / (name + ".json")
            with (out / (name + ".log")).open("xb") as log:
                proc = subprocess.run([sys.executable, "-B", runner, *arguments, "--out", report],
                                      stdout=log, stderr=subprocess.STDOUT, cwd=unpacked,
                                      env={**os.environ, "TMPDIR": str(unpacked)})
            data = json.loads(report.read_bytes()) if report.is_file() else {}
            results.append({"suite": name, "exit": proc.returncode, "passed": data.get("passed"),
                            "expected": expected, "ok": proc.returncode == 0 and data.get("passed") == expected})
    (out / "result.json").write_text(json.dumps(results, indent=2))
    print(json.dumps(results))
    return int(not all(row["ok"] for row in results))


if __name__ == "__main__":
    sys.exit(main())
