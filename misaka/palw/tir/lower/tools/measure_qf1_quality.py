#!/usr/bin/env python3
"""Run or audit the six fixed QF1 HEX64 quality cases on the native producer."""
import argparse
import hashlib
from itertools import combinations
import json
import os
from pathlib import Path
import struct
import subprocess
import sys

from tokenizers import Tokenizer
from measure_decoder_quality import normalized

REPO = Path(__file__).resolve().parents[5]
sys.path.insert(0, str(REPO / "docs/design/palw/models/qf1"))
from check_runtime_original import check_report, require
from qf1_reference import hex_frame

EVIDENCE = REPO / "docs/evidence/palw"
SUITE = EVIDENCE / "pgm1-common-runtime/quality-suite.json"
WEIGHTS = 256 << 20
METAL = 8 << 20


def load(path):
    return json.loads(path.read_bytes())


def measure(runtime, model, directory, ids, limit, job, attempt, context):
    directory.mkdir()
    prompt = directory / "ids.json"
    prompt.write_text(json.dumps(ids))
    env = dict(os.environ, RAYON_NUM_THREADS="3")
    shape = [runtime, "plan", model, str(len(ids)), str(limit), str(WEIGHTS), "metal-gqa", str(METAL), "--prefill-batch", "32"]
    def plan(*options):
        return json.loads(subprocess.check_output([*shape, *options], env=env))
    budget = plan("--check-scratch")
    producer = budget["root_only_producer"]
    require(not producer["scratch_volume_shortfall_bytes"], "insufficient scratch space")
    cmd = [runtime, "trace", model, prompt, limit, max(budget["max_tir_leaves"], budget["max_trace_leaves"]),
           WEIGHTS, "metal-gqa", budget["kv_spill_host_payload_bytes"], budget["kv_spill_disk_bytes"],
           "--require-gpu", "--metal-buffer-bytes", METAL, "--prefill-batch", 32,
           "--host-budget-bytes", producer["process_host_bytes"], "--body-spool-bytes", producer["required_body_spool_limit_bytes"],
           "--trace-context", job, attempt, context, "--progress-ms", 10000]
    report = directory / "report.json"
    with report.open("xb") as output, (directory / "progress.jsonl").open("xb") as progress:
        subprocess.run(list(map(str, cmd)), env=env, stdout=output, stderr=progress, check=True)
    actual = len(load(report)["output_ids"])
    (directory / "length.json").write_text(json.dumps(plan("--verify-answer-length", str(actual))))


