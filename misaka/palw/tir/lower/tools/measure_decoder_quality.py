#!/usr/bin/env python3
"""Compare a pinned PALW artifact and its local FP32 source on identical greedy inputs."""
import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import tempfile
import unicodedata

from check_decoder_work import check_report
from measure_worker import measure_worker
from hf_checkpoint_reference import model_bytes, source_pins, verify_pins


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def normalized(answer):
    return " ".join(unicodedata.normalize("NFKC", answer).casefold().split()).strip(" .!?。！？")


def comparisons(controls, framed):
    """Compare complete ID sequences including EOS, holding the question fixed."""
    comparisons = []
    for control in controls:
        variants = [r for r in framed if r["case"] == control["case"]]
        comparisons.append({
            "case": control["case"],
            "attempts": len(variants),
            "unique_integer_sequences": len({tuple(r["integer"]["ids"]) for r in variants}),
            "unique_fp32_sequences": len({tuple(r["fp32"]["ids"]) for r in variants}),
            "integer_matches_no_digits": sum(r["integer"]["ids"] == control["integer"]["ids"] for r in variants),
            "fp32_matches_no_digits": sum(r["fp32"]["ids"] == control["fp32"]["ids"] for r in variants),
            "integer_matches_fp32": sum(r["same_tokens"] for r in variants),
        })
    return comparisons


def verify_checkpoint(source, model, max_fp32_weight_bytes=None):
    if max_fp32_weight_bytes is not None and max_fp32_weight_bytes < 1:
        raise ValueError("FP32 weight byte limit must be positive")
    if "source_files" not in model:
        if sha256(source / "model.safetensors") != model["weights_sha256"]:
            raise ValueError("different weights_sha256")
        if sha256(source / "config.json") != model["config_sha256"]:
            raise ValueError("different config_sha256")
        if max_fp32_weight_bytes is not None:
            weight = source / "model.safetensors"
            return model_bytes(source, [{"path": weight.name, "bytes": weight.stat().st_size}], max_fp32_weight_bytes)
        return None

    pins = source_pins(source, {"repository": model["source"], "revision": model["revision"],
                                "source_files": model["source_files"]})
    by_name = {pin["path"]: pin for pin in pins}
    verify_pins(source, pins)
    if "config_sha256" in model and by_name["config.json"]["sha256"] != model["config_sha256"]:
        raise ValueError("different config_sha256")
    if (source / "generation_config.json").exists() and "generation_config.json" not in by_name:
        raise ValueError("generation_config.json must be pinned")
    weights = {name for name in by_name if name.endswith(".safetensors")}
    if "model.safetensors" in weights:
        if len(weights) != 1 or (source / "model.safetensors.index.json").exists():
            raise ValueError("ambiguous checkpoint storage")
        if "weights_sha256" in model and by_name["model.safetensors"]["sha256"] != model["weights_sha256"]:
            raise ValueError("different weights_sha256")
    else:
        if "weights_sha256" in model:
            raise ValueError("single-file weights_sha256 supplied for a sharded source")
        if "model.safetensors.index.json" not in by_name:
            raise ValueError("sharded model index must be pinned")
        index = json.loads((source / "model.safetensors.index.json").read_bytes())
        if set(index["weight_map"].values()) != weights:
            raise ValueError("indexed shard names differ from verified files")
    return model_bytes(source, pins, max_fp32_weight_bytes) if max_fp32_weight_bytes is not None else None


@contextmanager
def fp32_checkpoint(source, model):
    verify_checkpoint(source, model)
    index_name = "model.safetensors.index.json"
    names = ([pin["path"] for pin in model["source_files"]] if "source_files" in model
             else ["config.json", "model.safetensors"])
    # Expose only pinned model inputs. Optional files in a shared HF cache
    # (including an adapter config) can change Transformers model loading.
    with tempfile.TemporaryDirectory(prefix="palw-fp32-checkpoint-") as directory:
        view = Path(directory)
        for name in names:
            path = source / name
            if name == index_name:
                index = json.loads(path.read_bytes())
                if "metadata" not in index:
                    # Transformers expects this field even with an explicit dtype.
                    (view / name).write_text(json.dumps(dict(index, metadata={})))
                    continue
            elif not name.endswith(".safetensors") and name not in ("config.json", "generation_config.json"):
                continue
            (view / name).symlink_to(path.resolve(strict=True))
        yield view


