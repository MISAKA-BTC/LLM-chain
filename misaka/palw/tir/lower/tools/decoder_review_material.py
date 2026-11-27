#!/usr/bin/env python3
"""Summarize pinned runtime measurements for review of one HEX64 model candidate."""
import argparse
import hashlib
import json
from collections import Counter
from pathlib import Path

from check_decoder_work import check_descriptor, require, same_json
from measure_decoder_quality import normalized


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
    require(trial["attempts"] and len(trial["terminal_checks"]) == len(trial["attempts"])
            and trial["sampled_readout"]["wrong_ticket_exit"] == 1, "incomplete technical trial")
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
        require(count > 0 and len({r["attempt"] for r in soak["attempts"]}) == count == len(soak["attempts"])
                and len(soak["terminal_checks"]) == count, "incomplete soak batch")
        if quality_path:
            historical = {r["attempt"]: r for r in q["framed"]}
            for attempt in soak["attempts"]:
                ref = historical.get(attempt["attempt"])
                if ref:
                    require(attempt["ticket"] == ref["ticket"] and same_json(attempt["output_ids"], ref["integer"]["ids"]),
                            "soak differs from the same quality attempt")
        result["sustained_execution"] = {key: soak[key] for key in
            ("scope", "records", "positions", "decisions", "runtime_sha256", "jobs_sha256", "usage", "readout_check")}
    if readout_path:
        core = load("readout", readout_path)
        require(core["decoder_digest"] == model["spec"], "Readout decoder differs")
        for key in ("artifact_sha256", "tokenizer_sha256", "frame_sha256"):
            require(core[key] == trial[key], f"Readout {key} differs")
        n = len(core["records"])
        require(n > 0 and core["pairs"] == n * (n - 1) // 2, "Readout pair count differs")
        groups = Counter((r["bytes"], r["sha256"]) for r in core["records"])
        require(core["equal_readout_pairs"] == sum(v * (v - 1) // 2 for v in groups.values()), "Readout group counts differ")
        if soak_path:
            answers = Counter(tuple(a["output_ids"]) for a in soak["attempts"])
            require(core["equal_output_id_pairs"] == sum(v * (v - 1) // 2 for v in answers.values()), "output group counts differ")
            for key in ("jobs_sha256", "readout_sha256"):
                require(core[key] == soak[key], f"Readout {key} differs from soak")
            require([v["attempt"] for v in core["records"]] == [v["attempt"] for v in soak["attempts"]],
                    "Readout attempts differ from soak")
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
