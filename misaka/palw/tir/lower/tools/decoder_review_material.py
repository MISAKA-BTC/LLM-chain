#!/usr/bin/env python3
"""Summarize pinned runtime measurements for review of one HEX64 model candidate."""
import argparse
import hashlib
import json
import os
import subprocess
import stat
import sys
import tempfile
from collections import Counter
from pathlib import Path

from decoder_report import record_digest
from check_decoder_work import check_descriptor, check_report, exec_threshold, framed_input, hash64, require, same_json, tree, u32s, uint, work_ticket
from measure_decoder_quality import normalized


class MissingCourtOpening(FileNotFoundError):
    """The trial identifies an opening which is absent from the supplied directory."""


class CourtMismatch(ValueError):
    """The supplied checker authenticated and contradicted the assigned claim."""


class ReviewParser(argparse.ArgumentParser):
    def error(self, message):
        self.print_usage(sys.stderr)
        self.exit(1, f"{self.prog}: error: {message}\n")


def check_attempts(attempts, terminals, desc, *, full_work):
    require(attempts and len(attempts) == len(terminals), "missing attempt or terminal check")
    spec = bytes.fromhex(desc["digest"])
    seen = set()
    decisions = positions = 0
    for index, (record, terminal) in enumerate(zip(attempts, terminals)):
        attempt = bytes.fromhex(record["attempt"])
        require(len(attempt) == 32 and attempt.hex() == record["attempt"] and attempt not in seen,
                "invalid or duplicate attempt")
        seen.add(attempt)
        ids = record["output_ids"]
        inputs = uint(record["input_tokens"], 32)
        limit, eos = desc["max_new_tokens"], desc["eos"]
        require(inputs > 0 and 0 < len(ids) <= limit and eos not in ids[:-1], "invalid attempt length or early EOS")
        for token in ids:
            uint(token, 32)
        stop = "EOS" if ids[-1] == eos else "LIMIT"
        require(stop == "EOS" or len(ids) == limit, "short attempt without EOS")
        work = record["work"] if full_work else record
        require(work["stop"] == terminal["stop"] == stop and uint(terminal["record"], 32) == index
                and uint(terminal["answer_length"], 32) == len(ids), "terminal differs from its attempt")
        if full_work:
            counts = [inputs, len(ids), len(ids) * ((desc["width"] + 63) // 64), inputs + len(ids)]
            require(work["codec"] == "hex64-work-v1" and same_json(work["counts"], counts)
                    and len(work["roots"]) == 4, "invalid work counts or codec")
            roots = list(zip(counts, map(hash64, work["roots"]), strict=True))
            require(roots[1] == tree(2, (u32s([token]) for token in ids), spec, attempt), "answer root differs")
            ticket = work_ticket(spec, attempt, roots)
            require(work["ticket"] == ticket.hex(), "ticket differs from the four roots")
            if "fixed_target_decimal" in work or "ticket_meets_target" in work:
                target = int(work["fixed_target_decimal"])
                require(0 <= target <= 1 << 256 and str(target) == work["fixed_target_decimal"]
                        and work["ticket_meets_target"] is (int.from_bytes(ticket, "big") < target), "fixed target differs")
        decisions += len(ids)
        positions += inputs + len(ids) - 1
    return decisions, positions


def check_assigned_inputs(jobs, attempts, desc):
    require(len(jobs["records"]) == len(attempts), "assigned job count differs from trial")
    for index, (job, claim) in enumerate(zip(jobs["records"], attempts, strict=True)):
        attempt = claim["attempt"]
        require(job["attempt"] == attempt, f"assigned attempt differs at record {index}")
        ids = framed_input(desc["attempt_frame"], attempt, job["input_ids"])
        count, root = tree(1, (u32s([token]) for token in ids), bytes.fromhex(desc["digest"]), bytes.fromhex(attempt))
        require(count == claim["input_tokens"] and root.hex() == claim["work"]["roots"][0],
                f"assigned Input root differs at record {index}")


def check_readout_sample(sample, attempts, desc):
    index = uint(sample["record"], 32)
    require(index < len(attempts), "Readout record outside batch")
    record = attempts[index]
    decision = uint(sample["position"], 32) - (record["input_tokens"] - 1)
    require(0 <= decision < len(record["output_ids"]) and same_json(sample.get("decision", decision), decision),
            "Readout position outside assigned decision")
    lane = uint(sample["first_lane"], 32)
    require(lane % 64 == 0 and lane < desc["width"], "Readout lane outside assigned tile")
    require(same_json(sample["wrong_ticket_exit"], 1), "missing wrong-ticket rejection")
    if "changed_readout" in sample:
        require(same_json(sample["changed_readout"], {"lane": min(lane + 64, desc["width"]) - 1, "exit": 1}),
                "invalid changed Readout result")
    if "other_job_exit" in sample:
        require(same_json(sample["other_job_exit"], 1 if len(attempts) > 1 else None), "invalid other-job result")
    return record


def recheck_court(trial, directory, checker, claim=None):
    desc, attempts = trial["decoder_spec"], trial["attempts"]
    sample = trial["sampled_readout"]
    record = check_readout_sample(sample, attempts, desc)
    selected = range(len(attempts))
    if claim is not None:
        attempt, ticket = claim
        selected = [i for i, job in enumerate(attempts) if job["attempt"] == attempt]
        require(len(selected) == 1 and attempts[selected[0]]["work"]["ticket"] == ticket,
                "Court claim differs from assigned attempt or Ticket")
    require(len(trial["terminal_checks"]) == len(attempts), "missing Court End entries")
    require(all("opening_sha256" in trial["terminal_checks"][i] for i in selected)
            and (sample["record"] not in selected or ("opening_sha256" in sample and "row_evidence_sha256" in sample)),
            "trial lacks retained Court file hashes")
    checked = {"end_checks": len(selected)}
    if claim is not None:
        checked.update(record=selected[0], attempt=attempt, ticket=ticket, readout_checked=sample["record"] in selected)
    with checker.open("rb") as stream:
        checker_hash = hashlib.file_digest(stream, "sha256").hexdigest()

    missing = []
    with tempfile.TemporaryDirectory() as temporary:
        def material(name, size, digest, limit):
            source = directory / name
            require(0 < uint(size, 32) <= limit and isinstance(digest, str) and len(digest) == 64
                    and bytes.fromhex(digest).hex() == digest, f"invalid Court material metadata: {name}")
            try:
                flags = os.O_RDONLY | getattr(os, "O_NONBLOCK", 0) | getattr(os, "O_BINARY", 0)
                with os.fdopen(os.open(source, flags), "rb") as stream:
                    require(stat.S_ISREG(os.fstat(stream.fileno()).st_mode), f"invalid Court material: {name}")
                    data = stream.read(size + 1)
            except FileNotFoundError:
                missing.append(f"missing Court opening {name} ({size} bytes, SHA-256 {digest})")
                return None
            require(len(data) == size and hashlib.sha256(data).hexdigest() == digest, f"Court material differs: {name}")
            copied = Path(temporary) / name
            copied.write_bytes(data)
            return copied

        def check_opening(job, operation, *args):
            command = [checker, operation, *args]
            result = subprocess.run(command, capture_output=True, text=True)
            if result.returncode == 2:
                with checker.open("rb") as stream:
                    require(hashlib.file_digest(stream, "sha256").hexdigest() == checker_hash, "Court checker changed during review")
                raise CourtMismatch(f"{operation}, attempt {job['attempt']}, Ticket {job['work']['ticket']}: {result.stderr.strip()}")
            if result.returncode:
                if result.stderr:
                    print(result.stderr.rstrip(), file=sys.stderr)
                result.check_returncode()
            return result.stdout

        def pins(job):
            return [desc["digest"], job["attempt"], job["work"]["ticket"]]

        for index in selected:
            job, end = attempts[index], trial["terminal_checks"][index]
            path = material(f"end-{index}.bin", end["opening_bytes"], end["opening_sha256"], 1 << 20)
            if path is None:
                continue
            result = check_opening(job, "check-end", path, *pins(job))
            ids = job["output_ids"]
            require(result.split() == [job["work"]["stop"], str(len(ids)), str(ids[-1])], "Court End differs from claim")
            path.unlink()
        if sample["record"] in selected:
            opening = material("tile.bin", sample["opening_bytes"], sample["opening_sha256"], 6519)
            row = material("row.bin", sample["row_evidence_bytes"], sample["row_evidence_sha256"], 1 << 20)
            if opening is not None and row is not None:
                check_opening(record, "check-readout", opening, row, *pins(record), str(sample["position"]), str(sample["first_lane"]))
                checked.update(sampled_attempt=record["attempt"], sampled_ticket=record["work"]["ticket"],
                               position=sample["position"], first_lane=sample["first_lane"])
    if missing:
        raise MissingCourtOpening("\n".join(missing))
    with checker.open("rb") as stream:
        require(hashlib.file_digest(stream, "sha256").hexdigest() == checker_hash, "Court checker changed during review")
    checked["checker_sha256"] = checker_hash
    return checked


def recheck_soak_panel(soak, desc, report, jobs, readout, *, fixed_target=None):
    def sha256(path):
        with path.open("rb") as stream:
            return hashlib.file_digest(stream, "sha256").hexdigest()

    attempts = soak["attempts"]
    checked = 0
    winning = 0

    def compare(index, record):
        nonlocal checked, winning
        require(index < len(attempts), "extra Panel record")
        actual = {"attempt": record["attempt"], "ticket": record["work"]["ticket"],
                  "stop": record["work"]["stop"], "output_ids": record["generated"],
                  "input_tokens": len(record["input_ids"])}
        require(all(same_json(value, attempts[index][key]) for key, value in actual.items()),
                f"soak claim differs from Panel at record {index}")
        checked += 1
        if fixed_target is not None and record["work"]["ticket_meets_target"]:
            winning += 1

    require(sha256(jobs) == soak["jobs_sha256"], "soak assignment file differs")
    panel_digest = sha256(report)
    raw_digest = hashlib.sha256()
    check_report(report, desc, jobs, readout, desc["digest"], fixed_target=fixed_target, observe=compare, readout_hash=raw_digest)
    require(checked == len(attempts), "missing Panel records")
    require(raw_digest.hexdigest() == soak["readout_sha256"], "soak Readout file differs")
    require(panel_digest == sha256(report) and sha256(jobs) == soak["jobs_sha256"],
            "Panel report or assignments changed during review")
    result = {"records": checked, "panel_report_sha256": panel_digest,
              "jobs_sha256": soak["jobs_sha256"], "readout_sha256": raw_digest.hexdigest()}
    if fixed_target is not None:
        result.update(assigned_fixed_target=fixed_target.lower(), tickets_below_target=winning)
    return result


def recheck_trial_reports(trial, directory, jobs, fixed_target):
    desc = trial["decoder_spec"]
    attempts = trial["attempts"]
    with (directory / "jobs.json").open("rb") as stream:
        require(hashlib.file_digest(stream, "sha256").hexdigest() == trial["jobs_sha256"],
                "bundled jobs differ from assignments")
    readout = directory / "producer" / "readout.i32le"
    for role in ("producer", "panel"):
        count = 0
        records = hashlib.sha256()
        rows = hashlib.sha256()

        def compare(index, record):
            nonlocal count
            require(index < len(attempts), f"extra {role} record")
            actual = {"attempt": record["attempt"], "work": record["work"],
                      "input_tokens": len(record["input_ids"]), "output_ids": record["generated"]}
            require(all(same_json(value, attempts[index][key]) for key, value in actual.items()),
                    f"trial differs from {role} at record {index}")
            records.update(record_digest(record))
            count += 1

        check_report(directory / role / "report.json", desc, jobs, readout, desc["digest"],
                     fixed_target, observe=compare, readout_hash=rows)
        require(count == len(attempts) and records.hexdigest() == trial["records_sha256"],
                f"{role} records differ from trial")
        require(rows.hexdigest() == trial["readout_sha256"], f"{role} Readout differs from trial")
    return {"records_per_role": len(attempts), "records_sha256": trial["records_sha256"],
            "readout_sha256": trial["readout_sha256"]}


def build(suite_path, model_id, trial_path, quality_path=None, soak_path=None, readout_path=None, court_directory=None, court_checker=None, jobs_path=None, fixed_target=None, *, court_claim=None, review_directory=None, soak_panel=None, soak_jobs=None, soak_readout=None, soak_fixed_target=None):
    sources = {}

    def load(role, path):
        data = path.read_bytes()
        sources[role] = {"file": path.name, "sha256": hashlib.sha256(data).hexdigest()}
        return json.loads(data)

    suite = load("suite", suite_path)
    models = [m for m in suite["models"] if m["id"] == model_id]
    require(len(models) == 1, "expected one suite entry for the model")
    model = models[0]
    trial = load("trial", trial_path)
    if "decoder_spec" not in trial:
        trial = trial[model["source"]]
    desc = trial["decoder_spec"]
    check_descriptor(desc, model["spec"])
    require(same_json(desc["attempt_frame"], model["frame"]) and desc["eos"] == suite["eos"]
            and desc["max_new_tokens"] == suite["max_new_tokens"], "trial generation profile differs from suite")
    for key in ("artifact_sha256", "tokenizer_sha256"):
        require(trial[key] == model[key], f"trial {key} differs from suite")
    check_attempts(trial["attempts"], trial["terminal_checks"], desc, full_work=True)
    check_readout_sample(trial["sampled_readout"], trial["attempts"], desc)
    result = {
        "scope": "Local runtime measurements supplied for BFT review. No vote or network activation is recorded here.",
        "model": {key: value for key, value in model.items() if key not in ("cases", "frame")},
        "execution": desc, "sources": sources,
        "local_trial": {key: trial[key] for key in ("runtime_sha256", "jobs_sha256", "readout_sha256", "attempts", "producer_seconds",
                       "panel_seconds", "producer_peak_rss_bytes", "panel_peak_rss_bytes", "terminal_checks", "sampled_readout")},
        "quality": "UNKNOWN", "sustained_execution": "UNKNOWN", "readout_reuse_sample": "UNKNOWN",
        "predictability_on_unseen_attempts": "UNKNOWN", "minimum_cost_of_a_valid_ticket": "UNKNOWN",
        "network_base_compatibility": "UNKNOWN",
    }
    if review_directory is not None:
        require(court_directory is None and court_checker is not None and jobs_path is not None,
                "bundle review requires independent jobs and Court checker")
        court_directory = review_directory / "court"
    require((court_directory is None) == (court_checker is None), "supply both Court directory and checker")
    require(court_claim is None or court_directory is not None, "Court claim requires retained Court material and checker")
    if jobs_path is not None:
        jobs = load("jobs", jobs_path)
        require(sources["jobs"]["sha256"] == trial["jobs_sha256"], "assigned jobs differ from trial file")
        check_assigned_inputs(jobs, trial["attempts"], desc)
        result["assigned_input_roots_checked"] = len(trial["attempts"])
    if fixed_target is not None:
        threshold = exec_threshold(fixed_target)
        for record in trial["attempts"]:
            require(record["work"].get("fixed_target_decimal") == str(threshold), "trial differs from assigned EXEC target")
        result["assigned_fixed_target"] = fixed_target.lower()
    if review_directory is not None:
        result["trial_report_recheck"] = recheck_trial_reports(trial, review_directory, jobs, fixed_target)
    if court_directory is not None:
        result["model_free_recheck"] = recheck_court(trial, court_directory, court_checker.resolve(strict=True), court_claim)
    if "model_storage" in trial:
        result["local_trial"]["model_storage"] = trial["model_storage"]
    if quality_path:
        q = load("quality", quality_path)
        require(q["model"] == model_id and q["decoder_spec"] == model["spec"]
                and q["suite_sha256"] == sources["suite"]["sha256"], "quality target differs")
        quality = {}
        accepted = {case["id"]: set(map(normalized, case["accepted"])) for case in model["cases"]}
        require(len(accepted) == len(model["cases"]), "duplicate suite case")
        require(len({r["attempt"] for r in q["framed"]}) == len(q["framed"]), "duplicate quality attempt")
        for label, rows, copies in (("with_digits", q["framed"], suite["attempts_per_case"]),
                                    ("no_digits", q["controls_without_64_digits"], 1)):
            require(sorted(row["case"] for row in rows) == sorted(list(accepted) * copies), "quality cases differ from suite")
            scores = {}
            for kind in ("integer", "fp32"):
                values = [row[kind]["accepted"] for row in rows]
                require(all(type(v) is bool for v in values), "invalid quality score")
                matches = [normalized(row[kind]["text"]) in accepted[row["case"]] for row in rows]
                require(matches == values, "quality verdict differs from the fixed answers")
                scores[kind] = sum(matches)
            require(same_json(scores, q["accepted_counts"][label]), "quality counts differ from case results")
            quality[label] = {"responses": len(rows), "accepted": scores}
        result["quality"] = quality
    panel_inputs = (soak_panel, soak_jobs, soak_readout)
    if soak_fixed_target is not None or any(path is not None for path in panel_inputs):
        require(soak_path is not None and all(path is not None for path in panel_inputs),
                "Panel recheck requires soak summary, Panel report, jobs and Readout")
    if soak_path:
        soak = load("soak", soak_path)
        require(soak["model"] == model["source"] and soak["revision"] == model["revision"]
                and soak["decoder"] == model["spec"], "soak target differs")
        for key in ("artifact_sha256", "tokenizer_sha256", "frame_sha256"):
            require(soak[key] == trial[key], f"soak {key} differs")
        if quality_path:
            require(soak["quality_sha256"] == sources["quality"]["sha256"], "soak quality reference differs")
        check_readout_sample(soak["readout_check"], soak["attempts"], desc)
        count = soak["records"]
        decisions, positions = check_attempts(soak["attempts"], soak["terminal_checks"], desc, full_work=False)
        require(same_json([count, soak["decisions"], soak["positions"]], [len(soak["attempts"]), decisions, positions]),
                "soak totals differ from recorded attempts")
        if quality_path:
            historical = {r["attempt"]: r for r in q["framed"]}
            for attempt in soak["attempts"]:
                ref = historical.get(attempt["attempt"])
                if ref:
                    require(attempt["ticket"] == ref["ticket"] and same_json(attempt["output_ids"], ref["integer"]["ids"]),
                            "soak differs from the same quality attempt")
        result["sustained_execution"] = {key: soak[key] for key in
            ("scope", "records", "positions", "decisions", "runtime_sha256", "jobs_sha256", "usage", "readout_check")}
        if soak_panel is not None:
            result["sustained_execution"]["panel_claim_recheck"] = recheck_soak_panel(soak, desc, *panel_inputs, fixed_target=soak_fixed_target)
        if "separate_panel_storage_replay" in soak:
            replay = soak["separate_panel_storage_replay"]
            for key in ("jobs_sha256", "readout_sha256", "artifact_sha256", "producer_report_sha256"):
                require(replay[key] == soak[key], f"storage replay {key} differs from soak")
            result["sustained_execution"]["separate_panel_storage_replay"] = replay
    if readout_path:
        core = load("readout", readout_path)
        require(core["decoder_digest"] == model["spec"], "Readout decoder differs")
        for key in ("artifact_sha256", "tokenizer_sha256", "frame_sha256"):
            require(core[key] == trial[key], f"Readout {key} differs")
        require(same_json(core["width"], desc["width"]), "Readout width differs from descriptor")
        for index, row in enumerate(core["records"]):
            decisions = uint(row["decisions"], 32)
            require(uint(row["record"], 32) == index and 0 < decisions <= desc["max_new_tokens"]
                    and uint(row["bytes"], 64) == decisions * desc["width"] * 4, "invalid Readout row extent")
        n = len(core["records"])
        require(n > 0 and core["pairs"] == n * (n - 1) // 2, "Readout pair count differs")
        groups = Counter((r["bytes"], r["sha256"]) for r in core["records"])
        require(core["equal_readout_pairs"] == sum(v * (v - 1) // 2 for v in groups.values()), "Readout group counts differ")
        if soak_path:
            answers = Counter(tuple(a["output_ids"]) for a in soak["attempts"])
            require(core["equal_output_id_pairs"] == sum(v * (v - 1) // 2 for v in answers.values()), "output group counts differ")
            for key in ("jobs_sha256", "readout_sha256"):
                require(core[key] == soak[key], f"Readout {key} differs from soak")
            require([(v["attempt"], v["decisions"]) for v in core["records"]]
                    == [(v["attempt"], len(v["output_ids"])) for v in soak["attempts"]], "Readout attempts differ from soak")
        result["readout_reuse_sample"] = {key: core[key] for key in
            ("scope", "jobs_sha256", "readout_sha256", "pairs", "equal_output_id_pairs", "equal_readout_pairs")}
    return result


if __name__ == "__main__":
    parser = ReviewParser(description=__doc__)
    parser.add_argument("suite", type=Path)
    parser.add_argument("model_id")
    parser.add_argument("trial", type=Path, help="candidate trial or a collection keyed by HF source")
    for flag in ("quality", "soak", "readout", "soak-panel", "soak-jobs", "soak-readout"):
        parser.add_argument("--" + flag, type=Path)
    locations = parser.add_mutually_exclusive_group()
    locations.add_argument("--review-directory", type=Path, help="complete verified candidate output bundle")
    locations.add_argument("--court-directory", type=Path, help="retained End and Readout openings for this trial")
    parser.add_argument("--court-claim", nargs=2, metavar=("ATTEMPT", "TICKET"), help="check openings for one independently pinned claim")
    parser.add_argument("--court-checker", type=Path, help="model-free checker used to recheck the retained openings")
    parser.add_argument("--jobs", type=Path, help="independent fixed jobs for recomputation of every trial Input root")
    parser.add_argument("--fixed-target", help="independently assigned 33-byte big-endian EXEC target in hex")
    parser.add_argument("--soak-fixed-target", help="independently assigned 33-byte threshold for the sustained run")
    args = parser.parse_args()
    try:
        result = build(args.suite, args.model_id, args.trial, args.quality, args.soak, args.readout, args.court_directory, args.court_checker,
                       args.jobs, args.fixed_target, court_claim=args.court_claim, review_directory=args.review_directory, soak_panel=args.soak_panel, soak_jobs=args.soak_jobs, soak_readout=args.soak_readout,
                       soak_fixed_target=args.soak_fixed_target)
        print(json.dumps(result, indent=2, ensure_ascii=False, allow_nan=False))
    except CourtMismatch as error:
        parser.exit(2, f"runtime review material: {error}\n")
    except MissingCourtOpening as error:
        parser.exit(3, f"runtime review material: {error}\n")
    except (ValueError, subprocess.CalledProcessError, OSError, KeyError, TypeError, OverflowError) as error:
        parser.exit(1, f"runtime review material: {error}\n")
