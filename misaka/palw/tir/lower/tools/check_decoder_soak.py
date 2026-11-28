#!/usr/bin/env python3
"""Build a repeated HEX64 workload from a measured quality suite and audit its completed candidate trial."""
import argparse
import hashlib
import json
import statistics
from pathlib import Path

from check_decoder_work import require


def workload(quality, frame, count):
    cases = quality["framed"]
    require(0 < len(cases) <= count, "count must cover all reference attempts")
    records = []
    for i in range(count):
        case = cases[i % len(cases)]
        attempt = case["attempt"]
        prefix = frame["prefix"] + [frame["hex_digits"][int(c, 16)] for c in attempt] + frame["middle"]
        end = len(case["input_ids"]) - len(frame["suffix"])
        tokens = case["input_ids"][len(prefix):end]
        require(tokens and prefix + tokens + frame["suffix"] == case["input_ids"], "reference input differs from frame")
        if i >= len(cases):
            attempt = hashlib.sha256(b"PALW local soak attempt\0" + bytes.fromhex(attempt) + i.to_bytes(8, "little")).hexdigest()
        records.append({"attempt": attempt, "input_ids": tokens})
    require(len({r["attempt"] for r in records}) == count, "duplicate workload attempt")
    return {"records": records}


def count_prefill_prefixes(frame, records):
    """Count identical causal prefix positions across the distinct HEX64 attempts in this workload."""
    attempts = sorted(job["attempt"] for job in records)
    require(attempts and len(set(attempts)) == len(attempts), "prefix measurement requires distinct attempts")
    require(len(frame["hex_digits"]) == len(set(frame["hex_digits"])) == 16, "prefix measurement requires distinct digit IDs")
    fixed = len(frame["prefix"])
    total = sum(fixed + 64 + len(frame["middle"]) + len(job["input_ids"]) + len(frame["suffix"]) for job in records)
    shared_digits = 0
    longest = 0
    for attempt in attempts:
        require(len(attempt) == 64 and bytes.fromhex(attempt).hex() == attempt, "invalid HEX64 attempt")
    # Lexical neighbors visit every shared trie edge. A distinct digit ends all
    # further prefix sharing, irrespective of the question appended after it.
    for left, right in zip(attempts, attempts[1:]):
        common = next(i for i in range(64) if left[i] != right[i])
        shared_digits += common
        longest = max(longest, fixed + common)
    repeated = fixed * (len(attempts) - 1) + shared_digits
    return {"input_positions": total, "distinct_prefix_positions": total - repeated,
            "repeated_fixed_prefix_positions": fixed * (len(attempts) - 1),
            "repeated_challenge_digit_positions": shared_digits, "longest_common_prefix": longest}


def boundary_usage(rows):
    durations = [right["elapsed_ms"] - left["elapsed_ms"] for left, right in zip(rows, rows[1:])]
    require(all(delta >= 0 for delta in durations), "elapsed time moved backwards")
    def span(values):
        measured = [value for value in values if value is not None]
        return {"first": values[0], "last": values[-1], "sampled_max": max(measured, default=None),
                "available_samples": len(measured)}

    def process_usage(field):
        samples = [row.get(field) or {} for row in rows]
        usage = {"resident_bytes": span([sample.get("resident_bytes") for sample in samples])}
        for counter in ("storage_read_bytes", "storage_write_bytes"):
            values = [sample.get(counter) for sample in samples]
            measured = [v for v in values if v is not None]
            require(all(type(v) is int and v >= 0 for v in measured)
                    and all(a <= b for a, b in zip(measured, measured[1:])), f"invalid {field} {counter}")
            usage[counter] = span(values)
            usage[counter]["interval_bytes"] = (values[-1] - values[0]
                                                if values[0] is not None and values[-1] is not None else None)
        return usage

    result = {
        "record_intervals_ms": {"sum": sum(durations), "median": statistics.median(durations), "max": max(durations)},
        "metal_allocated_bytes": span([row["metal_allocated_bytes"] for row in rows]),
        **process_usage("process_memory"),
    }
    if any(row.get("projection_process_memory") is not None for row in rows):
        result["projection_process_memory"] = process_usage("projection_process_memory")
    if any("first_token" in row for row in rows):
        require(all("first_token" in row for row in rows) and rows[0]["first_token"] is None,
                "incomplete first-token observations")
        times = {"generated": [], "restored": []}
        for previous, row in zip(rows, rows[1:]):
            event = row["first_token"]
            require(isinstance(event, dict) and event.get("source") in times, "missing first-token observation")
            record, worker = event["record_elapsed_us"], event["worker_elapsed_us"]
            require(type(record) is int and type(worker) is int and 0 <= record <= worker
                    and previous["elapsed_ms"] * 1000 <= worker - record
                    and worker < (row["elapsed_ms"] + 1) * 1000, "first token outside its record interval")
            times[event["source"]].append(record)
        result["time_to_first_token_us"] = {
            source: {"count": len(values), "min": min(values), "median": statistics.median(values), "max": max(values)}
            for source, values in times.items() if values
        }
    return result