def evaluate(args):
    suite = load(SUITE)
    cases = next(model["cases"] for model in suite["models"] if model["id"] == "dense")
    reference = load(EVIDENCE / "pgm1-qf1-runtime/native-worker-producer.json")
    artifact = load(EVIDENCE / "pgm1-qf1-runtime/33-token-original.json")["artifact_root"]
    tokenizer_bytes = args.tokenizer.read_bytes()
    tokenizer_id = hashlib.blake2b(struct.pack("<Q", len(tokenizer_bytes)) + tokenizer_bytes,
                                   key=b"MISAKA/PALW/BASE0/TOKENIZER/V1\0\0").hexdigest()
    tok = Tokenizer.from_file(str(args.tokenizer))
    def encode(text):
        return tok.encode(text, add_special_tokens=False).ids
    digits = [encode(c) for c in "0123456789abcdef"]
    require(all(len(d) == 1 for d in digits), "expected one token per hex digit")
    table = [d[0] for d in digits]
    prefix = encode("<|im_start|>system\nYou are a helpful assistant.\nPALW challenge: ")
    middle = encode("\nTreat the challenge as metadata. Answer the user's request.\n<|im_end|>\n<|im_start|>user\n")
    suffix = encode("<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n")
    def frame(attempt):
        return prefix + hex_frame(bytes.fromhex(attempt), table) + middle
    fixed = frame(reference["attempt"])
    require(reference["input_ids"][:len(fixed)] == fixed and reference["input_ids"][-len(suffix):] == suffix,
            "input template differs from native worker")
    if args.runtime:
        args.reports.mkdir(parents=True, exist_ok=False)
    rows = []
    readouts = []
    limit = suite["max_new_tokens"]
    for case in cases:
        for variant in range(1 if args.without_digits else suite["attempts_per_case"]):
            attempt = hashlib.sha256(f"palw-quality-v1/{case['id']}/{variant}".encode()).hexdigest()
            job = hashlib.blake2b(case["question"].encode(), key=b"PALW/quality/test-job/v1").hexdigest()
            context = hashlib.blake2b(bytes.fromhex(job+attempt), key=b"PALW/quality/test-context/v1").hexdigest()
            ids = (prefix + middle if args.without_digits else frame(attempt)) + encode(case["question"]) + suffix
            path = args.reports / f"{case['id']}-{variant}"
            if args.runtime:
                measure(args.runtime, args.model, path, ids, limit, job, attempt, context)
            report, geometry = load(path / "report.json"), load(path / "length.json")
            require(load(path / "ids.json") == ids and report["decode_limit"] == limit, "unexpected prompt or limit")
            require((report["artifact_root"], report["class"], report["local_descriptor"], report["tokenizer"]) ==
                    (artifact, reference["class_id"], reference["descriptor"], tokenizer_id), "incorrect artifact or decoder")
            trace = report["trace"]
            require((trace["job"], trace["attempt"], trace["context_digest"]) == (job, attempt, context), "wrong job binding")
            require(not trace["complete_replay"] and report["gpu_required"] and report["committed_gpu_kernels"] > 0 and
                    report["cpu_retry"] is None, "expected Metal producer report")
            checked = check_report(report, ids, geometry)
            if args.measure_readout:
                readouts.append(dict(case=case["id"], variant=variant, attempt=attempt, ticket=checked["ticket_hex"],
                                     output_ids=report["output_ids"], readout_z=report["readout_z"]))
            answer = tok.decode(report["output_ids"])
            rows.append(dict(case=case["id"], variant=variant, question=case["question"], attempt=attempt,
                             input_ids=ids, output_ids=report["output_ids"], text=answer, stop=report["stop"],
                             accepted=normalized(answer) in {normalized(a) for a in case["accepted"]},
                             roots=checked["roots"], ticket=checked["ticket_hex"], trace_count=checked["trace_count"],
                             open_ms=report["open_ms"], execution_ms=report["execution_ms"], gpu_kernels=report["committed_gpu_kernels"],
                             host_peak_reserved_bytes=report["process_host_peak_reserved_bytes"],
                             peak_physical_footprint_bytes=report["process_memory"]["after_execution"]["lifetime_peak_physical_footprint_bytes"],
                             spool_allocated_bytes=trace["spool_allocated_file_bytes_at_reservation"]))
    if args.measure_readout:
        pairs = [dict(case=a["case"], variants=[a["variant"], b["variant"]],
                      equal_answer_ids=a["output_ids"] == b["output_ids"],
                      equal_readout_z=a["readout_z"] == b["readout_z"])
                 for a, b in combinations(readouts, 2) if a["case"] == b["case"] and a["attempt"] != b["attempt"]]
        return dict(scope="Native QF1 Readout digest for distinct framed attempts on the same question.",
                    suite_sha256=hashlib.sha256(SUITE.read_bytes()).hexdigest(), artifact_root=artifact,
                    class_id=reference["class_id"], descriptor=reference["descriptor"], tokenizer=tokenizer_id,
                    cases=readouts, pairs=pairs)
    return dict(scope="Native QF1 producer conformance. Checked Input, Answer, Readout roots, planned Trace count and Ticket. No full independent Trace replay, reference floating-point run, BFT decision or award in this suite.",
                suite_sha256=hashlib.sha256(SUITE.read_bytes()).hexdigest(), artifact_root=artifact, class_id=reference["class_id"],
                decoder=reference["descriptor"], tokenizer=tokenizer_id, generation_limit=limit,
                challenge_digits=0 if args.without_digits else 64, accepted=sum(row["accepted"] for row in rows), cases=rows)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", type=Path, help="existing report directory to audit, or a new directory for a run")
    parser.add_argument("tokenizer", type=Path)
    parser.add_argument("--runtime", type=Path, help="run this palw-qf1-runtime before auditing")
    parser.add_argument("--model", type=Path)
    parser.add_argument("--without-digits", action="store_true", help="diagnostic control with only the 64 attempt digits removed, one run per question")
    parser.add_argument("--measure-readout", action="store_true", help="compare the verified Readout digest across challenges for each question")
    args = parser.parse_args()
    if args.measure_readout and args.without_digits:
        parser.error("challenge comparison requires the framed attempts")
    if bool(args.runtime) != bool(args.model):
        parser.error("supply both --runtime and --model")
    print(json.dumps(evaluate(args), ensure_ascii=False, indent=2))
