#!/usr/bin/env python3
"""Rebuild the local framed job's four roots and ticket from fixed job IDs, position commitments and Readout."""
import argparse
import hashlib
import json
import struct
import shutil
import sys
import tempfile
from pathlib import Path

from decoder_report import DecoderReport


def digest(key, data, size=64):
    return hashlib.blake2b(data, key=key.encode("ascii"), digest_size=size).digest()


def work_ticket(spec, attempt, roots):
    payload = spec + attempt + b"".join(struct.pack("<Q", count) + root for count, root in roots)
    return digest("MISAKA/PALW/TIR/hex64-work/ticket/v1", payload, 32)


def require(ok, msg):
    if not ok:
        raise ValueError(msg)


def same_json(actual, expected):
    # JSON booleans, integers and floating-point numbers have distinct meanings to the worker.
    if type(actual) is not type(expected):
        return False
    if isinstance(expected, list):
        return len(actual) == len(expected) and all(same_json(a, b) for a, b in zip(actual, expected))
    if isinstance(expected, dict):
        return actual.keys() == expected.keys() and all(same_json(actual[k], v) for k, v in expected.items())
    return actual == expected


def uint(value, bits):
    require(type(value) is int and 0 <= value < 1 << bits, f"expected a u{bits} integer")
    return value


def hash64(text):
    require(isinstance(text, str) and len(text) == 128, "expected a 64-byte lowercase hex digest")
    value = bytes.fromhex(text)
    require(len(value) == 64 and value.hex() == text, "noncanonical digest")
    return value


def tree(kind, leaves, spec, attempt):
    peaks = []
    count = 0
    for leaf in leaves:
        value = digest("MISAKA/PALW/TIR/hex64-work/leaf/v1", struct.pack("<BQ", kind, count) + leaf)
        count += 1
        level = 0
        while level < len(peaks) and peaks[level] is not None:
            value = digest("misaka-palw/artifact/node/v1", peaks[level] + value)
            peaks[level] = None
            level += 1
        if level == len(peaks):
            peaks.append(value)
        else:
            peaks[level] = value
    top = None
    for peak in peaks:
        if peak is not None:
            top = peak if top is None else digest("misaka-palw/artifact/node/v1", peak + top)
    require(top is not None, "empty work tree")
    return count, digest("MISAKA/PALW/TIR/hex64-work/root/v1", spec + attempt + struct.pack("<BQ", kind, count) + top)


