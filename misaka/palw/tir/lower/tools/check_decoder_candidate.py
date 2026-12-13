#!/usr/bin/env python3
"""Exercise a pinned HEX64 model candidate through producer and independent Panel processes."""
import argparse
from contextlib import ExitStack
import hashlib
import json
import os
import shutil
from pathlib import Path
import struct
import subprocess
import tempfile
import time

from check_decoder_work import check_report, measure_readout, require
from decoder_report import DecoderReport, record_digest
from measure_worker import measure_worker
from export_ticket_tile import descriptor_fields, export, export_end, export_readout


def file_hash(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def file_storage(info):
    return {"logical_bytes": info.st_size, "allocated_bytes": info.st_blocks * 512 if hasattr(info, "st_blocks") else None}


def pinned_file_storage(path, expected_hash):
    with path.open("rb") as stream:
        require(hashlib.file_digest(stream, "sha256").hexdigest() == expected_hash,
                f"candidate input changed during comparison: {path.name}")
        return file_storage(os.fstat(stream.fileno()))


def published_storage(directory, budget):
    files = {}
    retained = None
    for path in sorted(directory.iterdir()):
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"unexpected published file: {path.name}")
        info = path.stat()
        if path.name == ".palw-retained-quota-v1":
            require(info.st_size == 8 and info.st_nlink >= 2, "invalid retained output quota marker")
            retained = int.from_bytes(path.read_bytes(), "little")
            continue
        files[path.name] = file_storage(info)
    logical = sum(item["logical_bytes"] for item in files.values())
    require(budget is None or logical <= budget, "published files exceed the requested worker output budget")
    require(retained is None or retained == logical, "retained charge differs from published payload")
    allocated = [item["allocated_bytes"] for item in files.values()]
    return {"budget_bytes": budget, "logical_bytes": logical, "retained_charge_bytes": retained,
            "allocated_bytes": sum(allocated) if None not in allocated else None, "files": files}


def tokenizer_hashes(path):
    identity = hashlib.blake2b(key=b"MISAKA/PALW/BASE0/TOKENIZER/V1\0\0")
    sha = hashlib.sha256()
    with path.open("rb") as source:
        length = os.fstat(source.fileno()).st_size
        identity.update(struct.pack("<Q", length))
        consumed = 0
        while chunk := source.read(1 << 20):
            identity.update(chunk)
            sha.update(chunk)
            consumed += len(chunk)
    require(consumed == length, "tokenizer size changed while reading")
    return identity.hexdigest(), sha.hexdigest()


def check_terminal(checker, description, record, index, spec, work):
    path = work / "end.bin"
    start = time.monotonic()
    path.write_bytes(export_end({"decoder_spec": description, "records": [record]}, 0))
    result = subprocess.check_output([checker, "check-end", path, spec, record["attempt"], record["work"]["ticket"]], text=True)
    generated = record["generated"]
    require(result.split() == [record["work"]["stop"], str(len(generated)), str(generated[-1])],
            f"record {index}: Court terminal differs from replay")
    return {"record": index, "stop": record["work"]["stop"], "answer_length": len(generated),
            "opening_bytes": path.stat().st_size, "opening_sha256": file_hash(path),
            "material_and_check_seconds": round(time.monotonic() - start, 3)}


def check_changed_readout(checker, opening, row, desc, attempt, ticket, position, first_lane, work):
    """Change only the last opened i32 lane, keeping the submitted Ticket and both paths."""
    prefix = b"PALWROW1" + descriptor_fields(desc)
    material = bytearray(row.read_bytes())
    lanes = min(64, desc["width"] - first_lane)
    require(0 < lanes and material.startswith(prefix) and len(material) >= len(prefix) + 4 * lanes,
            "cannot locate sampled Readout values")
    material[len(prefix) + 4 * (lanes - 1)] ^= 1
    changed = work / "changed-row.bin"
    changed.write_bytes(material)
    result = subprocess.run([checker, "check-readout", opening, changed, desc["digest"], attempt, ticket,
                             str(position), str(first_lane)], capture_output=True, text=True)
    require(result.returncode == 1 and "Readout fragment differs from ticket root" in result.stderr,
            f"Court did not reject the changed Readout under the original Ticket: {result.stderr.strip()}")
    return {"lane": first_lane + lanes - 1, "exit": result.returncode}


