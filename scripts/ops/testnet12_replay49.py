"""Reconcile archived BASE results against PAV2 and material records. Supply E.

Never execute commands or source bundled in base.json. The out2 transcript
contains material digests and timings, not a second set of execution roots.
"""
import argparse
from hashlib import sha256
import json
from pathlib import Path
from statistics import median
import struct

from testnet12_audit_fixtures import read_pinned, require
import testnet12_duties48 as duties
import testnet12_parent46 as parents
from testnet12_parent46_signatures import attempt_id, DOMAIN
from testnet12_resume_observations import digest

MANIFEST = "abf201cce88f006708c413fb5855920c922d1cf96202b5ebc5081450c36bfca6"
BASE = ("f1c5635c6e47e96e7af864789c94523335dc56584af297cb8cc19021c228b897"
        "bee1a50145597e45f8ca2727349bf4aa352a98cc05274b7f059a176642f623c8")


def load(root):
    folder = root / "replay49"
    manifest = (folder / "inputs.sha256").read_bytes()
    require(sha256(manifest).hexdigest() == MANIFEST, "changed replay49 manifest")
    pins = {name: pin for pin, name in (line.split() for line in manifest.decode().splitlines())}
    jobs = (folder / "jobs.txt").read_bytes()
    require(sha256(jobs).hexdigest() == pins["jobs.txt"], "changed BASE inputs")
    # Do not read the separate q16–q20 experiments.
    data = {name: read_pinned(folder / name, pins[name]) for name in ("base.json", "base-summary.json")}
    archive = duties.load(root)
    _, captures = parents.load(root)
    data.update(jobs=jobs, report=archive["report.json"], answers=archive["answer-b.json"]["rows"],
                kept=archive["material.json"]["b"]["kept"], captures=captures)
    return data


def check_header(captures, item, cid, anchor, daa, roots):
    block, claim, score, model, bond, job, ticket, kind = item
    tx = captures["tx-" + block + ".gz"]
    h = tx["header"]
    require(block == h["hash"] == parents.keyed(b"BlockHash64", parents.header_bytes(h, False)).hex()
            and score == h["daaScore"] == daa and kind == tx["verboseData"]["blockKind"] == "FALLBACK",
            "different BASE capture")
    raw = bytes(h["palwCommitment"])
    derived, draw = parents.job_ticket(h)
    require(raw[6:70] == DOMAIN and raw[134:198].hex() == model == BASE
            and bond == raw[198:262].hex() + ":5" and int.from_bytes(raw[262:266], "little") == 5
            and raw[270:2862].hex() == captures["bond.json"]["b"]["bond"][bond]
            and claim == cid == attempt_id(raw[4:3266]).hex() and job == anchor == derived.hex()
            and ticket == str(draw), "different signed job")
    # PalwAttemptUnsignedV2 v6 places execution_root after the trace manifest and retention fields.
    require(roots == [raw[start:start+64].hex() for start in (2990, 3054, 3202)], "header roots")


def inspect(data):
    base, summary = data["base.json"], data["base-summary.json"]
    jobs = data["jobs"].decode("ascii").splitlines()
    outputs = base["out2"].splitlines()
    require(base["jobs_sha256"] == sha256(data["jobs"]).hexdigest() and base["exit2"].strip() == "0"
            and len(jobs) == len(outputs) == 21, "incomplete second run")
    controls = data["report"]["claims"][:5]
    items = [r for r in data["captures"]["signatures.json"]["items"] if r[3] == BASE]
    materials = {r[0]: r[1:] for r in data["report"]["prompts"] if r[1] == "b"}
    kept = {r["index"]: r for r in data["kept"] if r["index"] >= 130}
    require(len(items) == len(data["answers"]) == len(materials) == len(kept) == 16, "BASE coverage")
    timings, scores, ids, anchors = [], set(), set(), set()
    for i, (line, output) in enumerate(zip(jobs, outputs)):
        cid, anchor, score, prompt, *roots = line.split()
        require(cid not in ids and anchor not in anchors and len(roots) == 3
                and all(map(digest, [cid, anchor, *roots])), "invalid or repeated job")
        ids.add(cid)
        anchors.add(anchor)
        daa = int(score)
        # palw_attempt_rules_v1::prompt_block, counter 0, RC vocabulary of 1024.
        words = parents.keyed(b"misaka-palw/base0/rc-job-prompt/v1", bytes.fromhex(anchor) + bytes(8))
        require(prompt == ",".join(str(w % 1024) for w in struct.unpack("<8Q", words)), "different prompt")
        *fields, material, elapsed = output.split()
        require(fields == [cid, score, "MerkleV1", "8", "1", "1599245"] and digest(material, 64)
                and elapsed.isdecimal() and int(elapsed) > 0, "different saved output")
        if i < 5:
            row = controls[i]
            require(row["id"] == cid and row["phase"] == "final" and row["clock"]["acceptedDaa"] == daa,
                    "historical control")
            continue
        j = i - 5
        check_header(data["captures"], items[j], cid, anchor, daa, roots)
        answer, record = data["answers"][j], kept[130+j]
        require(answer[:3] == [cid, anchor, 8] and answer[4] == 1 and record["answer"] == [112, answer[5]]
                and record["group"] == "own" and record["sha256"] == material and record["meta"][1] == 1599245
                and materials.get(cid) == ["b", 8, 1599245, material], "saved material mismatch")
        timings.append(int(elapsed))
        scores.add(daa)
    expected = dict(start=base["start2"].strip(), end=base["end2"].strip(), controls=len(controls),
                    matched=len(timings), min_us=min(timings), median_us=median(timings),
                    max_us=max(timings), total_us=sum(timings), daa=sorted(scores))
    require(expected == summary and sorted(scores) == list(range(30654, 30666)), "BASE-only summary")
    return dict(savedSummary=expected, signedHeaderRootTriples=len(items), materialDigests=len(kept),
                controlsHeaderChecked=False, signaturesReverified=False, modelExecuted=False,
                rootsEmittedInOut2=False, releaseLibraryIdentity=None, authorizationAtInference=None,
                acceptedOnSelectedChain=None, workerStartIntervals=None)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(inspect(load(parser.parse_args().root)), sort_keys=True))
