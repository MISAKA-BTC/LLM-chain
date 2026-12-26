#!/usr/bin/env python3
"""Run the fixed RFC-0016 component workload on one host, in fresh processes."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import signal
import subprocess
import sys
import time


def sha(path):
    with path.open("rb") as data:
        return hashlib.file_digest(data, "sha256").hexdigest()


def run(binary, directory, arm, contract):
    case = "prepare_market_load" if arm == "prepare" else "compare_market_load"
    args = [str(binary), "--ignored", "--nocapture", "--test-threads=1", "--exact",
            "palw_model_market_v1::moe3::auction::load::" + case]
    log = directory / (arm + ".log")
    env = dict(os.environ, MARKET_ARM=arm, MARKET_CONTRACT=contract, RUST_MIN_STACK="67108864",
               MARKET_TEST_SIGNATURES=str(directory / "test.signatures"))
    started = time.monotonic()
    with log.open("x") as out:
        p = subprocess.Popen(args, start_new_session=True, stdout=out, stderr=subprocess.STDOUT, env=env)
        try:
            while True:
                child, status, usage = os.wait4(p.pid, os.WNOHANG)
                if child:
                    p.returncode = os.waitstatus_to_exitcode(status)
                    break
                if shutil.disk_usage(directory).free < (12*1024+160)*2**20:
                    raise RuntimeError("disk floor")
                time.sleep(0.05)
        finally:
            if p.returncode is None:
                os.killpg(p.pid, signal.SIGINT)
                p.wait()
    elapsed = time.monotonic()-started
    text = log.read_text()
    if p.returncode or "test result: ok. 1 passed;" not in text:
        raise RuntimeError(f"{arm} failed, see {log}")
    if arm == "prepare":
        return
    row = json.loads(text.split("MARKET_RESULT ", 1)[1].splitlines()[0])
    if row["arm"] != arm or row.get("contract", "legacy") != contract:
        raise ValueError("unexpected arm")
    row.update(rss_bytes=usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024),
               cpu_s=usage.ru_utime+usage.ru_stime, wall_s=elapsed, exit=p.returncode)
    print(json.dumps(row), flush=True)
    return row


def evaluate(results, contract="legacy"):
    solo, ref, fast = results
    checks = {
        "identical_results": ref["output"] == fast["output"] and ref["total_bytes"] == fast["total_bytes"],
        "all_verified": ref["verified"] == 19200 and ref["hits"] == 0 and
                        fast["verified"] == fast["hits"] == 9600,
        "faster_close": fast["close_ns"][1] < ref["close_ns"][1],
        "latency": all(fast[k+"_ns"][1] <= ms*10**6 for k, ms in
                       [("admit", 5), ("cancel", 5), ("close", 100), ("db", 50)]),
        "palw": solo["tokens_s"] > 0 and fast["tokens_s"] >= solo["tokens_s"]*.8,
        "resources": all(r["rss_bytes"] <= 512*2**20 and r["cpu_s"] <= 2.5*r["wall_s"]
                         and r["max_bytes"] <= 2*2**20 for r in results),
        "drain": all(r["backlog"] == 0 and r["late"] == 0 for r in results),
    }
    # 120 durable rounds of 64 orders. Every third round also issues
    # 48 cancels. A final zero alone cannot exclude carry-over or no work.
    checks["durable_actions"] = all(
        (r.get("issued_actions"), r.get("durable_actions"), r.get("peak_burst_backlog")) == expected
        for r, expected in zip(results, [(0, 0, 0), (9600, 9600, 112), (9600, 9600, 112)])
    )
    if contract != "legacy":
        checks["contract"] = all(r.get("contract") == contract for r in results)
        checks["cancellations"] = ref["cancelled"] == fast["cancelled"] > 0
    if contract == "continuous":
        # There is no close in a continuous order book. close_ns measures
        # serialization only in this arm. Compare actual matching time.
        del checks["faster_close"]
        checks["trades"] = ref["trades"] == fast["trades"] > 0
        checks["faster_match"] = fast["clob_ns"][1] < ref["clob_ns"][1]
        checks["match_latency"] = fast["clob_ns"][1] <= 100_000_000
    return checks


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--contract", choices=["legacy", "listing", "continuous"], default="legacy")
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    out = args.out.resolve()
    out.mkdir(exist_ok=False)
    report = dict(machine=platform.platform(), binary_sha256=sha(binary),
                  source=subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
                  scope="component measurements only", contract=args.contract, arms=[])
    run(binary, out, "prepare", args.contract)
    sig = out / "test.signatures"
    if sig.stat().st_size != 9600*4627:
        raise ValueError("incomplete signature fixture")
    report["fixture_sha256"] = sha(sig)
    for mode in ("solo", "reference", "fast"):
        if sha(binary) != report["binary_sha256"] or sha(sig) != report["fixture_sha256"]:
            raise ValueError("test inputs changed")
        report["arms"].append(run(binary, out, mode, args.contract))
    report["checks"] = evaluate(report["arms"], args.contract)
    (out / "report.json").write_text(json.dumps(report, indent=2)+"\n")
    print(report["checks"])
    return 0 if all(report["checks"].values()) else 1


if __name__ == "__main__":
    sys.exit(main())
