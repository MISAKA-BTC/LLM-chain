#!/usr/bin/env python3
"""Audit native residual-tile replay reports against the QF1 quality suite."""
import argparse
from contextlib import ExitStack
from functools import cache
import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path

from tokenizers import Tokenizer
from measure_decoder_quality import normalized

EVIDENCE = Path(__file__).resolve().parents[5] / "docs/evidence/palw"
QUALITY = EVIDENCE / "pgm1-common-runtime"


def check(directory, tokenizer, runtime=None, model=None, section=None, weight_budget_bytes=None, backend="metal-gqa", projection_cache_bytes=None,
          case_timeout_seconds=None, job_timeout_ms=None, challenge_digits=None, host_budget_bytes=None, host_pool_dir=None):
    with ExitStack() as stack:
        @cache
        def worker():
            executable = shutil.which(os.fspath(runtime))
            if executable is None:
                raise ValueError(f"{runtime}: executable not found")
            stage = stack.enter_context(tempfile.TemporaryDirectory(dir=directory))
            snapshot = Path(stage).resolve() / "worker"
            digest = hashlib.sha256()
            with open(executable, "rb") as src, snapshot.open("xb") as dst:
                before = os.fstat(src.fileno())
                for chunk in iter(lambda: src.read(1 << 20), b""):
                    digest.update(chunk)
                    dst.write(chunk)
                after = os.fstat(src.fileno())
                if (before.st_size, before.st_mtime_ns) != (after.st_size, after.st_mtime_ns):
                    raise ValueError(f"{runtime}: executable changed during snapshot")
            snapshot.chmod(0o500)
            return snapshot, digest.hexdigest()

        return _check(directory, tokenizer, worker if runtime else None, model, section, weight_budget_bytes,
                      backend, projection_cache_bytes, case_timeout_seconds, job_timeout_ms, challenge_digits, host_budget_bytes, host_pool_dir)


