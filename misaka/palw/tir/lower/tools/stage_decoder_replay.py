#!/usr/bin/env python3
"""Stage one assigned claim from a producer batch for palw-tir-generate Panel replay."""
import argparse
import json
import os
import stat
import struct
import tempfile
from pathlib import Path

from check_decoder_work import check, check_descriptor, check_readout_metadata, exec_threshold, require, uint
from decoder_report import DecoderReport


def stage(report, jobs, readout, spec, attempt, ticket, destination, fixed_target=None, output_budget_bytes=None, require_winner=False):
    require(not destination.exists(), "replay destination already exists")
    if output_budget_bytes is not None:
        uint(output_budget_bytes, 64)
    if require_winner:
        require(fixed_target is not None, "winner assignment requires an independent fixed target")
        raw_ticket = bytes.fromhex(ticket)
        require(len(raw_ticket) == 32 and raw_ticket.hex() == ticket, "invalid assigned Ticket")
        require(int.from_bytes(raw_ticket, "big") < exec_threshold(fixed_target), "assigned Ticket does not meet fixed target")
    reader = DecoderReport(report)
    fixed = DecoderReport(jobs)
    selected = None
    rows = 0
    for index, (record, job) in enumerate(zip(reader.records(), fixed.records(), strict=True)):
        generated = record["generated"]
        require(isinstance(generated, list) and generated, "invalid generated token count")
        if attempt in (record["attempt"], job["attempt"]):
            require(record["attempt"] == job["attempt"] == attempt, "assigned attempt differs from fixed job")
            require(selected is None, "duplicate assigned attempt")
            require(record["work"]["ticket"] == ticket, "assigned ticket mismatch")
            selected = (index, rows, record, job)
        rows += len(generated)
    require(selected is not None, "assigned attempt missing")
    index, start, record, job = selected
    desc = reader.metadata["decoder_spec"]
    check_descriptor(desc, spec)
    width = desc["width"]
    require(width > 0, "empty Readout width")
    metadata = reader.metadata["readout"]
    check_readout_metadata(metadata, desc, rows)
    count = len(record["generated"])
    single = {"decoder_spec": desc, "records": [record], "readout": dict(metadata, rows=count)}
    require(count <= desc["max_new_tokens"], "assigned answer exceeds decoder limit")
    fixed_job = {"records": [job]}
    documents = (("report.json", single), ("jobs.json", fixed_job))
    readout_bytes = count * width * 4
    if output_budget_bytes is not None:
        # json.dump writes ASCII with its default ensure_ascii=True. Count the same
        # encoder's pieces without allocating a second serialized copy of the job.
        encoder = json.JSONEncoder()
        required = readout_bytes + sum(len(piece) for _, doc in documents for piece in encoder.iterencode(doc))
        require(required <= output_budget_bytes,
                f"assigned replay needs {required} output bytes, budget {output_budget_bytes}")
    with tempfile.TemporaryDirectory(dir=destination.parent) as tmp:
        bundle = Path(tmp) / "replay"
        bundle.mkdir()
        with readout.open("rb") as src, (bundle / "readout.i32le").open("w+b") as dst:
            info = os.fstat(src.fileno())
            require(stat.S_ISREG(info.st_mode) and info.st_size == rows * width * 4, "incorrect batch Readout extent")
            src.seek(start * width * 4)
            remaining = readout_bytes
            while remaining:
                block = src.read(min(64 << 10, remaining))
                require(block, "truncated assigned Readout")
                dst.write(block)
                remaining -= len(block)
            dst.seek(0)
            try:
                check(single, fixed_job, dst, spec, fixed_target)
            except ValueError as error:
                raise ValueError(f"source record {index}: {error}") from error
        for name, document in documents:
            with (bundle / name).open("w", encoding="utf-8") as output:
                json.dump(document, output)
        if output_budget_bytes is not None:
            require(sum(path.stat().st_size for path in bundle.iterdir()) == required,
                    "assigned replay size differs from preflight")
        bundle.rename(destination)
    return {"source_record": index, "replay_record": 0, "attempt": attempt, "ticket": ticket, "rows": count}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("report", "jobs", "readout", "destination"):
        parser.add_argument(name, type=Path)
    for name in ("spec", "attempt", "ticket"):
        parser.add_argument(name, help="independently pinned " + name)
    parser.add_argument("--fixed-target", help="independently pinned 33-byte big-endian EXEC threshold in hex")
    parser.add_argument("--require-winner", action="store_true", help="stage only an assigned Ticket strictly below the pinned target")
    parser.add_argument("--output-budget-bytes", type=int, help="maximum total logical bytes for the three staged files")
    args = parser.parse_args()
    try:
        print(json.dumps(stage(**vars(args))))
    except (OSError, ValueError, TypeError, IndexError, KeyError, struct.error) as error:
        parser.exit(1, f"{error}\n")
