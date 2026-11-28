#!/usr/bin/env python3
"""Compare the eight measured QF1 CPU/Metal jobs against one pinned workload."""
import argparse
import json
from pathlib import Path
import tomllib


def require(condition, message):
    if not condition:
        raise ValueError(message)


def compare(report, reference):
    configurations = report.get("configurations", report.get("configs"))
    configs = {backend: tomllib.loads(configurations[backend]) for backend in ("cpu", "metal-gqa")}
    cpu, gpu = configs["cpu"], configs["metal-gqa"]
    device_options = {"backend", "metal_shared_weights", "device_budget_mib"}
    require({k: v for k, v in cpu.items() if k not in device_options} ==
            {k: v for k, v in gpu.items() if k not in device_options}, "CPU and Metal workload configuration differs")
    inputs = len(reference["input_ids"])
    decisions = len(reference["output_ids"])
    rows = {}
    for r in report["runs"]:
        backend, duty, state = r["backend"], r["duty"], r["pass"]
        require(backend in configs and duty in ("producer", "panel") and state in ("first", "warm"), "unknown job")
        key = backend, duty, state
        require(key not in rows, f"duplicate job {key}")
        cfg = configs[backend]
        require(cfg["backend"] == backend and r["ticket"] == reference["ticket_hex"], "backend or Ticket differs")
        if "artifact_root" in r:
            for field in ("artifact_root", "output_ids", "stop"):
                require(r[field] == reference[field], f"fixed workload differs at {field}")
        require((r["input_tokens"], r["generation_limit"], r["prefill_positions"], r["decode_tokens_after_first"]) ==
                (inputs, reference["generation_limit"], inputs - 1, decisions - 1), "different work or output length")
        require(r["target"] == str(1 << 256), "different benchmark target")
        require(r["weight_budget_bytes"] == cfg["weight_budget_mib"] << 20 and
                r["host_budget_bytes"] == cfg["host_budget_mib"] << 20 and
                0 < r["host_peak_reserved_bytes"] <= r["host_budget_bytes"], "different weight or host budget")
        require((r["retained_files_allocated_bytes"] is not None) == (duty == "producer"), "retention differs from duty")
        require((r["gpu_kernels"] > 0) == (backend == "metal-gqa"), "backend dispatch mismatch")
        if "replay_prefill_batch" in r:
            require(r["replay_prefill_batch"] == max(1, min(cfg["prefill_chunk_positions"], inputs - 1)),
                    "effective prefill batch differs from the fixed workload")
        if backend == "metal-gqa":
            require(0 < r["device_peak_reserved_bytes"] <= r["device_budget_bytes"] == cfg["device_budget_mib"] << 20,
                    "different Metal heap budget")
        for metric in ("artifact_open_us", "execution_us", "prefill_us", "decode_after_first_us"):
            require(type(r[metric]) is int and r[metric] > 0, f"missing positive timing for {metric}")
        rows[key] = r
    require(len(rows) == 8, "expected first and warm jobs from both roles and backends")
    require(len({r["threads"] for r in rows.values()}) == 1, "different CPU thread counts")
    for field in ("memory_mode", "replay_prefill_batch", "debug_assertions", "artifact_root", "descriptor"):
        require(len({r.get(field) for r in rows.values()}) == 1, f"inconsistent observed {field}")
    placements = [r.get("weight_placement") for r in rows.values()]
    if any(p is not None for p in placements):
        require(all(isinstance(p, dict) for p in placements), "missing weight placement")
        for field in ("projection_bytes", "projection_cache_bytes", "projection_tile_bytes"):
            require(len({p[field] for p in placements}) == 1, f"different projection placement at {field}")
    comparisons = []
    for duty in ("producer", "panel"):
        for backend in configs:
            require(rows[backend, duty, "first"]["artifact_open_us"] == rows[backend, duty, "warm"]["artifact_open_us"],
                    "first and warm jobs did not report the same model opening")
        for state in ("first", "warm"):
            c, g = rows["cpu", duty, state], rows["metal-gqa", duty, state]
            cpu_latency = c["execution_us"] + (c["artifact_open_us"] if state == "first" else 0)
            gpu_latency = g["execution_us"] + (g["artifact_open_us"] if state == "first" else 0)
            comparisons.append(dict(duty=duty, run=state, observed_memory_mode=c.get("memory_mode"),
                                    observed_prefill_batch=c.get("replay_prefill_batch"),
                                    cpu_latency_us=cpu_latency, metal_latency_us=gpu_latency,
                                    prefill_speedup=c["prefill_us"] / g["prefill_us"],
                                    decode_speedup=c["decode_after_first_us"] / g["decode_after_first_us"],
                                    role_latency_speedup=cpu_latency / gpu_latency))
    return comparisons


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("reference", type=Path)
    args = parser.parse_args()
    print(json.dumps(compare(json.loads(args.report.read_bytes()), json.loads(args.reference.read_bytes())), indent=2))