def trace_records(positions, ids, y, limit, width, stopped, roots):
    position_count = 0
    for i, entry in enumerate(positions):
        position_count += 1
        first = entry.get("readout_first_tile")
        decision = i >= len(ids) - 1
        fields = {"position", "root", "tiles", "readout_first_tile"} if decision else {"position", "root", "tiles"}
        require(entry.keys() == fields and uint(entry["position"], 32) == i and uint(entry["tiles"], 64) > 0,
                "invalid Trace position or fields")
        if decision:
            require(uint(first, 64) <= entry["tiles"] - (width+63)//64, "Readout tile range")
        root = hash64(entry["root"])
        yield struct.pack("<BIQ",1,i,entry["tiles"]) + root + (b"\0" if first is None else b"\1"+struct.pack("<Q",first))
    yield struct.pack("<BBIIII",2,stopped,position_count,len(y),limit,y[-1]) + b"".join(r for _,r in roots)


def u32s(values):
    return b"".join(struct.pack("<I", uint(x, 32)) for x in values)


def decoder_bytes(desc):
    eos = desc["eos"]
    eos_bytes = b"\0" if eos is None else b"\1" + u32s([eos])
    return (hash64(desc["program_blake2b512"]) + hash64(desc["inventory_root"]) +
            u32s([desc["inventory_leaves"]]) + hash64(desc["tokenizer_id"]) +
            u32s([desc["max_new_tokens"]]) + eos_bytes +
            struct.pack("<BHHII", uint(desc["block"], 8), uint(desc["layer"], 16), uint(desc["node"], 16),
                        uint(desc["slot"], 32), uint(desc["width"], 32)))


def check_descriptor(desc, expected_spec):
    spec = bytes.fromhex(expected_spec)
    require(len(spec) == 64 and desc["digest"] == expected_spec, "decoder digest")
    frame = desc["attempt_frame"]
    base = decoder_bytes(desc)
    base_digest = digest("MISAKA/PALW/TIR/local-decoder-final-carry/v1", base)
    canonical = base_digest + b"".join(u32s([len(frame[k]), *frame[k]]) for k in ("prefix", "hex_digits", "middle", "suffix"))
    domain = "MISAKA/PALW/TIR/hex64-decoder-frame/v1"
    require(desc["domain"] == domain and desc["decoder_digest"] == base_digest.hex() and
            canonical.hex() == desc["canonical_hex"] and digest(domain, canonical) == spec, "frame descriptor mismatch")
    require(len(frame["hex_digits"]) == len(set(frame["hex_digits"])) == 16, "ambiguous digit map")
    return spec


def check_readout_metadata(actual, desc, rows):
    expected = {name: desc[name] for name in ("program_blake2b512", "tokenizer_id", "block", "layer", "node", "slot", "width")}
    expected.update(profile="final-layer-carry0-per-decision-i32le-v1", rows=rows)
    require(isinstance(actual, dict) and actual.keys() == expected.keys(), "Readout metadata fields mismatch")
    for name, value in expected.items():
        require(same_json(actual[name], value), f"Readout metadata mismatch at {name}")


def check_work_fields(actual, expected, record, attempt):
    location = f"record {record}, attempt {attempt}"
    require(isinstance(actual, dict) and actual.keys() == expected.keys(), f"work fields mismatch at {location}")
    for key, value in expected.items():
        if key in ("counts", "roots"):
            require(isinstance(actual[key], list) and len(actual[key]) == 4, f"invalid work {key} at {location}")
            for name, observed, wanted in zip(("Input", "Answer", "Readout", "Trace"), actual[key], value):
                require(same_json(observed, wanted), f"{name} {key[:-1]} mismatch at {location}")
        else:
            require(same_json(actual[key], value), f"work {key} mismatch at {location}")


def exec_threshold(fixed_target):
    raw = bytes.fromhex(fixed_target)
    require(len(raw) == 33 and raw.hex() == fixed_target.lower(), "expected a 33-byte EXEC target")
    threshold = int.from_bytes(raw, "big")
    require(threshold <= 1 << 256, "EXEC target exceeds 2^256")
    return threshold


def framed_input(frame, attempt, job):
    require(isinstance(job, list) and job, "empty or invalid job input")
    return frame["prefix"] + [frame["hex_digits"][int(c, 16)] for c in attempt] + frame["middle"] + job + frame["suffix"]


def check(report, jobs, stream, expected_spec, fixed_target=None, readout_hash=None):
    threshold = exec_threshold(fixed_target) if fixed_target is not None else None
    desc = report["decoder_spec"]
    spec = check_descriptor(desc, expected_spec)
    frame, eos = desc["attempt_frame"], desc["eos"]
    seen = set()
    decision_rows = 0
    for index, (rec, job) in enumerate(zip(report["records"], jobs["records"], strict=True)):
        text = job["attempt"]
        attempt = bytes.fromhex(text)
        require(len(attempt) == 32 and attempt.hex() == text and rec["attempt"] == text, "attempt mismatch")
        require(attempt not in seen, "duplicate attempt")
        seen.add(attempt)
        ids = framed_input(frame, text, job["input_ids"])
        require(same_json(rec["job_input_ids"], job["input_ids"]) and same_json(rec["input_ids"], ids), "framed input mismatch")
        y, limit, width = rec["generated"], desc["max_new_tokens"], desc["width"]
        require(0 < len(y) <= limit and eos not in y[:-1] and (y[-1] == eos or len(y) == limit), "stop mismatch")
        def rows():
            for decision in range(len(y)):
                for lane in range(0, width, 64):
                    size = 4 * min(64, width - lane)
                    raw = stream.read(size)
                    require(len(raw) == size, f"truncated Readout at record {index}, decision {decision}, lane {lane}")
                    if readout_hash is not None:
                        readout_hash.update(raw)
                    yield struct.pack("<II", decision, lane) + raw
        roots = [tree(1, (u32s([v]) for v in ids), spec, attempt), tree(2, (u32s([v]) for v in y), spec, attempt),
                 tree(3, rows(), spec, attempt)]
        positions = rec["trace_positions"]
        require(len(positions) == len(ids) + len(y) - 1, "position count")
        stopped = y[-1] == eos
        roots.append(tree(4, trace_records(positions, ids, y, limit, width, stopped, roots), spec, attempt))
        ticket = work_ticket(spec, attempt, roots)
        expected_work = {"codec": "hex64-work-v1", "counts": [n for n, _ in roots], "roots": [r.hex() for _, r in roots],
                         "ticket": ticket.hex(), "stop": "EOS" if stopped else "LIMIT"}
        if threshold is not None:
            winner = int.from_bytes(ticket, "big") < threshold
            expected_work.update(fixed_target_decimal=str(threshold), ticket_meets_target=winner)
        check_work_fields(rec["work"], expected_work, index, text)
        decision_rows += len(y)
    require(seen, "empty job batch")
    require(not stream.read(1), "trailing Readout")
    if "readout" in report:
        check_readout_metadata(report["readout"], desc, decision_rows)
    return decision_rows


def measure_readout(path, attempts, width):
    """Compare complete unframed i32le decision rows across the batch's distinct attempts."""
    require(type(width) is int and width > 0, "invalid core Readout width")
    whole = hashlib.sha256()
    groups = {}
    answers = {}
    samples = []
    with path.open("rb") as stream, path.open("rb") as prior:
        for index, record in enumerate(attempts):
            start = stream.tell()
            answer = tuple(record["output_ids"])
            size = len(answer) * width * 4
            require(size > 0, "empty core Readout")
            remaining = size
            hashed = hashlib.sha256()
            while remaining:
                data = stream.read(min(remaining, 64 << 10))
                require(data, "incomplete core Readout")
                hashed.update(data)
                whole.update(data)
                remaining -= len(data)
            digest = hashed.hexdigest()
            key = (size, digest)
            if key in groups:
                offset, indices = groups[key]
                # Confirm a hash match against the actual bytes before counting an equal pair.
                stream.seek(start)
                prior.seek(offset)
                remaining = size
                while remaining:
                    n = min(remaining, 64 << 10)
                    current = stream.read(n)
                    require(len(current) == n and current == prior.read(n), "core Readout hash match with different bytes")
                    remaining -= n
                indices.append(index)
            else:
                groups[key] = (start, [index])
            answers[answer] = answers.get(answer, 0) + 1
            samples.append({"record": index, "attempt": record["attempt"], "decisions": len(answer), "bytes": size, "sha256": digest})
        require(not stream.read(1), "trailing core Readout")
    def pairs(n):
        return n * (n - 1) // 2
    duplicates = [indices for _, indices in groups.values() if len(indices) > 1]
    return whole.hexdigest(), {"width": width, "records": samples, "pairs": pairs(len(samples)),
                               "equal_output_id_pairs": sum(pairs(n) for n in answers.values()),
                               "equal_readout_pairs": sum(pairs(len(indices)) for indices in duplicates),
                               "equal_readout_groups": duplicates}


def worker_descriptor(description, artifact):
    # --describe-decoder alone publishes the registration disclosure. Rebuild it
    # from the actual PALWTIR1 layout and the independently checked frame.
    key = "hex64_program_disclosure_hex"
    if key not in description:
        return description
    require(artifact is not None, "HEX64 disclosure requires the original --artifact")
    with artifact.open("rb") as source:
        magic, version, size, inner, program_size = struct.unpack("<8sHIHI", source.read(20))
        require(magic == b"PALWTIR1" and version == inner == 1 and program_size + 10 <= size <= 64 << 20,
                "invalid disclosure artifact header")
        program = source.read(program_size)
        require(len(program) == program_size and hashlib.blake2b(program).hexdigest() == description["program_blake2b512"],
                "disclosure program mismatch")
        layout_size, = struct.unpack("<I", source.read(4))
        require(0 < layout_size <= size - program_size - 10, "invalid disclosure layout length")
        layout = source.read(layout_size)
        require(len(layout) == layout_size, "short disclosure layout")
    base = decoder_bytes(description)
    wire = u32s([layout_size, len(base)]) + layout + base + bytes.fromhex(description["canonical_hex"])
    require(description[key] == wire.hex(), "HEX64 program disclosure mismatch")
    return {name: value for name, value in description.items() if name != key}


def check_report(path, description, jobs, rows, spec, fixed_target=None, observe=None, readout_hash=None, *, artifact=None):
    if description is None:
        # Managed writers append the descriptor after the record stream. Read it
        # first so the verifier can start with the independently pinned digest.
        probe = DecoderReport(path)
        for record in probe.records():
            del record
        description = probe.metadata["decoder_spec"]
    reader = DecoderReport(path)

    def records():
        for index, record in enumerate(reader.records()):
            yield record
            if observe is not None:
                observe(index, record)

    if isinstance(jobs, Path):
        jobs = {"records": DecoderReport(jobs).records()}
    with rows.open("rb") as stream:
        decision_rows = check({"decoder_spec": description, "records": records()}, jobs, stream, spec, fixed_target, readout_hash)
    require(same_json(reader.metadata["decoder_spec"], worker_descriptor(description, artifact)),
            "reported decoder descriptor mismatch")
    check_readout_metadata(reader.metadata.get("readout"), description, decision_rows)
    return reader.metadata


def write_target_candidates(report, description, jobs, rows, spec, target, output, output_budget=None, *, artifact=None):
    require(target is not None, "candidate export requires an independent fixed target")
    if output_budget is not None:
        uint(output_budget, 64)
    prefix = '{"decoder": ' + json.dumps(spec) + ', "fixed_target": ' + json.dumps(target.lower())
    suffix = "]}\n"
    # Hold the export until the last work record, raw row and metadata have passed verification.
    with tempfile.SpooledTemporaryFile(mode="w+", encoding="utf-8", max_size=1 << 20) as pending:
        count = checked = staged_bytes = 0

        def header():
            return prefix + f', "checked_records": {checked}, "candidate_count": {count}, "candidates": ['

        def capture(index, record):
            nonlocal count, checked, staged_bytes
            checked += 1
            work = record["work"]
            chunk = ""
            if work["ticket_meets_target"]:
                chunk = ("," if count else "") + json.dumps({"source_record": index, "attempt": record["attempt"], "work": work})
                count += 1
            # json.dumps uses ensure_ascii, so character counts equal encoded bytes.
            staged_bytes += len(chunk)
            if output_budget is not None:
                needed = len(header()) + staged_bytes + len(suffix)
                require(needed <= output_budget, f"candidate export needs {needed} bytes, budget {output_budget}")
            pending.write(chunk)

        check_report(report, description, jobs, rows, spec, target, observe=capture, artifact=artifact)
        output.write(header())
        pending.seek(0)
        shutil.copyfileobj(pending, output)
        output.write(suffix)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("report", "jobs", "readout"):
        parser.add_argument(name, type=Path)
    parser.add_argument("expected_spec")
    parser.add_argument("--fixed-target", help="independently pinned 33-byte big-endian EXEC threshold in hex")
    parser.add_argument("--descriptor", type=Path, help="separate --describe-decoder JSON for single-pass managed report verification")
    parser.add_argument("--artifact", type=Path, help="PALWTIR1 artifact for checking an external HEX64 program disclosure")
    parser.add_argument("--output-budget-bytes", type=int, help="maximum complete candidate export size in bytes")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--target-candidates", action="store_true", help="export verified local work records with Ticket strictly below the fixed target")
    modes.add_argument("--measure-readout", action="store_true", help="report byte-identical complete Readouts across verified attempts as JSON")
    a = parser.parse_args()
    try:
        require(a.output_budget_bytes is None or a.target_candidates, "--output-budget-bytes requires --target-candidates")
        attempts = []
        verified_hash = hashlib.sha256() if a.measure_readout else None

        def capture(index, record):
            attempts.append({"attempt": record["attempt"], "output_ids": record["generated"]})

        description = json.loads(a.descriptor.read_bytes()) if a.descriptor is not None else None
        if a.target_candidates:
            write_target_candidates(a.report, description, a.jobs, a.readout, a.expected_spec, a.fixed_target, sys.stdout, a.output_budget_bytes, artifact=a.artifact)
            sys.exit(0)
        metadata = check_report(a.report, description, a.jobs, a.readout, a.expected_spec, a.fixed_target,
                                capture if a.measure_readout else None, verified_hash, artifact=a.artifact)
        if a.measure_readout:
            whole, sample = measure_readout(a.readout, attempts, metadata["decoder_spec"]["width"])
            require(whole == verified_hash.hexdigest(), "Readout changed after verification")
            print(json.dumps({"readout_sha256": whole, "core_readout": sample}))
        else:
            print("Four local work roots and ticket matched")
    except (ValueError, KeyError, IndexError, TypeError, OSError, struct.error) as error:
        parser.exit(1, f"{error}\n")