def verified_quality_records(result, jobs, spec):
    records = []

    def capture(index, record):
        records.append({key: record[key] for key in ("input_ids", "generated", "work")})

    metadata = check_report(result / "report.json", None, jobs, result / "readout.i32le", spec, observe=capture)
    return metadata, records


def measure(a):
    if a.projection_cache_bytes is not None and a.weight_budget_bytes is None:
        raise ValueError("projection cache requires a weight budget")
    if a.metal_shared_weights and not (a.weight_budget_bytes and a.metal_buffer_bytes):
        raise ValueError("shared weights require Metal and weight budgets")
    suite = json.loads(a.suite.read_bytes())
    m = next(model for model in suite["models"] if model["id"] == a.model)
    for path, key in [(a.artifact, "artifact_sha256"), (a.tokenizer, "tokenizer_sha256")]:
        if sha256(path) != m[key]:
            raise ValueError(f"{path}: different {key}")
    runtime_hash = sha256(a.binary)
    fp32_bytes = verify_checkpoint(a.source, m, a.max_fp32_weight_bytes)
    import tokenizers
    import torch
    import transformers

    tokenizer = tokenizers.Tokenizer.from_file(str(a.tokenizer))
    frame = m["frame"]
    conditions = []
    for case in m["cases"]:
        ids = tokenizer.encode(case["question"], add_special_tokens=False).ids
        for variant in range(suite["attempts_per_case"]):
            attempt = hashlib.sha256(f"palw-quality-v1/{case['id']}/{variant}".encode()).hexdigest()
            conditions.append((case, variant, {"attempt": attempt, "input_ids": ids}))
    jobs = {"records": [row for _, _, row in conditions]}
    baseline_inputs = [frame["prefix"] + frame["middle"] + job["input_ids"] + frame["suffix"]
                       for case, variant, job in conditions if variant == 0]
    common = [a.binary, a.artifact, "--new-tokens", str(suite["max_new_tokens"]), "--eos", str(suite["eos"])]
    if a.metal_buffer_bytes:
        common += ["--metal-buffer-bytes", str(a.metal_buffer_bytes)]
    if a.weight_budget_bytes is not None:
        common += ["--weight-budget-bytes", str(a.weight_budget_bytes)]
    if a.projection_cache_bytes is not None:
        common += ["--projection-cache-bytes", str(a.projection_cache_bytes)]
    if a.metal_shared_weights:
        common.append("--metal-shared-weights")
    kv_options = ["--kv-host-bytes", str(a.kv_host_bytes), "--kv-disk-bytes", str(a.kv_disk_bytes)]
    env = dict(os.environ, RAYON_NUM_THREADS=str(a.threads))
    with tempfile.TemporaryDirectory(prefix="palw-quality-") as temporary:
        work = Path(temporary)
        (work / "frame").write_text(json.dumps(frame))
        (work / "jobs").write_text(json.dumps(jobs))
        (work / "controls").write_text(json.dumps({"records": [{"input_ids": ids} for ids in baseline_inputs]}))
        control_options = kv_options if a.weight_budget_bytes is not None else []
        control_usage = measure_worker([*common, *control_options, "--prompts", work / "controls", "--out", work / "baseline"], env=env)
        control_meta = json.loads((work / "baseline").read_bytes())
        baseline = control_meta.pop("records")
        framed_usage = measure_worker([
            *common, "--attempt-frame", work / "frame", "--trace-positions", "--expect-decoder", m["spec"],
            "--publish-job", work / "result", "--prompts", work / "jobs",
            *kv_options,
        ], env=env)
        product, framed_records = verified_quality_records(work / "result", jobs, m["spec"])
        if a.weight_budget_bytes is not None:
            for meta, count in ((control_meta, len(baseline_inputs)), (product, len(conditions))):
                if meta["weights"]["budget_bytes"] != a.weight_budget_bytes or len(meta["file_kv"]) != count:
                    raise ValueError("quality worker did not apply weight or KV placement")
                if not all(kv["host_payload_bytes"] <= a.kv_host_bytes and kv["file_bytes"] <= a.kv_disk_bytes for kv in meta["file_kv"]):
                    raise ValueError("quality worker exceeded KV budget")
        if a.metal_buffer_bytes and not product.get("metal", {}).get("answered_calls", 0):
            raise ValueError("Metal was requested but no measured operations ran on the GPU")
    torch.set_num_threads(a.threads)
    with fp32_checkpoint(a.source, m) as checkpoint:
        model, loading = transformers.AutoModelForCausalLM.from_pretrained(
            checkpoint, dtype=torch.float32, attn_implementation="eager", trust_remote_code=False,
            local_files_only=True, use_safetensors=True, output_loading_info=True)
        for key in ("missing_keys", "unexpected_keys", "mismatched_keys", "error_msgs"):
            if loading[key]:
                raise ValueError(f"incomplete FP32 checkpoint ({key}): {loading[key][:4]}")
        model.eval()

    # Mixtral's training configuration can request an auxiliary routing loss.
    # Greedy inference consumes only the vocabulary logits.
    if hasattr(model.config, "output_router_logits"):
        model.config.output_router_logits = False

    def score(case, output):
        answer = tokenizer.decode(output, skip_special_tokens=True)
        return {"ids": output, "text": answer, "accepted": normalized(answer) in set(map(normalized, case["accepted"]))}

    def compare(case, record):
        inputs = torch.tensor([record["input_ids"]])
        with torch.inference_mode():
            output = model.generate(input_ids=inputs, attention_mask=torch.ones_like(inputs),
                                    max_new_tokens=suite["max_new_tokens"], do_sample=False, num_beams=1,
                                    eos_token_id=suite["eos"], pad_token_id=suite["eos"],
                                    use_cache=True)[0, inputs.shape[1]:].tolist()
        return {"case": case["id"], "input_ids": record["input_ids"], "integer": score(case, record["generated"]),
                "fp32": score(case, output), "same_tokens": output == record["generated"]}

    controls = []
    for case, ids, record in zip(m["cases"], baseline_inputs, baseline, strict=True):
        if record["input_ids"] != ids:
            raise ValueError("unframed control input mismatch")
        controls.append(compare(case, record))
    results = []
    for (case, variant, job), record in zip(conditions, framed_records, strict=True):
        result = compare(case, record)
        result.update(variant=variant, attempt=job["attempt"], ticket=record["work"]["ticket"], stop=record["work"]["stop"])
        results.append(result)
    counts = {kind: {key: sum(row[key]["accepted"] for row in group) for key in ("integer", "fp32")}
              for kind, group in [("no_digits", controls), ("with_digits", results)]}
    if sha256(a.binary) != runtime_hash:
        raise ValueError("runtime changed during quality comparison")
    return {"model": a.model, "suite_sha256": sha256(a.suite), "decoder_spec": m["spec"],
            "torch": str(torch.__version__), "transformers": transformers.__version__, "tokenizers": tokenizers.__version__,
            "threads": a.threads, "fp32_source_tensor_bytes": fp32_bytes, "max_fp32_weight_bytes": a.max_fp32_weight_bytes,
            "worker_sha256": runtime_hash, "weight_budget_bytes": a.weight_budget_bytes,
            "kv_host_bytes": a.kv_host_bytes, "kv_disk_bytes": a.kv_disk_bytes,
            "placement": {role: {k: meta.get(k) for k in ("weights", "file_kv", "metal")}
                          for role, meta in (("controls", control_meta), ("framed", product))},
            "metal_buffer_bytes": a.metal_buffer_bytes, "framed_batch_seconds": framed_usage["seconds"],
            "framed_peak_rss_bytes": framed_usage["peak_rss_bytes"], "control_worker": control_usage,
            "gpu_answered_calls": product.get("metal", {}).get("answered_calls", 0), "accepted_counts": counts,
            "controls_without_64_digits": controls, "framed": results, "case_comparisons": comparisons(controls, results)}


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for field in ("suite", "artifact", "tokenizer", "source", "binary", "out"):
        p.add_argument("--" + field, required=True, type=Path)
    p.add_argument("--model", required=True)
    p.add_argument("--metal-buffer-bytes", type=int, default=0)
    p.add_argument("--weight-budget-bytes", type=int, help="page both framed jobs and unframed controls under the same weight and KV budgets")
    p.add_argument("--projection-cache-bytes", type=int)
    p.add_argument("--metal-shared-weights", action="store_true")
    p.add_argument("--kv-host-bytes", type=int, default=16 << 20)
    p.add_argument("--kv-disk-bytes", type=int, default=64 << 20)
    p.add_argument("--max-fp32-weight-bytes", type=int, help="reject the FP32 reference before inference if its stored tensors exceed this byte limit after widening")
    p.add_argument("--threads", type=int, default=3)
    args = p.parse_args()
    args.out.write_text(json.dumps(measure(args), indent=2, ensure_ascii=False) + "\n")
