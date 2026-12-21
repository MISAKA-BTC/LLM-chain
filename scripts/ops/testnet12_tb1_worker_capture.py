"""Convert a reviewed stopped worker log bundle to paid-job-worker-events-v1.

The independently pinned review supplies the exact workload and selected
readbacks checked against the captured Claim. Raw timing cannot identify
the execution profile or authenticate a selected readback by itself.
"""
import argparse
from hashlib import sha256
import json
from pathlib import Path
from re import fullmatch

from testnet12_tb1_service_time import Workload, pinned_document
from testnet12_mad2_first_preflight import document
from testnet12_public_fence_preflight import require, uint


def convert(review, logs):
    stages = {
        "original": ("exec_observed", "producer_finished", "original_submitted"),
        "approval": ("panel_observed", "inventory_replay_finished", "approval_submitted"),
        "final": ("approval_observed", "final_submitted"),
    }
    require(set(review) == {"workload", "genesis", "claim", "originalBlock", "logs", "readbacks"},
            "invalid worker capture review")
    Workload(**review["workload"])
    require(set(review["readbacks"]) == set(stages) and set(review["logs"]) == set(logs),
            "missing independently reviewed log or readback")
    for key in ("genesis", "claim", "originalBlock"):
        require(fullmatch("[0-9a-f]{128}", review[key]) and int(review[key], 16), "invalid review identity")

    capture = {}
    for name, raw in logs.items():
        require(sha256(raw).hexdigest() == review["logs"][name], "worker log digest mismatch")
        require(not raw or raw.endswith(b"\n"), "truncated worker log")
        for line in raw.splitlines():
            if not line.startswith(b'{') or b'"misaka-paid-worker-timing-v1"' not in line:
                continue
            row = document(line)
            if row.get("schema") != "misaka-paid-worker-timing-v1" or row.get("claim") != review["claim"]:
                continue
            stage = row["stage"]
            require(stage in stages and stage not in capture, "unknown or duplicate stage timing")
            require(all(row[k] == review[k] for k in ("genesis", "originalBlock")), "mixed worker timing identity")
            readback = review["readbacks"][stage]
            require(set(readback) == {"carrierBlock", "observedAt"}
                    and all(row[k] == readback[k] for k in readback), "unreviewed stage readback")
            require((stage == "final") == (row["carrierBlock"] is None)
                    and (stage != "original" or row["carrierBlock"] == review["originalBlock"]),
                    "incorrect carrier for timing stage")
            for value in (row["observedAt"], row["carrierBlock"]):
                require(value is None or fullmatch("[0-9a-f]{128}", value) and int(value, 16),
                        "invalid selected readback identity")
            require(isinstance(row["observedAt"], str), "missing selected observation")
            clock = row["elapsedNs"]
            require(set(clock) == {"eligibilityObserved", "executionFinished", "submitted", "selectedObserved"},
                    "missing worker clock event")
            start, executed, end, selected = (clock[k] for k in (
                "eligibilityObserved", "executionFinished", "submitted", "selectedObserved"))
            require(uint(start) and start == 0 and uint(end) and uint(selected) and start < end <= selected,
                    "invalid ordinary worker event order")
            require((executed is None if stage == "final" else uint(executed) and start < executed < end),
                    "missing or invalid stage execution timestamp")
            ticks = (start, end) if stage == "final" else (start, executed, end)
            # The capture field names this block as the evidence readback.
            # Final reports the independently checked observation head.
            capture[stage] = dict(claim=review["claim"], selectedBlock=row["carrierBlock"] or row["observedAt"],
                                  monotonicNs=dict(zip(stages[stage], ticks, strict=True)))
    require(set(capture) == set(stages), "incomplete ordinary worker timing")
    require(len({row["selectedBlock"] for row in capture.values()}) == len(stages), "reused stage readback")
    return dict(schema="paid-job-worker-events-v1", workload=review["workload"], claim=review["claim"], stages=capture)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("review", type=Path)
    parser.add_argument("review_sha256")
    parser.add_argument("logs", type=Path, nargs="+")
    args = parser.parse_args()
    try:
        review = pinned_document(args.review, args.review_sha256)
        require(len({path.name for path in args.logs}) == len(args.logs), "duplicate worker log basename")
        result = convert(review, {path.name: path.read_bytes() for path in args.logs})
    except (OSError, ValueError, TypeError, KeyError) as exc:
        parser.error(str(exc))
    print(json.dumps(result, sort_keys=True, allow_nan=False))
