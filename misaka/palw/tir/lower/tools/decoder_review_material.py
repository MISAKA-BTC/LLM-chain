#!/usr/bin/env python3
"""Summarize pinned runtime measurements for review of one HEX64 model candidate."""
import argparse
import hashlib
import json
from collections import Counter
from pathlib import Path

from check_decoder_work import check_descriptor, hash64, require, same_json, tree, u32s, uint, work_ticket
from measure_decoder_quality import normalized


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


def build(suite_path, model_id, trial_path, quality_path=None, soak_path=None, readout_path=None):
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
    require(trial["sampled_readout"]["wrong_ticket_exit"] == 1, "missing wrong-ticket rejection")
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
    if soak_path:
        soak = load("soak", soak_path)
        require(soak["model"] == model["source"] and soak["revision"] == model["revision"]
                and soak["decoder"] == model["spec"], "soak target differs")
        for key in ("artifact_sha256", "tokenizer_sha256", "frame_sha256"):
            require(soak[key] == trial[key], f"soak {key} differs")
        if quality_path:
            require(soak["quality_sha256"] == sources["quality"]["sha256"], "soak quality reference differs")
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
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("suite", type=Path)
    parser.add_argument("model_id")
    parser.add_argument("trial", type=Path, help="candidate trial or a collection keyed by HF source")
    for flag in ("quality", "soak", "readout"):
        parser.add_argument("--" + flag, type=Path)
    args = parser.parse_args()
    try:
        result = build(args.suite, args.model_id, args.trial, args.quality, args.soak, args.readout)
        print(json.dumps(result, indent=2, ensure_ascii=False, allow_nan=False))
    except (ValueError, OSError, KeyError, TypeError, OverflowError) as error:
        parser.exit(1, f"runtime review material: {error}\n")
