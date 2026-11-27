#!/usr/bin/env python3
"""Compare two decoder families using the shipped HF fixtures and normal CLI entry points."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def check_family(binaries, work, model, metal_budget):
    def run(command, *args, threads=2, should_pass=True):
        result = subprocess.run(
            [binaries / command, *map(str, args)], capture_output=True, text=True,
            env=dict(os.environ, RAYON_NUM_THREADS=str(threads)), check=False,
        )
        if should_pass != (result.returncode == 0):
            raise RuntimeError(f"{command} returned {result.returncode}\n{result.stderr}")
        return result

    sequences = work / "sequences.json"
    sequences.write_text(json.dumps({"source": "fixed fixture input", "sequences": [[2, 4, 8, 16], [3, 1, 2, 6]]}))
    prompts = work / "prompts.json"
    prompts.write_text(json.dumps({"records": [{"input_ids": [3, 7, 1]}, {"input_ids": [2, 3]}]}))
    artifact = work / "model.palwtir"
    repeat = work / "repeat.palwtir"
    for path, threads in [(artifact, 1), (repeat, 3)]:
        run("palw-tir-convert", model, "--calib", sequences, "--out", path, "--max-window", 16, threads=threads)
    assert digest(artifact) == digest(repeat)

    def generate(*options, should_pass=True):
        report = work / "result.json"
        result = run("palw-tir-generate", artifact, *options, "--out", report, should_pass=should_pass)
        return json.loads(report.read_bytes()) if should_pass else result.stderr

    tiers = ["--pin-below-bytes", 0]
    refused = generate("--prompts", prompts, "--weight-budget-bytes", 1, *tiers, should_pass=False)
    match = re.search(r"(?:floor of|require at least) (\d+)", refused)
    if not match:
        raise ValueError(refused)
    floor = int(match[1])
    runs, logits = [], []
    for mode, flags in [("resident", []), ("streamed", ["--weight-budget-bytes", floor, *tiers])]:
        runs.append(generate("--prompts", prompts, "--new-tokens", 3, *flags))
        path = work / (mode + ".logits")
        result = generate("--sequences", sequences, "--logits-out", path, "--integer-logits", *flags)
        assert result["encoding"] == "i64le" and path.stat().st_size == 8 * 64 * 8
        logits.append(digest(path))
    assert logits[0] == logits[1] and runs[0]["records"] == runs[1]["records"]
    assert runs[1]["weights"]["whole_reads"] == 0
    if model.name == "mixtral":
        assert runs[1]["weights"]["routed_read_bytes"] > 0 and runs[1]["weights"]["routed_evictions"] > 0
    assert generate("--prompts", prompts, "--new-tokens", 0)["records"][0]["generated"] == []

    readout_path = work / "decision.rows"
    single = work / "single.json"
    single.write_text(json.dumps({"records": [{"input_ids": [3, 7, 1]}]}))
    options = ["--prompts", single, "--new-tokens", 3, "--readout-out", readout_path]
    full = generate(*options)
    source = full["readout"]
    row_bytes = source["width"] * 4
    raw = readout_path.read_bytes()
    assert source["rows"] == 3 and len(raw) == 3 * row_bytes
    streamed = generate(*options, "--weight-budget-bytes", floor, *tiers)
    assert streamed["readout"] == source and readout_path.read_bytes() == raw
    first = full["records"][0]["generated"][0]
    stopped = generate(*options, "--eos", first)
    assert stopped["records"][0]["generated"] == [first] and readout_path.read_bytes() == raw[:row_bytes]
    single.write_text(json.dumps({"records": [{"input_ids": [3, 7, 1]}, {"input_ids": [2 ** 32]}]}))
    assert "outside the vocabulary" in generate(*options, should_pass=False)
    assert readout_path.read_bytes() == raw[:row_bytes]
    empty = generate("--prompts", prompts, "--new-tokens", 0, "--readout-out", readout_path)
    assert empty["readout"]["rows"] == 0 and readout_path.read_bytes() == b""

    device = {}
    if metal_budget is not None:
        for name, flags in [("resident", []), ("streamed", ["--weight-budget-bytes", floor, *tiers])]:
            gpu = ["--metal-buffer-bytes", metal_budget, *flags]
            run_gpu = generate("--prompts", prompts, "--new-tokens", 3, *gpu)
            assert run_gpu["records"] == runs[0]["records"]
            observed = generate("--sequences", sequences, "--logits-out", path, "--integer-logits", *gpu)
            assert digest(path) == logits[0]
            device[name] = observed["metal"]

    # A malformed second sequence must preserve the previous complete output.
    sequences.write_text(json.dumps({"sequences": [[1], [2 ** 32 + 3]]}))
    error = generate("--sequences", sequences, "--logits-out", path, "--integer-logits", should_pass=False)
    assert "token at index" in error and digest(path) == logits[1]
    return dict(family=model.name, fixture=True, weights_sha256=digest(model / "model.safetensors"),
                artifact_bytes=artifact.stat().st_size, artifact_sha256=digest(artifact),
                records=runs[0]["records"], metal=device, integer_logits_sha256=logits[0], weights=runs[1]["weights"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", type=Path, help="directory with palw-tir-convert and the node-runtime palw-tir-generate")
    parser.add_argument("--metal-buffer-bytes", type=int, help="also compare Metal in both placements")
    args = parser.parse_args()
    fixtures = Path(__file__).resolve().parents[1] / "tests/fixtures/hf"
    reports = []
    for family in ("llama", "mixtral"):
        with tempfile.TemporaryDirectory() as work:
            reports.append(check_family(args.binaries.resolve(), Path(work), fixtures / family, args.metal_buffer_bytes))
    print(json.dumps(reports, indent=2))


if __name__ == "__main__":
    main()
