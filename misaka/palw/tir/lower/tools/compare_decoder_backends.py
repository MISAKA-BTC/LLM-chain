#!/usr/bin/env python3
"""Compare two completed candidate trials with CPU and accelerator swapping producer and Panel roles."""
import argparse
import json
import math
from pathlib import Path

from check_decoder_work import require, same_json


def check_scope(trial, key):
    checks = trial[key] if key == "terminal_checks" else [trial[key]]
    return [{k: v for k, v in item.items() if k != "material_and_check_seconds"} for item in checks]


def accelerator_settings(trial, role, backend):
    metal = trial[f"{role}_metal"]
    worker = trial.get(f"{role}_projection_worker")
    helpers = trial.get("projection_helper_sha256", {})
    if backend == "metal":
        require(worker is None and not helpers, f"unexpected external projection worker on {role}")
        require(metal and metal["answered_calls"] > 0, f"expected active Metal {role}")
        return {key: metal[key] for key in ("buffer_budget_bytes", "shared_weights_requested")}

    require(backend == "wgpu", "unknown accelerator")
    require(metal is None and worker and worker["acknowledged_dispatches"] > 0, f"expected active wgpu {role}")
    require(set(helpers) == {role} and len(helpers[role]) == 64
            and all(c in "0123456789abcdef" for c in helpers[role]), f"missing {role} helper digest")
    require(worker["adapter"] and worker["adapter"]["name"] and worker["adapter"]["backend"], "unknown wgpu adapter")
    require(worker["adapter"].get("device_type") in ("IntegratedGpu", "DiscreteGpu", "VirtualGpu"),
            "wgpu adapter did not identify a GPU for acceleration measurement")
    settings = {key: worker[key] for key in ("tile_bytes", "shared_pool_capacity_bytes", "host_workspace_bytes", "adapter")}
    settings["min_weight_bytes"] = worker.get("min_weight_bytes", 0)
    settings["helper_sha256"] = helpers[role]
    return settings


def compare(cpu_producer, gpu_producer, backend="metal"):
    for key in ("decoder_spec", "artifact_sha256", "runtime_sha256", "tokenizer_sha256", "jobs_sha256", "frame_sha256",
                "readout_sha256", "records_sha256", "attempts", "worker_limits"):
        require(same_json(cpu_producer[key], gpu_producer[key]), f"different {key}")
    require(cpu_producer["attempts"], "empty trial")
    # Compare the scope of the local checks. Execution times naturally vary.
    for key in ("terminal_checks", "sampled_readout"):
        require(same_json(check_scope(cpu_producer, key), check_scope(gpu_producer, key)), f"different {key}")

    settings = accelerator_settings(cpu_producer, "panel", backend)
    require(same_json(settings, accelerator_settings(gpu_producer, "producer", backend)),
            f"different {backend} configuration")
    roles = {}
    for role, cpu, gpu in (("producer", cpu_producer, gpu_producer), ("panel", gpu_producer, cpu_producer)):
        require(cpu.get(f"{role}_projection_worker") is None, f"unexpected external projection worker on CPU {role}")
        require(cpu[f"{role}_metal"] is None, f"unexpected Metal on CPU {role}")
        cpu_weights, gpu_weights = cpu[f"{role}_weights"], gpu[f"{role}_weights"]
        require((cpu_weights is None) == (gpu_weights is None), f"different {role} placement")
        for field in ("budget_bytes", "pin_below_bytes", "projection_cache_limit_bytes", "projection_cache_bytes"):
            if cpu_weights is not None:
                require(same_json(cpu_weights[field], gpu_weights[field]), f"different {role} weight placement: {field}")
        require(same_json(cpu["published_storage"][role]["budget_bytes"], gpu["published_storage"][role]["budget_bytes"]),
                f"different {role} output budget")
        seconds = [trial[f"{role}_seconds"] for trial in (cpu, gpu)]
        require(all(type(v) in (int, float) and math.isfinite(v) and v > 0 for v in seconds), f"invalid {role} time")
        speedup = {}
        for phase in ("prefill", "decode"):
            rates = [trial["positions_per_second"][role][phase] for trial in (cpu, gpu)]
            require(all(type(v) in (int, float) and math.isfinite(v) and v >= 0 for v in rates), f"invalid {role} {phase} rate")
            speedup[phase] = rates[1] / rates[0] if min(rates) > 0 else None
        roles[role] = {"cpu_worker_seconds": seconds[0], f"{backend}_worker_seconds": seconds[1],
                       "worker_speedup": seconds[0] / seconds[1], "positions_per_second_speedup": speedup}
        if backend == "metal":
            roles[role]["metal_buffer_budget_bytes"] = settings["buffer_budget_bytes"]
    result = {"decoder": cpu_producer["decoder_spec"]["digest"], "jobs_sha256": cpu_producer["jobs_sha256"],
            "runtime_sha256": cpu_producer["runtime_sha256"], "readout_sha256": cpu_producer["readout_sha256"],
            "records_sha256": cpu_producer["records_sha256"], "records": len(cpu_producer["attempts"]), "roles": roles}
    if backend == "wgpu":
        result["wgpu"] = settings
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cpu_producer", type=Path, help="CPU producer, accelerated Panel trial JSON")
    parser.add_argument("gpu_producer", type=Path, help="Accelerated producer, CPU Panel trial JSON")
    parser.add_argument("--backend", choices=("metal", "wgpu"), default="metal")
    args = parser.parse_args()
    try:
        result = compare(json.loads(args.cpu_producer.read_bytes()), json.loads(args.gpu_producer.read_bytes()), args.backend)
        print(json.dumps(result, indent=2, allow_nan=False))
    except (ValueError, OSError, KeyError, TypeError) as error:
        parser.exit(1, f"backend comparison failed: {error}\n")
