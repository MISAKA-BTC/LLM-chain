"""Validate the existing three Mac suites. This cannot qualify the node or start a session."""
import argparse
import hashlib
import json
from pathlib import Path
import re


RECEIPT = Path(__file__).resolve().parents[2] / "docs/evidence/palw/devnet-seven-1216/verification.json"
DIGEST = "d88fa116a386dffdef7ebbf98be138bb91ea9c77ee05e7f27012829b676e6b8e"
MODEL = "23ae215b3f4f8eb1d1438cc8e469493a7332750c01e8e512021e7eb71825b45f"
REQUIRED = {
    "kaspa_rpc_service": ("service::panel_rpc_retry_checks_literal_carrier_and_coinbase_marker",),
    "misaka": (
        "paid_submission::miner_series::tests::a_pending_archive_does_not_block_the_next_miner_job",
        "paid_submission::miner_series::tests::pending_archive_is_restored_from_its_immutable_job_binding",
        "paid_submission::tests::carrier_recovery_checks_signatures_and_mass_even_when_id_matches",
        "paid_submission::tests::carrier_recovery_requires_a_unique_selected_acceptance_after_review",
    ),
    "misaka_cli": (
        "paid_hex64::miner_funding_tests::supplier_lot_keeps_fixed_authority_and_resolves_only_explicit_unsigned_requests",
        "paid_hex64::retained_replay_test::shortest_registered_job_retains_authenticated_tiles",
    ),
}


def need(ok, message):
    if not ok:
        raise ValueError(message)


def verify(path, sha):
    need(path.resolve(strict=True) == path and path.is_file(), f"unexpected path {path}")
    with path.open("rb") as stream:
        need(hashlib.file_digest(stream, "sha256").hexdigest() == sha, f"digest mismatch {path}")


def suite(text, count, names):
    # A CLI case runs a nested fixture. Require the final unfiltered summary,
    # never just the first successful summary or a suffix from another case.
    rows = text.strip().splitlines()
    summary = rf"test result: ok\. {count} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in [0-9.]+s"
    need(count > 0 and rows and rows[0] == f"running {count} tests"
         and re.fullmatch(summary, rows[-1]), "missing complete outer suite")
    for name in names:
        labels = list(re.finditer(r"^test " + re.escape(name) + r" \.\.\. ", text, re.M))
        need(len(labels) == 1, "missing or ambiguous test: " + name)
        tail = text[labels[0].end():]
        stop = re.search(r"^(?:test [\w:]+ \.\.\. |running \d+ tests?$|test result:)", tail, re.M)
        result = tail[:stop.start() if stop else len(tail)].strip().splitlines()
        need(result and result[-1] == "ok" and not result[0].startswith(("ignored", "FAILED")), name)
        if name.endswith("::shortest_registered_job_retains_authenticated_tiles"):
            need(re.search(r"\barchive_bytes=343216384\b", result[0]), "wrong model replay archive")


def audit(build, logs, receipt=RECEIPT):
    verify(receipt, DIGEST)
    data = json.loads(receipt.read_bytes())
    run, origin = data["macSuites"], data["rust"]["retainedTest"]
    pin = run["pin"]
    need(run["harnessExit"] == 0 and origin["commit"] == pin, "different replay build")
    verify(logs / "replay11.py", run["harnessSha256"])
    verify(logs / "replay11.log", run["harnessLogSha256"])
    need((logs / "replay11.exit").read_text().strip() == "0", "nonzero replay status")
    source = build / origin["log"]
    verify(source, origin["sha256"])
    verify(source.with_suffix(".json"), origin["recipeSha256"])
    origin_log = source.read_text()
    args = json.loads(source.with_suffix(".json").read_bytes())
    need(args["pin"] == pin and args["tree"] == origin["tree"] and args["cmd"][1:] == origin["args"],
         "build source or flags differ")
    model_path = Path(args["flags"]["PALW_SMOL_ARTIFACT"])
    verify(model_path, MODEL)
    counts = {}
    for item in run["results"]:
        name = item["binary"].rsplit("-", 1)[0]
        need(name in REQUIRED and name not in counts and item["exit"] == 0, "invalid suite")
        binary = build / "native-target/debug/deps" / item["binary"]
        verify(binary, item["sha256"])
        log = build / item["log"]
        verify(log, item["logSha256"])
        recipe = json.loads(log.with_suffix(".json").read_bytes())
        need(recipe["pin"] == pin and recipe["tree"] == origin["tree"]
             and recipe["cmd"] == [str(binary), *run["args"]]
             and recipe["flags"]["RUSTY_KASPA_EXPECTED_COMMIT"] == pin
             and recipe["flags"]["PALW_SMOL_ARTIFACT"] == str(model_path)
             and f"({binary})" in origin_log, "wrong executable or model")
        suite(log.read_text(), item["passed"], REQUIRED[name])
        counts[name] = item["passed"]
    need(counts.keys() == REQUIRED.keys(), "missing Mac suite")
    return dict(source=pin, evidenceSha256=DIGEST, checkedSuites=counts, archiveBytes=343216384,
                checkedNames=sorted(case for names in REQUIRED.values() for case in names),
                notCovered=["kaspad_lib", "pq_fence"], launchAuthorized=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build", type=Path)
    parser.add_argument("logs", type=Path)
    args = parser.parse_args()
    print(json.dumps(audit(args.build, args.logs), indent=2))
