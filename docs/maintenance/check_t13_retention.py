"""Check the initial profile's source boundaries. This does not measure runtime storage."""
import hashlib
import json
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[2]
CORE = ROOT / "consensus/core/src"
CLI = ROOT / "misaka/apps/cli/src/paid_submission/trace_cache.rs"


def main():
    errors = []
    audit = Path(__file__).with_name("t13-retention-audit.md").read_text()
    rows = re.findall(r"^\|(\d{4})\|(KEEP|SHARED|LEGACY|REMOVE)\|", audit, re.M)
    if [n for n, _ in rows] != [f"{i:04d}" for i in range(1, 21)]:
        errors.append("incomplete or duplicate retention mapping")
    for number, _ in rows:
        for kind in ("rfc", "adr"):
            if len(list((ROOT / "docs" / kind).glob(number + "-*.md"))) != 1:
                errors.append(f"{kind} {number}")
    paths = subprocess.check_output(
        ["git", "ls-files", "-z", "--", "*.rs", "*.toml", "*Cargo.lock"], cwd=ROOT
    ).decode().strip("\0").split("\0")
    retired = re.compile(rb"reed[_-]?solomon|hot_replica|cold_shard|storage_provider", re.I)
    digest = hashlib.sha256()
    for path in paths:
        data = (ROOT / path).read_bytes()
        digest.update(path.encode() + b"\0" + hashlib.sha256(data).digest())
        if retired.search(data):
            errors.append(f"review possible dedicated storage dependency in {path}")
    trace = CLI.read_text().split("#[cfg(test)]", 1)[0]
    if re.search(r"\bFetch\b|restore_missing|fs::hard_link", trace):
        errors.append("ordinary TRACE publication or repair")
    for file, needle in [
        ("palw_public_model_source_v1.rs", "palw_immutable_revision_v1(&source.revision)"),
        ("palw_minimal_review_v1.rs", "[ReviewRoleV1::G14, ReviewRoleV1::GateC]"),
        ("palw_fast_final600.rs", "PUBLIC_REFUTATION_WINDOW_MS: u64 = 21_600_000;"),
        ("palw_gc2/court_v3.rs", "NOTICE: u64 = 21_600_000;"),
        ("palw_tb1/winner_capacity/fast_court.rs", "PUBLIC_CHALLENGE_MS: u64 = 21_600_000;"),
    ]:
        if needle not in (CORE / file).read_text():
            errors.append(f"review {file} for {needle}")
    print(json.dumps(dict(pairs=len(rows), files=len(paths), sha256=digest.hexdigest(), errors=errors)))
    return int(bool(errors))


if __name__ == "__main__":
    raise SystemExit(main())