def readout_coordinate(value):
    try:
        record, decision, lane = map(int, value.split(","))
    except ValueError as error:
        raise argparse.ArgumentTypeError("expected RECORD,DECISION,FIRST_LANE") from error
    if min(record, decision, lane) < 0 or lane % 64:
        raise argparse.ArgumentTypeError("expected nonnegative coordinates and a 64-aligned first lane")
    return record, decision, lane


def measure(args, work, court_directory=None):
    require(not args.metal_shared_weights or args.metal_buffer_bytes is not None, "shared Panel weights require a Metal buffer budget")
    if args.producer_metal_shared_weights:
        require(args.producer_metal_buffer_bytes is not None and args.producer_weight_bytes is not None,
                "shared producer weights require Metal and weight budgets")
    projection_flags, helper_hashes = {}, {}
    for role, metal in (("producer", args.producer_metal_buffer_bytes), ("panel", args.metal_buffer_bytes)):
        helper = getattr(args, role + "_projection_helper")
        tile = getattr(args, role + "_projection_tile_bytes")
        require((helper is None) == (tile is None), f"supply both {role} projection helper and tile size")
        minimum = getattr(args, role + "_projection_min_weight_bytes")
        require(minimum is None or (helper is not None and minimum > 0), f"invalid {role} minimum projection size")
        scalar = getattr(args, role + "_scalar_cpu")
        require(not scalar or (metal is None and helper is None), f"{role} scalar CPU conflicts with GPU execution")
        projection_flags[role] = ["--scalar-cpu"] if scalar else []
        if helper is not None:
            require(metal is None and 0 < tile <= 8 << 20, f"invalid {role} projection provider configuration")
            helper = helper.resolve(strict=True)
            helper_hashes[role] = (helper, file_hash(helper))
            projection_flags[role] = ["--projection-helper", helper, "--projection-tile-bytes", str(tile)]
            if minimum is not None:
                projection_flags[role] += ["--projection-min-weight-bytes", str(minimum)]
    tokenizer_id, tokenizer_sha256 = tokenizer_hashes(args.tokenizer)
    jobs = work / "jobs.json"
    frame = work / "frame.json"
    shutil.copyfile(args.jobs, jobs)
    shutil.copyfile(args.frame, frame)
    jobs_hash = file_hash(jobs)
    job_count = sum(1 for _ in DecoderReport(jobs).records())
    runtime = args.runtime.resolve(strict=True)
    model = args.artifact.resolve(strict=True)
    model_hash = file_hash(model)
    binary_hash = file_hash(runtime)
    common = [runtime, model, "--new-tokens", str(args.limit), "--attempt-frame", frame]
    if args.eos is not None:
        common += ["--eos", str(args.eos)]
    producer_options = [] if args.producer_weight_bytes is None else ["--weight-budget-bytes", str(args.producer_weight_bytes)]
    if args.producer_projection_cache_bytes is not None:
        require(args.producer_weight_bytes is not None, "producer projection cache requires a weight budget")
        producer_options += ["--projection-cache-bytes", str(args.producer_projection_cache_bytes)]
    description = json.loads(subprocess.check_output([*common, *producer_options, "--describe-decoder"]))
    require(description["digest"] == args.spec, "candidate decoder differs from pinned specification")
    require(description["tokenizer_id"] == tokenizer_id, "candidate tokenizer differs from artifact")
    common += ["--trace-positions", "--expect-decoder", args.spec, "--kv-host-bytes", str(args.kv_host_bytes),
               "--kv-disk-bytes", str(args.kv_disk_bytes)]
    placement_limits = {}
    for pool in ("host", "scratch", "retained"):
        directory = getattr(args, pool + "_pool_directory")
        capacity = getattr(args, pool + "_pool_bytes")
        require((directory is None) == (capacity is None), f"supply both {pool} pool directory and capacity")
        if directory is not None:
            require(capacity > 0, f"{pool} pool capacity must be positive")
            common.extend([f"--{pool}-pool-directory", directory, f"--{pool}-pool-bytes", str(capacity)])
            placement_limits[pool + "_pool_bytes"] = capacity
    if args.record_resources:
        common.append("--record-resources")
    if args.fixed_target is not None:
        common += ["--fixed-target", args.fixed_target]
    if args.deadline_ms is not None:
        common += ["--deadline-ms", str(args.deadline_ms)]
    producer = work / "producer"
    panel = work / "panel"
    if args.producer_metal_buffer_bytes is not None:
        producer_options += ["--metal-buffer-bytes", str(args.producer_metal_buffer_bytes)]
    if args.producer_metal_shared_weights:
        producer_options.append("--metal-shared-weights")
    if args.producer_output_bytes is not None:
        producer_options += ["--output-budget-bytes", str(args.producer_output_bytes)]
    selected, decision, lane = args.readout_sample
    require(selected < job_count and decision < args.limit and lane < description["width"],
            "Readout sample outside the job batch, generation limit or model width")
    producer_options += projection_flags["producer"]
    producer_usage = measure_worker([*common, *producer_options, "--prompts", jobs, "--publish-job", producer])
    rows = producer / "readout.i32le"
    attempts, record_hashes = [], []
    position = tile = None

    batch_records_hash = hashlib.sha256()

    def capture_producer(index, record):
        nonlocal position, tile
        if index == selected:
            require(decision < len(record["generated"]), "Readout sample follows the actual end of the selected job")
            position = len(record["input_ids"]) - 1 + decision
            tile = record["trace_positions"][position]["readout_first_tile"] + lane // 64
        attempts.append({"attempt": record["attempt"], "input_tokens": len(record["input_ids"]),
                         "output_ids": record["generated"], "work": record["work"]})
        record_hashes.append(record_digest(record))
        batch_records_hash.update(record_hashes[-1])

    original = check_report(producer / "report.json", description, jobs, rows, args.spec, args.fixed_target, capture_producer,
                            artifact=model)
    def check_helper(role, metadata):
        if role not in helper_hashes:
            return
        stats = metadata["projection_worker"]
        minimum = getattr(args, role + "_projection_min_weight_bytes") or 0
        require(stats.get("min_weight_bytes", 0) == minimum, f"{role} helper projection threshold differs")
        if stats["acknowledged_dispatches"] <= 0:
            skipped = stats.get("below_minimum_projections", 0)
            detail = (f"{skipped} projections ({stats['below_minimum_weight_bytes']} weight bytes) "
                      f"ran on CPU below the {minimum}-byte minimum" if skipped else "no eligible projections were dispatched")
            raise ValueError(f"{role} helper did not execute a projection: {detail}")

    check_helper("producer", original)
    producer_kv, producer_weights = original["file_kv"], original.get("weights")
    ticket, attempt = attempts[selected]["work"]["ticket"], attempts[selected]["attempt"]
    if args.producer_metal_buffer_bytes is not None:
        require(original["metal"]["answered_calls"] > 0, "Metal did not execute any measured producer operations")
    if args.producer_metal_shared_weights:
        require(original["metal"].get("shared_weights_requested") is True, "producer did not enable shared weight staging")
    if args.producer_weight_bytes is not None:
        require(producer_weights and producer_weights["budget_bytes"] == args.producer_weight_bytes,
                "producer did not use the requested weight placement")
    options = ["--weight-budget-bytes", str(args.panel_weight_bytes), "--open-trace-tile", f"{selected},{position},{tile}"]
    if args.panel_projection_cache_bytes is not None:
        options += ["--projection-cache-bytes", str(args.panel_projection_cache_bytes)]
    if args.metal_buffer_bytes is not None:
        options += ["--metal-buffer-bytes", str(args.metal_buffer_bytes)]
    if args.metal_shared_weights:
        options.append("--metal-shared-weights")
    if args.panel_output_bytes is not None:
        options += ["--output-budget-bytes", str(args.panel_output_bytes)]
    options += projection_flags["panel"]
    panel_usage = measure_worker([*common, *options, "--prompts", producer / "report.json", "--replay-inputs", jobs,
                                  "--replay-readout", rows, "--publish-job", panel])
    checker = args.court_checker.resolve(strict=True)
    checker_hash = file_hash(checker)
    terminals, opening_records = [], []

    def check_panel(index, record):
        require(record_digest(record) == record_hashes[index], f"record {index}: Panel replay mismatch")
        terminals.append(check_terminal(checker, description, record, index, args.spec, work))
        if court_directory is not None:
            shutil.copyfile(work / "end.bin", court_directory / f"end-{index}.bin")
        opening_records.append(record if index == selected else None)

    # The replay worker compares each row to the submission and publishes its verified report.
    verified_hash = hashlib.sha256()
    replay = check_report(panel / "report.json", description, jobs, rows, args.spec, args.fixed_target, check_panel, verified_hash,
                          artifact=model)
    expected_positions = {"executed_prefill": sum(job["input_tokens"] for job in attempts),
                          "executed_decode": sum(len(job["output_ids"]) - 1 for job in attempts), "restored": 0}
    position_counts = {}
    scalar_calls = {}
    for role, metadata in (("producer", original), ("panel", replay)):
        if getattr(args, role + "_scalar_cpu"):
            count = metadata.get("scalar_projection_calls")
            require(type(count) is int and count > 0, f"{role} did not execute scalar projections")
            require(metadata.get("metal") is None and metadata.get("projection_worker") is None,
                    f"{role} reported GPU execution in scalar CPU mode")
            scalar_calls[role] = count
        if "position_counts" in metadata:
            counts = metadata["position_counts"]
            require(counts == expected_positions and all(type(n) is int for n in counts.values()),
                    f"{role} executed positions differ from the fresh workload")
            position_counts[role] = counts
        if args.host_pool_bytes is not None:
            host = metadata["host_placement"]
            require(host["pool_capacity_bytes"] == args.host_pool_bytes
                    and 0 < host["worker_peak_reserved_bytes"] <= args.host_pool_bytes
                    and host["worker_remaining_reserved_bytes"] == 0, f"{role} host placement or release differs")
        if args.scratch_pool_bytes is not None:
            require(metadata["scratch_pool_capacity_bytes"] == args.scratch_pool_bytes, f"{role} scratch pool differs")
    require(not position_counts or len(position_counts) == 2, "incomplete execution position counts")
    check_helper("panel", replay)
    for role, (path, digest) in helper_hashes.items():
        require(file_hash(path) == digest, f"{role} projection helper changed during trial")
    for role, weights, limit in (("producer", producer_weights, args.producer_projection_cache_bytes),
                                 ("Panel", replay["weights"], args.panel_projection_cache_bytes)):
        if limit is not None:
            require(weights["projection_cache_limit_bytes"] == limit and 0 <= weights["projection_cache_bytes"] <= limit,
                    f"{role} projection cache differs from requested limit")
    replay["records"] = opening_records
    if args.metal_buffer_bytes is not None:
        require(replay["metal"]["answered_calls"] > 0, "Metal did not execute any measured operations")
    if args.metal_shared_weights:
        require(replay["metal"].get("shared_weights_requested") is True, "Panel did not enable shared weight staging")
    start = time.monotonic()
    opening, row = work / "tile.bin", work / "row.bin"
    opened = replay["trace_opening"]
    require((opened["record"], opened["position"], opened["index"]) == (selected, position, tile),
            "Panel returned a different Readout sample")
    opening.write_bytes(export(replay))
    with rows.open("rb") as stream:
        row.write_bytes(export_readout(replay, stream, [len(a["output_ids"]) for a in attempts]))
    court_args = [checker, "check-readout", opening, row, args.spec, attempt]
    subprocess.run([*court_args, ticket, str(position), str(lane)], stdout=subprocess.PIPE, check=True)
    changed_readout = check_changed_readout(checker, opening, row, description, attempt, ticket, position, lane, work)
    wrong = bytes([int(ticket[:2], 16) ^ 1]).hex() + ticket[2:]
    refusal = subprocess.run([*court_args, wrong, str(position), str(lane)], capture_output=True)
    require(refusal.returncode == 1, "Court accepted a different ticket or failed unexpectedly")
    other_job_exit = None
    if len(attempts) > 1:
        other = attempts[(selected + 1) % len(attempts)]
        check_other = [checker, "check-readout", opening, row, args.spec, other["attempt"], other["work"]["ticket"],
                       str(position), str(lane)]
        other_job_exit = subprocess.run(check_other, capture_output=True).returncode
        require(other_job_exit == 1, "Court accepted the opening for another job or failed unexpectedly")
    court_seconds = time.monotonic() - start
    if court_directory is not None:
        for path in (opening, row):
            shutil.copyfile(path, court_directory / path.name)
    require(file_hash(checker) == checker_hash, "Court executable changed during comparison")
    model_storage = {"artifact": pinned_file_storage(model, model_hash),
                     "tokenizer": pinned_file_storage(args.tokenizer, tokenizer_sha256)}
    require(file_hash(runtime) == binary_hash, "candidate runtime changed during comparison")
    storage = {"producer": published_storage(producer, args.producer_output_bytes),
               "panel": published_storage(panel, args.panel_output_bytes)}
    if args.retained_pool_directory is not None:
        charges = [usage["retained_charge_bytes"] for usage in storage.values()]
        require(None not in charges and sum(charges) <= args.retained_pool_bytes, "retained payload charge missing or over capacity")
    readout_sha256, core_readout = measure_readout(rows, attempts, description["width"])
    require(readout_sha256 == verified_hash.hexdigest(), "Readout changed after Panel verification")
    require(file_hash(jobs) == jobs_hash, "assigned jobs changed during trial")
    return {
        "scope": "Local HEX64 technical trial of the supplied jobs. BFT decision, activation and chain credit are unmeasured.",
        "artifact_sha256": model_hash, "runtime_sha256": binary_hash, "tokenizer_sha256": tokenizer_sha256,
        "jobs_sha256": jobs_hash, "frame_sha256": file_hash(frame), "decoder_spec": original["decoder_spec"],
        "worker_limits": {**placement_limits, "kv_host_bytes": args.kv_host_bytes, "kv_disk_bytes": args.kv_disk_bytes,
                          "deadline_ms": args.deadline_ms, "retained_pool_bytes": args.retained_pool_bytes,
                          "rayon_num_threads": os.environ.get("RAYON_NUM_THREADS"), "record_resources": args.record_resources},
        "terminal_checks": terminals,
        "host_placement": {role: metadata.get("host_placement") for role, metadata in (("producer", original), ("panel", replay))},
        "model_storage": model_storage, "published_storage": storage,
        "sampled_readout": {"record": selected, "decision": decision, "position": position, "first_lane": lane, "tile_index": tile,
                            "opening_bytes": opening.stat().st_size, "row_evidence_bytes": row.stat().st_size,
                            "opening_sha256": file_hash(opening), "row_evidence_sha256": file_hash(row),
                            "changed_readout": changed_readout, "wrong_ticket_exit": refusal.returncode, "other_job_exit": other_job_exit, "checker_sha256": checker_hash,
                            "material_and_check_seconds": round(court_seconds, 3)},
        "producer_seconds": producer_usage["seconds"], "panel_seconds": panel_usage["seconds"],
        "producer_peak_rss_bytes": producer_usage["peak_rss_bytes"], "panel_peak_rss_bytes": panel_usage["peak_rss_bytes"],
        "records_sha256": batch_records_hash.hexdigest(), "readout_sha256": readout_sha256, "core_readout": core_readout, "producer_file_kv": producer_kv, "panel_file_kv": replay["file_kv"],
        **({"scalar_projection_calls": scalar_calls} if scalar_calls else {}),
        **({"position_counts": position_counts} if position_counts else {}),
        "positions_per_second": {role: {"prefill": metadata["prefill_positions_per_s"], "decode": metadata["decode_positions_per_s"]}
                                 for role, metadata in (("producer", original), ("panel", replay))},
        "projection_helper_sha256": {role: item[1] for role, item in helper_hashes.items()},
        "producer_projection_worker": original.get("projection_worker"), "panel_projection_worker": replay.get("projection_worker"),
        "producer_metal": original.get("metal"), "producer_weights": producer_weights, "panel_weights": replay["weights"], "panel_metal": replay.get("metal"),
        "attempts": attempts,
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
    for role in ("producer", "panel"):
        parser.add_argument(f"--{role}-scalar-cpu", action="store_true", help=f"use unfused CPU reference projections for the {role}")
        parser.add_argument(f"--{role}-projection-helper", type=Path, help=f"require a wgpu projection worker for the {role}")
        parser.add_argument(f"--{role}-projection-tile-bytes", type=int)
        parser.add_argument(f"--{role}-projection-min-weight-bytes", type=int, help="keep smaller projections on the CPU")
        parser.add_argument(f"--{role}-projection-cache-bytes", type=int, help=f"retain projection rows inside the {role} weight budget")
        parser.add_argument(f"--{role}-output-bytes", type=int, help=f"limit total logical bytes published by the {role}")
    for pool in ("host", "scratch"):
        parser.add_argument(f"--{pool}-pool-directory", type=Path, help=f"shared {pool} ledger for both workers")
        parser.add_argument(f"--{pool}-pool-bytes", type=int, help=f"capacity of the shared {pool} ledger")
    parser.add_argument("--retained-pool-directory", type=Path, help="shared ledger for both completed worker outputs")
    parser.add_argument("--retained-pool-bytes", type=int, help="logical retained payload capacity shared with other jobs")
    parser.add_argument("--producer-weight-bytes", type=int, help="limit weight placement for CPU description and production")
    parser.add_argument("--producer-metal-buffer-bytes", type=int, help="require a Metal producer with at least one GPU operation")
    parser.add_argument("--producer-metal-shared-weights", action="store_true", help="allow the Metal producer to read eligible paged weights directly")
    parser.add_argument("--metal-buffer-bytes", type=int, help="require a Metal Panel with at least one GPU operation")
    parser.add_argument("--metal-shared-weights", action="store_true", help="allow the Metal Panel to read eligible paged weights directly")
    parser.add_argument("--readout-sample", type=readout_coordinate, default=(0, 0, 0), metavar="RECORD,DECISION,FIRST_LANE",
                        help="check the 64-lane Readout tile at this zero-based batch coordinate")
    parser.add_argument("--record-resources", action="store_true", help="log producer and Panel memory and staged output sizes at record boundaries to stderr")
    outputs = parser.add_mutually_exclusive_group()
    outputs.add_argument("--review-directory", type=Path, help="publish checked producer, Panel, assigned jobs and Court files together")
    outputs.add_argument("--court-directory", type=Path, help="publish checked End and sampled Readout files to this new directory")
    args = parser.parse_args()
    with ExitStack() as temporary:
        try:
            destination = args.review_directory or args.court_directory
            if destination is not None:
                require(not destination.exists(), "evidence destination already exists")
            parent = args.review_directory.parent if args.review_directory is not None else None
            work = Path(temporary.enter_context(tempfile.TemporaryDirectory(prefix="palw-candidate-", dir=parent)))
            staging = work
            if args.court_directory is not None:
                staging = Path(temporary.enter_context(tempfile.TemporaryDirectory(dir=args.court_directory.parent)))
            bundle = staging / "evidence"
            court = None
            if destination is not None:
                bundle.mkdir()
                court = bundle
                if args.review_directory is not None:
                    court = bundle / "court"
                    court.mkdir()
            result = measure(args, work, court)
            if args.review_directory is not None:
                assigned = bundle / "jobs.json"
                shutil.copyfile(args.jobs, assigned)
                require(file_hash(assigned) == result["jobs_sha256"], "assigned jobs changed before publication")
                for role in ("producer", "panel"):
                    (work / role).rename(bundle / role)
            if destination is not None:
                bundle.rename(destination)
        except (ValueError, OSError, subprocess.CalledProcessError, KeyError, TypeError, struct.error) as error:
            parser.exit(1, f"candidate check failed: {error}\n")
    print(json.dumps(result, indent=2))
