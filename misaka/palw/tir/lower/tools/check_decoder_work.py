#!/usr/bin/env python3
"""Rebuild the local framed job's four roots and ticket from fixed job IDs, position commitments and Readout."""
import argparse
import hashlib
import json
import struct
from pathlib import Path

from decoder_report import DecoderReport


def digest(key, data, size=64):
    return hashlib.blake2b(data, key=key.encode("ascii"), digest_size=size).digest()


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
    for i, entry in enumerate(positions):
        first = entry.get("readout_first_tile")
        decision = i >= len(ids) - 1
        fields = {"position", "root", "tiles", "readout_first_tile"} if decision else {"position", "root", "tiles"}
        require(entry.keys() == fields and uint(entry["position"], 32) == i and uint(entry["tiles"], 64) > 0,
                "invalid Trace position or fields")
        if decision:
            require(uint(first, 64) <= entry["tiles"] - (width+63)//64, "Readout tile range")
        root = hash64(entry["root"])
        yield struct.pack("<BIQ",1,i,entry["tiles"]) + root + (b"\0" if first is None else b"\1"+struct.pack("<Q",first))
    yield struct.pack("<BBIIII",2,stopped,len(positions),len(y),limit,y[-1]) + b"".join(r for _,r in roots)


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


def check(report, jobs, stream, expected_spec, fixed_target=None):
    threshold = None
    if fixed_target is not None:
        raw = bytes.fromhex(fixed_target)
        require(len(raw) == 33 and raw.hex() == fixed_target.lower(), "expected a 33-byte EXEC target")
        threshold = int.from_bytes(raw, "big")
        require(threshold <= 1 << 256, "EXEC target exceeds 2^256")
    desc = report["decoder_spec"]
    spec = bytes.fromhex(expected_spec)
    require(len(spec) == 64 and desc["digest"] == expected_spec, "decoder digest")
    frame = desc["attempt_frame"]
    base = decoder_bytes(desc)
    eos = desc["eos"]
    base_digest = digest("MISAKA/PALW/TIR/local-decoder-final-carry/v1", base)
    canonical = base_digest + b"".join(u32s([len(frame[k]), *frame[k]]) for k in ("prefix", "hex_digits", "middle", "suffix"))
    domain = "MISAKA/PALW/TIR/hex64-decoder-frame/v1"
    require(desc["domain"] == domain and desc["decoder_digest"] == base_digest.hex() and
            canonical.hex() == desc["canonical_hex"] and digest(domain, canonical) == spec, "frame descriptor mismatch")
    require(len(frame["hex_digits"]) == len(set(frame["hex_digits"])) == 16, "ambiguous digit map")
    seen = set()
    require(jobs["records"], "empty job batch")
    for rec, job in zip(report["records"], jobs["records"], strict=True):
        text = job["attempt"]
        attempt = bytes.fromhex(text)
        require(len(attempt) == 32 and attempt.hex() == text and rec["attempt"] == text, "attempt mismatch")
        require(text not in seen, "duplicate attempt")
        seen.add(text)
        ids = frame["prefix"] + [frame["hex_digits"][int(c, 16)] for c in text] + frame["middle"] + job["input_ids"] + frame["suffix"]
        require(same_json(rec["job_input_ids"], job["input_ids"]) and same_json(rec["input_ids"], ids) and job["input_ids"], "framed input mismatch")
        y, limit, width = rec["generated"], desc["max_new_tokens"], desc["width"]
        require(0 < len(y) <= limit and eos not in y[:-1] and (y[-1] == eos or len(y) == limit), "stop mismatch")
        def rows():
            for decision in range(len(y)):
                for lane in range(0, width, 64):
                    size = 4 * min(64, width - lane)
                    raw = stream.read(size)
                    require(len(raw) == size, "truncated Readout")
                    yield struct.pack("<II", decision, lane) + raw
        roots = [tree(1, (u32s([v]) for v in ids), spec, attempt), tree(2, (u32s([v]) for v in y), spec, attempt),
                 tree(3, rows(), spec, attempt)]
        positions = rec["trace_positions"]
        require(len(positions) == len(ids) + len(y) - 1, "position count")
        stopped = y[-1] == eos
        roots.append(tree(4, trace_records(positions, ids, y, limit, width, stopped, roots), spec, attempt))
        ticket = digest("MISAKA/PALW/TIR/hex64-work/ticket/v1",spec+attempt+b"".join(struct.pack("<Q",n)+r for n,r in roots),32)
        expected_work = {"codec": "hex64-work-v1", "counts": [n for n, _ in roots], "roots": [r.hex() for _, r in roots],
                         "ticket": ticket.hex(), "stop": "EOS" if stopped else "LIMIT"}
        if threshold is not None:
            winner = int.from_bytes(ticket, "big") < threshold
            require(rec["work"].get("ticket_meets_target") is winner, "incorrect ticket comparison")
            expected_work.update(fixed_target_decimal=str(threshold), ticket_meets_target=winner)
        require(same_json(rec["work"], expected_work), "work roots, ticket or fixed target mismatch")
    require(not stream.read(1), "trailing Readout")


def check_report(path, description, jobs, rows, spec, fixed_target=None, observe=None):
    reader = DecoderReport(path)

    def records():
        for index, record in enumerate(reader.records()):
            yield record
            if observe is not None:
                observe(index, record)

    with rows.open("rb") as stream:
        check({"decoder_spec": description, "records": records()}, jobs, stream, spec, fixed_target)
    require(same_json(reader.metadata["decoder_spec"], description), "reported decoder descriptor mismatch")
    return reader.metadata


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("report", "jobs", "readout"):
        parser.add_argument(name, type=Path)
    parser.add_argument("expected_spec")
    parser.add_argument("--fixed-target", help="independently pinned 33-byte big-endian EXEC threshold in hex")
    parser.add_argument("--descriptor", type=Path, help="separate --describe-decoder JSON for single-pass managed report verification")
    a = parser.parse_args()
    try:
        jobs = json.loads(a.jobs.read_bytes())
        if a.descriptor is not None:
            check_report(a.report, json.loads(a.descriptor.read_bytes()), jobs, a.readout, a.expected_spec, a.fixed_target)
        else:
            with a.readout.open("rb") as rows:
                check(json.loads(a.report.read_bytes()), jobs, rows, a.expected_spec, a.fixed_target)
    except (ValueError, KeyError, IndexError, TypeError, OSError, struct.error) as error:
        parser.exit(1, f"{error}\n")
    print("Four local work roots and ticket matched")
