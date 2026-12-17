"""Verify the selected receipts from accrual43 through the three decision heights.

Use the parent of accrual43 and the directory of RPC captures. The stopped
relay's path.gz (c9e987a90c68de450cab27bc0128e5c512ccc9bf5c4e78fe030e75bf879cc0e8)
supplies the pinned points at indices 113719..113736. No settlement inference.
"""
import argparse
from hashlib import sha256
import json
from pathlib import Path

import testnet12_accrual43 as audit
from testnet12_audit_fixtures import require
from testnet12_clock45 import root_after
from testnet12_deferred39 import crosses, decision
from testnet12_epoch38_branch import check_block

POINTS = "2ebdf30b87424068841a1c8d6bf3b99aa787f397bed1394e2413fa8e1b2cde13"


def join(pages, start, end):
    rows = []
    for page in pages:
        res = page["res"]
        added = res["addedChainBlockHashes"]
        batch = res["acceptedTransactionIds"]
        require(page["start"] == start and added and not res["removedChainBlockHashes"]
                and added == [x["acceptingBlockHash"] for x in batch], "broken page")
        rows.extend(batch)
        start = added[-1]
    keys = [x["acceptingBlockHash"] for x in rows]
    require(end in keys and len(set(keys + [pages[0]["start"]])) == len(keys)+1, "missing or repeated block")
    return rows[:keys.index(end)+1]


def verify(anchor, full, points, pages, history):
    rows = join(pages, full[0]["acceptedTransactions"][0]["verboseData"]["blockHash"], points[-1]["block"])
    blocks = history["blocks"]
    require(len(blocks) == len(points) == 18 and len(rows) == 1237, "wrong path length")
    require(rows[-17:] == history["receipts"], "changed crossing receipts")
    ids = [tx for row in rows for tx in row["acceptedTransactionIds"]]
    require(len(ids) == len(set(ids)), "repeated accepted transaction")
    checkpoints = {}
    for x in full:
        h = x["chainBlockHeader"]
        checkpoints[h["hash"]] = h["acceptedIdMerkleRoot"]
    for row, x in zip(rows, full):
        require(row["acceptingBlockHash"] == x["chainBlockHeader"]["hash"]
                and row["acceptedTransactionIds"] == [t["verboseData"]["transactionId"]
                                                       for t in x["acceptedTransactions"]], "wrong original receipts")
    for i, (point, b, row) in enumerate(zip(points, blocks, rows[-18:], strict=True)):
        h = b["header"]
        check_block(b, point["block"], True)
        require(point["block"] == row["acceptingBlockHash"] and h["daaScore"] == point["daa"], "wrong crossing")
        checkpoints[point["block"]] = h["acceptedIdMerkleRoot"]
        if i:
            require(b["verboseData"]["selectedParentHash"] == points[i-1]["block"]
                    and h["palwStateRoot"] == points[i-1]["root"]
                    and row["acceptedTransactionIds"][0] == blocks[i-1]["transactions"][0]["verboseData"]["transactionId"],
                    "wrong parent state or coinbase")
    root = anchor["acceptedIdMerkleRoot"]
    for row in rows:
        root = root_after(root, row["acceptedTransactionIds"])
        key = row["acceptingBlockHash"]
        if key in checkpoints:
            require(root == checkpoints[key], "broken accepted-ID root")
    return dict(receipts=len(rows), acceptedIds=len(ids), rootChecks=len(checkpoints),
                pathSha256=audit.fingerprint(rows), blockSha256=audit.fingerprint(
                    [[b["header"], b["transactions"]] for b in blocks]))


OVERLAY = "debccaa33f8ebf730da225ca4e0e4b186a54d72d3c0ff6ade22c3009a3bb096f"


def inspect_epochs(snapshot, full):
    # DbEpochAccumulatorStore prefix 198, BlockValidatorQualityPool 199.
    # A missing quality row contributes zero. Require all four selected keys
    # for each epoch, including those without a persisted nonzero value.
    totals = {}
    for e in range(15329, 15332):
        size, raw = snapshot["epochs"][str(e)]
        tally = bytes.fromhex(raw)
        require(size == len(tally) == 41 and tally[:24] == bytes(24) and tally[-1] == 1,
                "expected finalized zero-stake tally with no included validators")
        blocks = [(d, h, q) for d, h, _, q, _ in snapshot["blocks"] if d//2 == e]
        expected = [(h["daaScore"], h["hash"]) for entry in full
                    if (h := entry["chainBlockHeader"])["daaScore"]//2 == e]
        require(len(blocks) == 4 and [(d, h) for d, h, _ in blocks] == expected, "wrong epoch history")
        amount = 0
        for _, _, q in blocks:
            if q is not None:
                require(q[0] == len(bytes.fromhex(q[1])) == 8, "invalid quality row")
                amount += int.from_bytes(bytes.fromhex(q[1]), "little")
        require(amount == int.from_bytes(tally[24:40], "little"), "wrong epoch accrual")
        totals[e] = amount
    return totals


def report(root, folder, peers):
    data = audit.load(root)
    audit.reconcile(data)
    full = audit.history(data)
    reg, workers, _, tasks = audit.collect(data, full)
    raw = (folder / "points.json").read_bytes()
    require(sha256(raw).hexdigest() == POINTS, "changed relay points")
    points = json.loads(raw)
    results, identities, units = [], set(), set()
    for peer in peers:
        a, b, history = [json.loads((folder / f"{name}-{peer}.json").read_bytes())
                         for name in ("bridge", "next", "history")]
        require(a["unit"] == b["unit"] == history["unit"]
                and a["identity"] == b["identity"] == history["identity"], "changed RPC origin")
        identities.add(a["identity"]["peer"])
        units.add(a["unit"])
        anchor = data["series.gz"]["chainBlockAcceptedTransactions"][0]["chainBlockHeader"]
        require(a["start"] == anchor["hash"], "wrong origin")
        results.append(verify(anchor, full, points, [a, b], history))
    require(len(identities) == len(units) == len(peers) >= 3 and all(x == results[0] for x in results),
            "insufficient distinct matching peers")
    overlay = (folder / "overlay.json").read_bytes()
    require(sha256(overlay).hexdigest() == OVERLAY, "wrong snapshot")
    totals = inspect_epochs(json.loads(overlay), full)
    buckets = []
    for target in sorted({decision(t["daa"]) for t in tasks}):
        i, = [i for i in range(1, len(points)-1) if crosses(points[i-1]["daa"], points[i]["daa"], target)]
        subset = [t for t in tasks if decision(t["daa"]) == target]
        e = subset[0]["daa"]//2
        require(history["blocks"][i]["transactions"][0]["outputs"] == [], "unexpected payout")
        buckets.append(dict(daa=target, epoch=e, sources=len(subset), validatorFeeSompi=sum(t["feePortion"] for t in subset),
                            fullEpochQualitySompi=totals[e], expectedStake=0, included=0, finalized=True,
                            coinbaseOutputs=len(history["blocks"][i]["transactions"][0]["outputs"])))
    return dict(**results[0], units=sorted(units), sourceTransactions=len(reg), workerOutputs=len(workers),
                crossings=buckets, settlementVerified=False, relayPointsSha256=POINTS, relayOverlaySha256=OVERLAY)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("root", type=Path)
    p.add_argument("folder", type=Path)
    p.add_argument("peers", nargs="+", type=int)
    args = p.parse_args()
    print(json.dumps(report(args.root, args.folder, args.peers), indent=2))