def _check(directory, tokenizer, worker, model, section, weight_budget_bytes, backend, projection_cache_bytes,
           case_timeout_seconds, job_timeout_ms, challenge_digits, host_budget_bytes, host_pool_dir):
    if challenge_digits not in (None, 0, 64):
        raise ValueError("challenge digits must be 0 or 64")
    if job_timeout_ms is not None and (worker is None or job_timeout_ms < 0):
        raise ValueError("job timeout needs a runtime and a nonnegative duration in milliseconds")
    if case_timeout_seconds is not None and (worker is None or case_timeout_seconds <= 0):
        raise ValueError("case timeout needs a runtime and a positive duration in seconds")
    if host_budget_bytes is not None and host_budget_bytes <= 0:
        raise ValueError("host budget must be positive")
    if host_pool_dir is not None and (worker is None or host_budget_bytes is None):
        raise ValueError("shared host pool needs a runtime and a host budget")
    if projection_cache_bytes is not None and (projection_cache_bytes < 0 or weight_budget_bytes is None):
        raise ValueError("projection cache needs a nonnegative size and an explicit weight budget")
    raw = tokenizer.read_bytes()
    tokenizer_id = hashlib.blake2b(struct.pack("<Q", len(raw)) + raw, key=b"MISAKA/PALW/BASE0/TOKENIZER/V1\0\0").hexdigest()
    tok = Tokenizer.from_str(raw.decode())
    reference = json.loads((EVIDENCE / "mas1-qf1-native-2026-11-21/qf1-native-tile-artifacts.json").read_bytes())["composite"]
    comparison = json.loads((QUALITY / "quality-qf1-fp32-residual.json").read_bytes())
    fp32_ids = {(r["digits"], r["case"], r["variant"]): r["fp32"]["ids"] for r in comparison["cases"]}
    pinned = json.loads((QUALITY / "quality-qf1-residual-tiles.json").read_bytes())
    pinned_cases = {(r["digits"], r["case"], r["variant"]): r for r in pinned["cases"]}
    suite_bytes = (QUALITY / "quality-suite.json").read_bytes()
    suite = json.loads(suite_bytes)
    cases = next(model["cases"] for model in suite["models"] if model["id"] == "dense")
    accepted = {case["id"]: set(map(normalized, case["accepted"])) for case in cases}
    if worker:
        directory.mkdir(parents=True, exist_ok=True)

    def audit_case(path, row, digits, limit, executed_with=None):
        try:
            report_bytes = path.read_bytes()
            report = json.loads(report_bytes)
        except (OSError, ValueError) as exc:
            raise ValueError(f"{path}: missing or incomplete native replay report") from exc
        if not isinstance(report, dict):
            raise ValueError(f"{path}: expected a native replay report object")
        if (report["class"] != reference["class"] or
                any(report[k] != reference[k] for k in ("descriptor", "inventory", "parent", "adapter_root", "program_sha256", "section_bytes"))):
            raise ValueError(f"{path}: wrong residual-tile identity")
        worker_id = report.get("quality_runtime_sha256")
        if "quality_runtime_sha256" in report and (not isinstance(worker_id, str) or not re.fullmatch("[0-9a-f]{64}", worker_id)):
            raise ValueError(f"{path}: invalid recorded runtime digest")
        weights = report.get("weight_store")
        if weight_budget_bytes is not None and not (
                weights and weights["budget_bytes"] == weight_budget_bytes
                and 0 < weights["floor_bytes"] <= weight_budget_bytes
                and weights["projection_read_bytes"] > 0 and weights["whole_reads"] == 0):
            raise ValueError(f"{path}: unexpected budget or missing streamed projection reads")
        if weight_budget_bytes is not None:
            cached = weights.get("projection_cache_bytes", 0)
            served = weights.get("projection_served_from_cache_bytes", 0)
            reported_limit = weights.get("projection_cache_limit_bytes")
            if reported_limit is not None and reported_limit != (projection_cache_bytes or 0):
                raise ValueError(f"{path}: unexpected projection cache limit")
            if projection_cache_bytes:
                no_rows_fit = reported_limit == projection_cache_bytes and cached == served == 0
                if not (no_rows_fit or 0 < cached <= projection_cache_bytes and served > 0):
                    raise ValueError(f"{path}: unexpected projection cache size or no cached projection reads")
            elif cached != 0 or served != 0:
                raise ValueError(f"{path}: expected uncached projection reads")
        host_usage = {}
        if host_budget_bytes is not None:
            for key in ("executor_reserved_bytes", "process_host_peak_reserved_bytes", "process_host_budget_bytes"):
                value = report.get(key)
                if type(value) is not int or value <= 0:
                    raise ValueError(f"{path}: missing or invalid host reservation {key}")
                host_usage[key] = value
            simultaneous = (weight_budget_bytes or 0) + host_usage["executor_reserved_bytes"]
            if (host_usage["process_host_budget_bytes"] != host_budget_bytes
                    or not simultaneous <= host_usage["process_host_peak_reserved_bytes"] <= host_budget_bytes):
                raise ValueError(f"{path}: host reservation differs from requested budget")
        tokens = report["output_ids"]
        hashes = report["logits_sha256"]
        recorded = pinned_cases[digits, row["case"], row["variant"]]
        if any(report[k] != recorded[k] for k in ("output_ids", "logits_sha256", "stop")):
            raise ValueError(f"{path}: output IDs, full-vocabulary logits or stop differ from pinned replay")
        counters = {k: report[k] for k in ("metal_answered_calls", "metal_handed_back_calls") if k in report}
        if backend == "metal-gqa":
            if len(counters) != 2 or counters["metal_answered_calls"] <= 0 or counters["metal_handed_back_calls"] < 0:
                raise ValueError(f"{path}: missing or invalid Metal counters")
        elif counters:
            raise ValueError(f"{path}: CPU replay contains Metal counters")
        if backend == "scalar-cpu":
            calls = report.get("scalar_projection_calls")
            if type(calls) is not int or calls <= 0:
                raise ValueError(f"{path}: missing scalar CPU projections")
            counters["scalar_projection_calls"] = calls
        elif "scalar_projection_calls" in report:
            raise ValueError(f"{path}: unexpected scalar CPU replay")
        eos = (151643, 151645)
        if (report["input_ids"] != row["input_ids"] or not 0 < len(tokens) <= limit or
                any(type(t) is not int or not 0 <= t < 151936 for t in tokens) or
                len(hashes) != len(tokens) or any(len(bytes.fromhex(h)) != 32 for h in hashes) or
                any(t in eos for t in tokens[:-1]) or report["stop"] != ("Eos" if tokens[-1] in eos else "Limit") or
                (report["stop"] == "Limit" and len(tokens) != limit)):
            raise ValueError(f"{path}: wrong input, output length, backend or termination")
        if executed_with is not None:
            worker_id = executed_with
            report["quality_runtime_sha256"] = worker_id
            report_bytes = (json.dumps(report, ensure_ascii=False, indent=2) + "\n").encode()
            path.write_bytes(report_bytes)
        answer = tok.decode(tokens)
        return dict(case=row["case"], variant=row["variant"], digits=digits, attempt=row["attempt"],
                    report_sha256=hashlib.sha256(report_bytes).hexdigest(), input_tokens=len(row["input_ids"]),
                    output_ids=tokens, text=answer, accepted=normalized(answer) in accepted[row["case"]],
                    stop=report["stop"], matches_fp32_ids=tokens == fp32_ids[digits, row["case"], row["variant"]],
                    logits_sha256=hashes, **counters, **host_usage, **({"runtime_sha256": worker_id} if worker_id else {}),
                    **({"weight_store": weights} if weights is not None else {}))

    output = []
    input_reports = {}
    for name, digits in (("quality-qf1", 64), ("quality-qf1-control", 0)):
        if challenge_digits is not None and digits != challenge_digits:
            continue
        filename = name + ".json"
        baseline_bytes = (QUALITY / filename).read_bytes()
        if hashlib.sha256(baseline_bytes).hexdigest() != comparison["input_reports"][filename]:
            raise ValueError(f"{name}: input report differs from the FP32 comparison")
        input_reports[filename] = comparison["input_reports"][filename]
        baseline = json.loads(baseline_bytes)
        if baseline["tokenizer"] != tokenizer_id or baseline["class_id"] != reference["parent"]:
            raise ValueError("wrong baseline identity")
        attempts = suite["attempts_per_case"] if digits else 1
        expected = [(case["id"], i) for case in cases for i in range(attempts)]
        if (baseline["suite_sha256"] != hashlib.sha256(suite_bytes).hexdigest() or
                baseline["generation_limit"] != suite["max_new_tokens"] or baseline["challenge_digits"] != digits or
                [(row["case"], row["variant"]) for row in baseline["cases"]] != expected):
            raise ValueError(f"{name}: unexpected quality cases or generation limit")
        for row in baseline["cases"]:
            path = directory / f"{digits}-{row['case']}-{row['variant']}.report"
            if worker and not path.exists():
                with tempfile.TemporaryDirectory(dir=directory) as stage:
                    ids = Path(stage) / "input.json"
                    ids.write_text(json.dumps(row["input_ids"]))
                    executable, worker_id = worker()
                    command = [executable, "replay-tiles", model, section, ids, str(baseline["generation_limit"])]
                    if backend == "metal-gqa":
                        command.extend([backend, str(512 << 20)])
                    elif backend == "scalar-cpu":
                        command.append("--scalar-cpu")
                    if weight_budget_bytes is not None:
                        command.extend(["--weight-budget-bytes", str(weight_budget_bytes)])
                    if host_budget_bytes is not None:
                        command.extend(["--host-budget-bytes", str(host_budget_bytes)])
                    if host_pool_dir is not None:
                        command.extend(["--host-pool-dir", host_pool_dir])
                    if projection_cache_bytes is not None:
                        command.extend(["--projection-cache-bytes", str(projection_cache_bytes)])
                    if job_timeout_ms is not None:
                        command.extend(["--job-timeout-ms", str(job_timeout_ms)])
                    staged = Path(stage) / "report"
                    with staged.open("xb") as stream:
                        try:
                            subprocess.run(command, env=dict(os.environ, RAYON_NUM_THREADS="3"), stdout=stream,
                                           check=True, timeout=case_timeout_seconds)
                        except subprocess.CalledProcessError as exc:
                            raise ValueError(f"{path.name}: replay exited with status {exc.returncode}") from exc
                        except subprocess.TimeoutExpired as exc:
                            raise ValueError(f"{path.name}: replay exceeded {case_timeout_seconds} seconds") from exc
                    audited = audit_case(staged, row, digits, baseline["generation_limit"], executed_with=worker_id)
                    try:
                        os.link(staged, path)
                    except FileExistsError:
                        pass  # Audit the report that actually won publication below.
                    else:
                        output.append(audited)
                        continue
            output.append(audit_case(path, row, digits, baseline["generation_limit"]))
    result = dict(class_id=reference["class"], descriptor=reference["descriptor"], inventory=reference["inventory"],
                  parent=reference["parent"], input_reports=input_reports,
                  tokenizer=tokenizer_id, suite_sha256=hashlib.sha256(suite_bytes).hexdigest(),
                  scope="Native integer residual-tile inference on the fixed QF1 quality inputs.", cases=output)
    if challenge_digits is not None:
        result["challenge_digits"] = challenge_digits
    for digits, key in ((64, "accepted_hex64"), (0, "accepted_control")):
        if challenge_digits is None or challenge_digits == digits:
            result[key] = sum(row["accepted"] for row in output if row["digits"] == digits)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", type=Path)
    parser.add_argument("tokenizer", type=Path)
    parser.add_argument("--runtime", type=Path)
    parser.add_argument("--model", type=Path)
    parser.add_argument("--section", type=Path)
    parser.add_argument("--projection-cache-bytes", type=int, help="reserve projection cache inside the weight budget and audit its use")
    parser.add_argument("--challenge-digits", type=int, choices=(0, 64), help="check one complete challenge group (default: both)")
    parser.add_argument("--backend", choices=("cpu", "scalar-cpu", "metal-gqa"), default="metal-gqa")
    parser.add_argument("--weight-budget-bytes", type=int, help="run and audit the candidate using this explicit parent weight budget")
    parser.add_argument("--host-budget-bytes", type=int, help="run and audit each case under this host reservation limit")
    parser.add_argument("--host-pool-dir", type=Path, help="share the host budget with cooperating runtime processes")
    parser.add_argument("--job-timeout-ms", type=int, help="cooperative execution deadline for each newly started runtime job")
    parser.add_argument("--case-timeout-seconds", type=int, help="terminate an unfinished replay after this many seconds per case")
    args = parser.parse_args()
    if len({bool(args.runtime), bool(args.model), bool(args.section)}) != 1:
        parser.error("run with --runtime, --model and --section together")
    result = check(args.reports, args.tokenizer, args.runtime, args.model, args.section,
                   weight_budget_bytes=args.weight_budget_bytes, backend=args.backend,
                   projection_cache_bytes=args.projection_cache_bytes, case_timeout_seconds=args.case_timeout_seconds,
                   job_timeout_ms=args.job_timeout_ms, challenge_digits=args.challenge_digits,
                   host_budget_bytes=args.host_budget_bytes, host_pool_dir=args.host_pool_dir)
    print(json.dumps(result, ensure_ascii=False, indent=2))
