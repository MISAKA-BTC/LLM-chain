"""Reconcile the pinned 59e2243f3 run with a separate exact run of the idle GC case."""
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path
import re
import sys

from testnet12_audit_fixtures import require

SOURCE = "59e2243f3ed4b47b9c6f4e4f3527a019285b33de"
CHILD = "pipeline::virtual_processor::tests::rfc12_reserve_settlement::reserve_reader_child"
IDLE = "pipeline::virtual_processor::tests::pruning_snapshot_readiness_v1::periodic_prefix_gc_runs_while_the_node_is_idle"
PINS = {
    "scope50.sh": "5b349a6735c53836e15ce2077c565f28babf9b0ec84bb8aad20a3f658696b4b9",
    "regression276.log": "0be178653898d6202d3ddf4de9b7e1ee4112a1719e5a47adfeeaef14abb5f412",
    "regression276.metrics": "ee24944223411f1b6816911f93f1f10b513d7f94c474102e7a52eaee6d7ffe21",
    "job276.log": "8fc95dd16ce237ce744030a0d334adc424de113d374d37750493ff4a9ed6f014",
}


def totals(text):
    rows = re.findall(r"^test result: ok\. (\d+) passed; 0 failed; (\d+) ignored; 0 measured;", text, re.M)
    require(rows and len(rows) == text.count("test result:") and "FAILED" not in text, "failed or missing group")
    names = re.findall(r"^test ([a-zA-Z_0-9:]+) \.\.\. ", text, re.M)
    require(sum(int(a)+int(b) for a, b in rows) == len(names), "missing test names")
    return Counter(names), sum(int(b) for _, b in rows)


def verify(root):
    for name, pin in PINS.items():
        require(sha256((root/name).read_bytes()).hexdigest() == pin, "changed "+name)
    text = (root/"regression276.log").read_text()
    job = (root/"job276.log").read_text()
    require("22:09:59 2026 0\nTraceback" in job and "ValueError: test totals" in job, "wrong wrapper result")
    names, skipped = totals(text)
    require(names.pop(CHILD) == 2 and len(names) == 93 and set(names.values()) == {1}, "unexpected test population")
    require(skipped == 1 and names.pop(IDLE) == 1 and f"test {IDLE} ... ignored," in text, "unexpected skipped test")
    scope = (root/"scope50.sh").read_text().splitlines()[0][7:-1].split()
    require(len(set(scope)) == len(scope) == 50, "wrong scope")
    for name in scope + ["pruning_capture_pressure_budget_is_shared_and_fails_closed",
                         "pruning_capture_pressure_retry_rechecks_before_resuming",
                         "pruning_capture_native_pressure_retries_tip_before_delete",
                         "budget_swap_quote_preserves_both_generations_and_rejects_bad_rows"]:
        require(any(k == name or k.endswith("::"+name) for k in names), "missing "+name)
    require("T12 loopback pages=65 response_protobuf_bytes=542265870 grpc_body_bytes=507228535" in text, "loopback")
    bonus = json.loads((root/"bonus.json").read_text())
    raw = (root/"linux.log").read_bytes()
    require(bonus["source"] == SOURCE and bonus["log"] == sha256(raw).hexdigest()
            and re.fullmatch("kaspa_consensus-[a-f0-9]{16}", bonus["binary"])
            and ("/"+bonus["binary"]+")") in text, "wrong supplementary run")
    more, ignored = totals(raw.decode())
    require(not ignored and more == Counter(bonus["tests"]) and len(more) == 11 and more[IDLE] == 1
            and set(more.values()) == {1} and len(more & names) == 2, "supplementary scope")
    samples = [json.loads(line) for line in (root/"regression276.metrics").read_text().splitlines()]
    require(all("oom_kill 0" in r["stats"]["memory.events"].splitlines() for r in samples), "OOM observed")
    return dict(source=SOURCE, inputs=PINS, cargoExit=0, wrapper="failed_test_totals", primary=len(names),
                childInvocations=2, supplement=bonus, overlap=sorted(more & names), distinct=len(more | names),
                buildSeconds=4294, maxMemoryBytes=max(int(r["stats"]["memory.current"]) for r in samples),
                minSwapFreeBytes=min(r["swapFree"] for r in samples), minAvailableBytes=min(r["available"] for r in samples))


if __name__ == "__main__":
    print(json.dumps(verify(Path(sys.argv[1])), indent=2))