def check_storage(role, rows, storage):
    files = storage["files"]
    names = {"staged_report": "report.json"}
    if role == "producer":
        names["staged_readout"] = "readout.i32le"
    else:
        require(all(row["staged_readout"] is None for row in rows), "Panel stored a second Readout")
    require(set(files) == set(names.values()), f"unexpected {role} output inventory")
    for field, name in names.items():
        sizes = []
        for row in rows:
            sample = row[field]
            require(sample is not None and 0 <= sample["buffered_bytes"] <= sample["logical_bytes"],
                    f"invalid {role} {name} sample")
            require(sample["allocated_bytes"] is None or sample["allocated_bytes"] >= 0,
                    f"invalid {role} {name} allocation")
            sizes.append(sample["logical_bytes"])
        final = files[name]["logical_bytes"]
        require(sizes[0] == 0 and all(a <= b for a, b in zip(sizes, sizes[1:])), f"{role} {name} size regressed")
        require(sizes[-1] == final if field == "staged_readout" else sizes[-1] < final,
                f"published {role} {name} differs from the staged sizes")
    total = sum(info["logical_bytes"] for info in files.values())
    require(total == storage["logical_bytes"] and (storage["budget_bytes"] is None or total <= storage["budget_bytes"]),
            f"published {role} bytes exceed budget or differ from inventory")


def audit(quality, jobs, trial, log):
    require(trial["decoder_spec"]["digest"] == quality["decoder_spec"], "different decoder")
    records = jobs["records"]
    attempts = trial["attempts"]
    require(len(attempts) == len(records) == len(trial["terminal_checks"]), "incomplete trial")
    for index, (job, result, terminal) in enumerate(zip(records, attempts, trial["terminal_checks"], strict=True)):
        require(job["attempt"] == result["attempt"] and terminal["record"] == index and
                terminal["answer_length"] == len(result["output_ids"]) and terminal["stop"] == result["work"]["stop"],
                f"attempt or End check differs at record {index}")
        if index < len(quality["framed"]):
            ref = quality["framed"][index]
            require(ref["ticket"] == result["work"]["ticket"] and ref["integer"]["ids"] == result["output_ids"],
                    f"historical reference differs at record {index}")
    samples = {"producer": [], "panel": []}
    publications = {}
    with log.open() as source:
        for line in source:
            if line.startswith("decoder resources "):
                row = json.loads(line.removeprefix("decoder resources "))
                role = row["role"]
                require(role in samples and row["completed_records"] == len(samples[role]) and
                        row["total_records"] == len(records), "missing or out-of-order resource sample")
                samples[role].append(row)
            elif line.startswith("decoder publication "):
                event = json.loads(line.removeprefix("decoder publication "))
                role = event["role"]
                require(role in samples and role not in publications and len(samples[role]) == len(records) + 1,
                        "duplicate or out-of-order publication")
                durations = [event[k] for k in ("finish_report_us", "publish_us", "worker_to_publication_us")]
                require(all(type(d) is int and d >= 0 for d in durations) and
                        durations[2] >= sum(durations[:2]) + samples[role][-1]["elapsed_ms"] * 1000,
                        "invalid publication times")
                publications[role] = event
    require(not publications or set(publications) == set(samples), "missing publication event")
    for role, rows in samples.items():
        require(len(rows) == len(records) + 1, f"incomplete {role} samples")
        if "published_storage" in trial:
            check_storage(role, rows, trial["published_storage"][role])
    prefixes = count_prefill_prefixes(trial["decoder_spec"]["attempt_frame"], records)
    require(prefixes["input_positions"] == sum(result["input_tokens"] for result in attempts),
            "reported input positions differ from framed workload")
    return {"publication": publications or None, "prefill_prefixes": prefixes, "records": len(records), "matched_reference_tickets": len(quality["framed"]),
            "decisions": sum(len(result["output_ids"]) for result in attempts),
            "positions": sum(result["input_tokens"] + len(result["output_ids"]) - 1 for result in attempts),
            "boundaries": {role: boundary_usage(rows) for role, rows in samples.items()}, "samples": samples}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest="action", required=True)
    make = modes.add_parser("jobs")
    check = modes.add_parser("audit")
    for mode in (make, check):
        mode.add_argument("quality", type=Path)
        mode.add_argument("frame", type=Path)
        mode.add_argument("count", type=int)
    check.add_argument("trial", type=Path)
    check.add_argument("log", type=Path)
    args = parser.parse_args()
    try:
        quality = json.loads(args.quality.read_bytes())
        jobs = workload(quality, json.loads(args.frame.read_bytes()), args.count)
        wire = (json.dumps(jobs) + "\n").encode()
        if args.action == "jobs":
            print(wire.decode().rstrip())
        else:
            trial = json.loads(args.trial.read_bytes())
            require(trial["jobs_sha256"] == hashlib.sha256(wire).hexdigest(), "trial jobs differ from generated workload")
            require(trial["frame_sha256"] == hashlib.sha256(args.frame.read_bytes()).hexdigest(), "different frame")
            print(json.dumps(audit(quality, jobs, trial, args.log), indent=2))
    except (OSError, ValueError, KeyError, TypeError, OverflowError) as error:
        parser.exit(1, f"soak check failed: {error}\n")
