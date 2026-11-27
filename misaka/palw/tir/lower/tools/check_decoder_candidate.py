#!/usr/bin/env python3
"""Exercise a pinned HEX64 model candidate through producer and independent Panel processes."""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import tempfile
import time

from check_decoder_work import check, require
from measure_worker import measure_worker
from export_ticket_tile import export, export_end, export_readout


def file_hash(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def check_terminals(checker, replay, spec, work):
    path = work / "end.bin"
    measurements = []
    for index, record in enumerate(replay["records"]):
        start = time.monotonic()
        path.write_bytes(export_end(replay, index))
        result = subprocess.check_output([checker, "check-end", path, spec, record["attempt"], record["work"]["ticket"]], text=True)
        generated = record["generated"]
        require(result.split() == [record["work"]["stop"], str(len(generated)), str(generated[-1])],
                f"record {index}: Court terminal differs from replay")
        measurements.append({"record": index, "stop": record["work"]["stop"], "answer_length": len(generated),
                             "opening_bytes": path.stat().st_size, "material_and_check_seconds": round(time.monotonic() - start, 3)})
    return measurements


def measure(args, work):
    tokenizer = args.tokenizer.read_bytes()
    tokenizer_id = hashlib.blake2b(struct.pack("<Q", len(tokenizer)) + tokenizer,
                                   key=b"MISAKA/PALW/BASE0/TOKENIZER/V1\0\0").hexdigest()
    jobs = work / "jobs.json"
    frame = work / "frame.json"
    jobs.write_bytes(args.jobs.read_bytes())
    frame.write_bytes(args.frame.read_bytes())
    fixed_jobs = json.loads(jobs.read_bytes())
    runtime = args.runtime.resolve(strict=True)
    model = args.artifact.resolve(strict=True)
    model_hash = file_hash(model)
    binary_hash = file_hash(runtime)
    common = [runtime, model, "--new-tokens", str(args.limit), "--attempt-frame", frame]
    if args.eos is not None:
        common += ["--eos", str(args.eos)]
    description = json.loads(subprocess.check_output([*common, "--describe-decoder"]))
    require(description["digest"] == args.spec, "candidate decoder differs from pinned specification")
    require(description["tokenizer_id"] == tokenizer_id, "candidate tokenizer differs from artifact")
    common += ["--trace-positions", "--expect-decoder", args.spec, "--kv-host-bytes", str(args.kv_host_bytes),
               "--kv-disk-bytes", str(args.kv_disk_bytes)]
    if args.fixed_target is not None:
        common += ["--fixed-target", args.fixed_target]
    if args.deadline_ms is not None:
        common += ["--deadline-ms", str(args.deadline_ms)]
    producer = work / "producer"
    panel = work / "panel"
    producer_usage = measure_worker([*common, "--prompts", jobs, "--publish-job", producer])
    original = json.loads((producer / "report.json").read_bytes())
    rows = producer / "readout.i32le"
    require(original["decoder_spec"] == description, "producer descriptor mismatch")
    with rows.open("rb") as stream:
        check(original, fixed_jobs, stream, args.spec, args.fixed_target)
    first = original["records"][0]
    position = len(first["input_ids"]) - 1
    tile = first["trace_positions"][position]["readout_first_tile"]
    options = ["--weight-budget-bytes", str(args.panel_weight_bytes), "--open-trace-tile", f"0,{position},{tile}"]
    if args.metal_buffer_bytes is not None:
        options += ["--metal-buffer-bytes", str(args.metal_buffer_bytes)]
    panel_usage = measure_worker([*common, *options, "--prompts", producer / "report.json", "--replay-inputs", jobs,
                                  "--replay-readout", rows, "--publish-job", panel])
    replay = json.loads((panel / "report.json").read_bytes())
    require(replay["decoder_spec"] == description and replay["records"] == original["records"], "Panel replay mismatch")
    with rows.open("rb") as stream:
        check(replay, fixed_jobs, stream, args.spec, args.fixed_target)
    if args.metal_buffer_bytes is not None:
        require(replay["metal"]["answered_calls"] > 0, "Metal did not execute any measured operations")
    start = time.monotonic()
    opening, row = work / "tile.bin", work / "row.bin"
    opening.write_bytes(export(replay))
    with rows.open("rb") as stream:
        row.write_bytes(export_readout(replay, stream))
    ticket = first["work"]["ticket"]
    checker = args.court_checker.resolve(strict=True)
    checker_hash = file_hash(checker)
    court_args = [checker, "check-readout", opening, row, args.spec, first["attempt"]]
    subprocess.run([*court_args, ticket, str(position), "0"], stdout=subprocess.PIPE, check=True)
    wrong = bytes([int(ticket[:2], 16) ^ 1]).hex() + ticket[2:]
    refusal = subprocess.run([*court_args, wrong, str(position), "0"], capture_output=True)
    require(refusal.returncode == 1, "Court accepted a different ticket or failed unexpectedly")
    court_seconds = time.monotonic() - start
    terminals = check_terminals(checker, replay, args.spec, work)
    require(file_hash(checker) == checker_hash, "Court executable changed during comparison")
    require(file_hash(model) == model_hash and file_hash(runtime) == binary_hash, "candidate inputs changed during comparison")
    return {
        "scope": "Local HEX64 technical trial of the supplied jobs. BFT decision, activation and chain credit are unmeasured.",
        "artifact_sha256": model_hash, "runtime_sha256": binary_hash, "tokenizer_sha256": hashlib.sha256(tokenizer).hexdigest(),
        "jobs_sha256": file_hash(jobs), "frame_sha256": file_hash(frame), "decoder_spec": description,
        "terminal_checks": terminals,
        "sampled_readout": {"record": 0, "position": position, "first_lane": 0, "tile_index": tile,
                            "opening_bytes": opening.stat().st_size, "row_evidence_bytes": row.stat().st_size,
                            "wrong_ticket_exit": refusal.returncode, "checker_sha256": checker_hash,
                            "material_and_check_seconds": round(court_seconds, 3)},
        "producer_seconds": producer_usage["seconds"], "panel_seconds": panel_usage["seconds"],
        "producer_peak_rss_bytes": producer_usage["peak_rss_bytes"], "panel_peak_rss_bytes": panel_usage["peak_rss_bytes"],
        "readout_sha256": file_hash(rows), "producer_file_kv": original["file_kv"], "panel_file_kv": replay["file_kv"],
        "panel_weights": replay["weights"], "panel_metal": replay.get("metal"),
        "attempts": [{"attempt": r["attempt"], "input_tokens": len(r["input_ids"]), "output_ids": r["generated"],
                      "work": r["work"]} for r in original["records"]],
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("runtime", "artifact", "tokenizer", "frame", "jobs"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--court-checker", type=Path, required=True, help="model-free palw-check-ticket-tile executable")
    parser.add_argument("spec", help="independently pinned HEX64 decoder digest")
    for flag in ("limit", "panel-weight-bytes", "kv-host-bytes", "kv-disk-bytes"):
        parser.add_argument("--" + flag, required=True, type=int)
    parser.add_argument("--eos", type=int)
    parser.add_argument("--fixed-target", help="independently pinned 33-byte big-endian EXEC target in hex")
    parser.add_argument("--deadline-ms", type=int, help="apply this deadline separately to each publication worker")
    parser.add_argument("--metal-buffer-bytes", type=int, help="require a Metal Panel with at least one GPU operation")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="palw-candidate-") as temporary:
        try:
            result = measure(args, Path(temporary))
        except (ValueError, OSError, subprocess.CalledProcessError, KeyError, TypeError, struct.error) as error:
            parser.exit(1, f"candidate check failed: {error}\n")
    print(json.dumps(result, indent=2))
