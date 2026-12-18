"""Match the 07:05:20–07:39 JST journal slice to candidate blocks on three active nodes."""
from collections import Counter
import json
from pathlib import Path
import re
import sys

from testnet12_audit_fixtures import require
from testnet12_build_history import fingerprint, read
from testnet12_epoch38_branch import check_block

H = r"([0-9a-f]{128})"
DROP = re.compile(r"Block " + H + r" is disqualified from virtual chain \(PALW state\): class " + H
                  + r" is frozen scope=candidate origin=own-block parent=" + H + r" daa=(\d+)$")
WORK = re.compile(r"PALW: (own|merged) work refused scope=candidate origin=(own-block|merge) stage=fold source=" + H
                  + r" color=(self|blue|genuine-red) target=" + H + r" parent=" + H + r" daa=(\d+)"
                  + r" reason=model_mining_authorized_at_cut class=" + H
                  + r" class_status=active common_admission=true protocol_cut=Some\(24618\)"
                  + r" mining_authorization=denied consensus_error=FrozenClass$")


def classify(log, blocks):
    drops, own, merged = [], [], []
    for line in log.splitlines():
        if "is disqualified from virtual chain" in line:
            drop = DROP.search(line)
            require(drop is not None, "unknown disqualification")
            drops.append(drop.groups())
        if "work refused scope=candidate" in line:
            work = WORK.search(line)
            require(work is not None, "unclassified refusal")
            kind, origin, src, color, target, parent, daa, cls = work.groups()
            if kind == "own":
                require(src == target and origin == "own-block" and color == "self", "wrong own attribution")
                own.append((src, cls, parent, daa))
            else:
                require(src != target and origin == "merge" and color == "blue", "wrong merge attribution")
                merged.append((src, target, cls, parent, daa))
    require(len(drops) == len(blocks) == 17 and Counter(drops) == Counter(own)
            and Counter(row[0] for row in drops) == Counter(blocks.keys()), "unpaired disqualification")
    require(len(merged) == len(set(merged)) == 17 and len({x[1] for x in own} | {x[2] for x in merged}) == 1,
            "unexpected merge or class")
    for key, _, parent, _ in drops:
        b = blocks[key]
        check_block(b, key, False)
        require(b["verboseData"]["blockKind"] == "FALLBACK" and
                b["verboseData"]["selectedParentHash"] == parent, "wrong candidate")
    return sorted(own), sorted(merged)


def report(folder, reward):
    ids = (0, 1, 3)
    route = read(folder, ids, reward)
    def load(name):
        return json.loads((folder/name).read_bytes())
    views = []
    for i in ids:
        refused = load(f"refused{i}.json")
        own, merged = classify((folder/f"window{i}.txt").read_text(), refused)
        views.append((refused, own, merged))
    require(all(view == views[0] for view in views), "candidate views differ")
    blocks, own, merged = views[0]
    history = load("peer0.json")
    extras = load("merge0.json")
    selected = {b["header"]["hash"]: b for b in history["blocks"]}
    receipt = {r["acceptingBlockHash"]: r["acceptedTransactionIds"] for r in history["receipts"]}
    overlap = set(blocks).intersection(extras)
    require(all(blocks[k] == extras[k] for k in overlap), "different merge bodies")
    matches = []
    for src, target, cls, parent, daa in merged:
        if target not in receipt:
            continue
        b = selected[target]
        require(src in b["verboseData"]["mergeSetBluesHashes"] and src in extras
                and b["verboseData"]["selectedParentHash"] == parent, "wrong merge target")
        if src in overlap:
            txids = blocks[src]["verboseData"]["transactionIds"][1:]
            require(set(txids) <= set(receipt[target]), "missing carrier receipt")
            matches.append((src, target, len(txids)))
    require(Counter(k for k, _, _ in matches) == Counter(overlap), "unmatched merge")
    return dict(startJst="2026-12-18 07:05:20", endJst="2026-12-18 07:39:00", units=route["units"],
                classId=own[0][1], status="active", reason="model_mining_authorized_at_cut", authorization="denied",
                excluded=len(own), mergeRefusals=len(merged), commonSourceCount=len(set(blocks) & {x[0] for x in merged}),
                insideRoute=len(matches), acceptedNonCoinbase=sum(n for _, _, n in matches),
                disqualifiedBlockSha256=fingerprint(blocks), journalFactsSha256=fingerprint([own, merged]),
                historySha256=route["historySha256"], originIdentified=False)


if __name__ == "__main__":
    print(json.dumps(report(Path(sys.argv[1]), sys.argv[2]), indent=2))
