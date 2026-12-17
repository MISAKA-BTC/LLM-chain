"""Reconcile the join53 selected history with pinned four-node virtual UTXO reads."""
import argparse
from collections import Counter, defaultdict
import gzip
from hashlib import sha256
import json
from pathlib import Path

from testnet12_accrual43 import point, transaction
from testnet12_audit_fixtures import require
from testnet12_clock45 import root_after
from testnet12_epoch35_fees import COINBASE, digest as fingerprint, source_fees, split
from testnet12_epoch38_branch import check_block
from testnet12_resume_observations import PEERS, digest

PINS = {
    "join53": "5af74e550d678854ac193b2e4645e1b99341367a23e7e9eb6d7bd2f9740ac1b2",
    "join53-extra": "ad27dd0699d6cdbf34149df1c38b439c6a0da7db5ded24d7f6384b6b03e62d5f",
}


def load(root):
    def read(path, pin):
        body = path.read_bytes()
        require(sha256(body).hexdigest() == pin, "changed input " + path.name)
        return body

    data = {}
    for folder, pin in PINS.items():
        manifest = read(root / folder / "inputs.sha256", pin)
        for line in manifest.decode().splitlines():
            checksum, name = line.split()
            key = Path(name).name
            body = read(root / folder / name.replace("/", "-"), checksum)
            # The pinned reference scripts are data only.
            if key.endswith((".json", ".gz")):
                require(key not in data, "duplicate observation")
                data[key] = json.loads(gzip.decompress(body) if key.endswith(".gz") else body)
    data["series.gz"] = json.loads(gzip.decompress(read(root / "clock45/series.gz",
        "dfe786ed4c9b1041700ff7492e0aed3c37b2898e518c8d9ee9f8b2697ba00fe6")))
    parent = data["series.gz"][0]["acceptedTransactions"][0]["verboseData"]["blockHash"]
    require(digest(parent), "bad start")
    data["start"] = json.loads(gzip.decompress(read(root / "epoch36" / (parent + ".gz"),
        "d2e967905f50e2146628cfb454219616b1f482e1badd99995fb0eed4c50e1d4e")))["header"]
    return data


def txid(tx):
    return tx["verboseData"]["transactionId"]


def same_tx(left, right):
    # V2 adds the accepted input UTXO. Compare all serialized input fields without that metadata.
    def body(tx):
        return {**tx, "inputs": [{k: v for k, v in i.items() if k != "verboseData"} for i in tx["inputs"]]}
    require(body(left) == body(right), "source transaction mismatch")


def selected_history(parent, batches):
    """Verify consecutive V2 receipts after the supplied selected parent."""
    accepted, path, records, ordinary = {}, set(), [], []
    for batch in batches:
        head, txs = batch["chainBlockHeader"], batch["acceptedTransactions"]
        ids = list(map(txid, txs))
        h = head["hash"]
        require(digest(h) and h not in path and txs and txs[0]["subnetworkId"] == COINBASE
                and txs[0]["verboseData"]["blockHash"] == parent["hash"] in head["parentsByLevel"][0][1]
                and all(map(digest, ids)) and len(set(ids)) == len(ids) and not accepted.keys() & set(ids)
                and root_after(parent["acceptedIdMerkleRoot"], ids) == head["acceptedIdMerkleRoot"],
                "selected parent, repeated transaction or accepted root")
        records.append(dict(acceptingBlockHash=h, acceptedTransactionIds=ids))
        path.add(h)
        accepted.update((txid(t), (head, t)) for t in txs)
        ordinary.extend(txs[1:])
        parent = head
    return accepted, path, records, ordinary


def history(data):
    prefix, later, (follow, blocks) = data["series.gz"], data["later.gz"], data["follow.gz"]
    require((len(prefix), len(later), len(follow), len(blocks)) == (55, 44, 2, 2), "history lengths")
    accepted, path, records, ordinary = selected_history(data["start"], prefix + later + follow)
    prior = data["verified-path.gz"]["records"]
    require(prior[-79:] == records[:79] and len(ordinary) == 24, "different selected prefix")
    previous = later[-1]["chainBlockHeader"]
    for entry, block in zip(follow, blocks, strict=True):
        h, v = block["header"], block["verboseData"]
        require(h["hash"] == v["hash"] == entry["chainBlockHeader"]["hash"] and v["isChainBlock"] is True
                and v["selectedParentHash"] == previous["hash"] and all(h[k] == val for k, val in
                    entry["chainBlockHeader"].items() if k != "parentsByLevel"), "wrong follow branch")
        previous = h
    return accepted, path, ordinary, Counter(i for r in prior for i in r["acceptedTransactionIds"])


def fleet(data, name, pin, hosts=PEERS, **checks):
    peers = data[name + ".json"]
    require(peers.keys() == set(hosts), "missing peer")
    ref = peers[next(iter(hosts))]["u"]
    for key in hosts:
        peer = peers[key]
        require(peer["unit"] == PEERS[key] and peer["u"] == ref and all(peer[k] == v for k, v in checks.items()),
                "different peer observation")
        if name in ("all", "coins", "inputs", "first-tail", "tail"):
            require(peer["first"] == peer["last"] == pin, "unstable virtual parents")
    pages = ref if isinstance(ref, list) else [ref]
    require(all(p["available"] is True and [p["sink"], p["virtualDaa"]] == pin[:2] for p in pages), "wrong UTXO view")
    rows = [r for page in pages for r in page["outpoints"]]
    result = {r["outpoint"]: r for r in rows}
    require(len(rows) == len(result), "duplicate outpoint")
    return result


def accounting(data, accepted, path, ordinary, used):
    report, full, extra = data["accounting.json"], data["full.gz"], data["source-blocks.gz"]
    points = fleet(data, "all", report["pin"], sha={h: fingerprint(b) for h, b in full.items()})
    prior = fleet(data, "coins", data["coins.json"]["b"]["first"], sha=fingerprint(extra))
    require(len(full) == 67 and len(points) == 13 and all(points[k] == prior[k] for k in points.keys() & prior.keys())
            and all(full[h] == extra[h] for h in full.keys() & extra.keys()), "candidate reads")
    pages = data["all.json"]["b"]["u"]
    require([len(page["reserveBalances"]) for page in pages] == [64, 3] and
            sorted(r["blockHash"] for page in pages for r in page["reserveBalances"]) == sorted(full), "block coverage")
    blocks = {**full, **extra}
    coins = {h: check_block(b, h, h in path) for h, b in blocks.items()}
    # This earlier request covered the 21 merge candidates and the selected
    # source coinbases. One selected coinbase predates the 13-output window.
    prior_blocks = {r["block"] for r in data["merge.json"]} | (extra.keys() & path)
    prior_ids = {txid(t) for h, t in coins.items() if h in prior_blocks and t["outputs"]}
    require(prior.keys() == {tid + ":0" for tid in prior_ids} and len(prior) == 11
            and len(prior.keys() & points.keys()) == 10, "prior outpoint coverage")
    for tid in prior_ids:
        key = tid + ":0"
        if key not in points:
            require(tid in accepted and used[tid] == 1, "prior-only receipt")
            head, t = accepted[tid]
            out, = t["outputs"]
            require(prior[key] == point(key, out["value"], head["daaScore"], out["scriptPublicKey"], True),
                    "prior-only coinbase")
    require(len(coins) == report["counts"]["coinbase"] == 71 and
            sum(len(b["transactions"]) - 1 for b in blocks.values()) == report["counts"]["4b/010032"] == 6,
            "source coverage")
    receipts = [t for t in ordinary if t["verboseData"]["blockHash"] in blocks]
    fees, _ = source_fees(receipts, set())
    reserve, worker = split(fees)
    require(len(receipts) == 6 and list(map(txid, receipts)) == report["ids"] and fees == report["fees"]
            and len(fees) == 5 and sum(fees.values()) == 4869437, "fee sources")
    for src in fees:
        originals = blocks[src]["transactions"][1:]
        selected = [t for t in receipts if t["verboseData"]["blockHash"] == src]
        require(len(originals) == len(selected), "source transaction count")
        for t, accepted_tx in zip(originals, selected, strict=True):
            same_tx(t, accepted_tx)
            require(used[txid(t)] == 1, "fee receipt multiplicity")
    groups, expected = defaultdict(list), {}
    for h, block in full.items():
        coin = coins[h]
        if not coin["outputs"]:
            continue
        v, tid = block["verboseData"], txid(coin)
        sources = fees.keys() & set(v["mergeSetBluesHashes"] + v["mergeSetRedsHashes"])
        require(len(sources) == len(coin["outputs"]) == 1, "ambiguous coinbase")
        src, out = next(iter(sources)), coin["outputs"][0]
        present = h in path
        key = tid + ":0"
        require(out["value"] == worker[src] and used[tid] == int(present) and (tid in accepted) == present
                and key not in expected, "candidate fee or acceptance")
        expected[key] = point(key, 0)
        if present:
            head, seen = accepted[tid]
            same_tx(coin, seen)
            require(all(accepted[txid(t)][0]["hash"] == h for t in receipts if t["verboseData"]["blockHash"] == src),
                    "wrong fee accepting block")
            expected[key] = point(key, out["value"], head["daaScore"], out["scriptPublicKey"], True)
        groups[src].append([h, tid, out["value"], out["scriptPublicKey"], present])
    require(expected == points and groups == report["groups"] and groups.keys() == fees.keys()
            and all(sum(row[-1] for row in g) == 1 and len({row[3] for row in g}) == 1 for g in groups.values()),
            "one selected outpoint per source")
    return dict(feeSources=len(fees), candidateOutputs=len(points), present=5, absent=8,
                priorOutputs=len(prior), sharedOutputs=len(prior.keys() & points.keys()),
                grossSompi=sum(fees.values()), workerSompi=sum(worker.values()), differenceSompi=reserve)


def ledger(data, accepted, ordinary):
    report = data["ledger.json"]
    pin = report["pin"]
    parents, delta = data["parents.gz"]
    require(sorted(parents) == pin[2] and pin[0] == data["later.gz"][-1]["chainBlockHeader"]["hash"]
            and pin[1] == 30689 and not any(delta[k] for k in
                ("addedChainBlockHashes", "removedChainBlockHashes", "chainBlockAcceptedTransactions")),
            "virtual parent set or premature receipts")
    reads = [fleet(data, "inputs", pin), fleet(data, "later", pin, sha=fingerprint(data["later.gz"])),
             fleet(data, "parents", pin, p=fingerprint(parents), n=fingerprint(delta), before=pin[0], after=pin[0])]
    points = {k: v for page in reads for k, v in page.items()}
    require(list(map(len, reads)) == [12, 10, 2] and len(points) == 24, "overlapping UTXO reads")
    # Apply each ordinary transaction once. Before the two follow-up blocks, the
    # last two outputs were already in the virtual set, without selected receipts.
    initial, lines, tips, outputs, fees = {}, defaultdict(list), {}, {}, []
    for t in ordinary:
        tid = txid(t)
        head = accepted[tid][0]
        row = transaction(t, head["daaScore"])
        prev = row["prev"][:-2]
        require(row["fee"] > 0 and t["payload"].startswith("010032") and tid not in outputs, "ordinary transaction")
        if prev not in outputs:
            require(prev not in initial and prev not in accepted, "repeated initial spend")
            initial[prev] = row["amount"]
            tips[prev] = prev
        else:
            source = outputs[prev]
            require(prev in tips and (source["amount"], source["scriptHex"], source["blockDaaScore"]) ==
                    (row["amount"], row["script"][4:], row["daa"] - row["age"]), "double spend or wrong predecessor")
        origin = tips.pop(prev)
        tips[tid] = origin
        lines[origin].append(tid)
        fees.append(row["fee"])
        outputs[tid] = point(tid + ":0", row["out"], row["daa"], row["script"])
    require(len(lines) == 3 and all(len(line) == 8 for line in lines.values()) and lines == report["lines"]
            and initial == report["initial"] and fees == report["fees"], "wrong lineage or fee")
    expected = {key + ":0": out if key in tips else point(key + ":0", 0) for key, out in outputs.items()}
    end = sum(outputs[k]["amount"] for k in tips)
    require(points == expected and end == report["remaining"] == sum(initial.values()) - sum(fees), "virtual balance")
    return dict(lineages=len(lines), ordinaryTransactions=len(outputs), remainingSompi=end, feesSompi=sum(fees)), reads[-1]


def tail(data, virtual):
    pin = data["ledger.json"]["pin"]
    parents = data["parents.gz"][0]
    pending = [t for b in parents.values() for t in b["transactions"][1:]]
    (batch, confirm), blocks = data["follow.gz"]
    h, next_h = batch["chainBlockHeader"], confirm["chainBlockHeader"]
    report, earlier = data["tail-result.json"], data["at-30689.gz"]
    old = parents[pin[0]]
    source, reserve = earlier["source"][0], earlier["reserve"]
    require(len(earlier["source"]) == 1 and source["gross"] == 964637
            and source["feePortion"] == source["gross"] // 10 == 96463
            and source["outputs"] == [source["gross"] - source["feePortion"]] == [868174]
            and reserve["available"] is True and reserve["sink"] == next_h["hash"]
            and reserve["virtualDaa"] == next_h["daaScore"] and len(reserve["reserveBalances"]) == 1
            and reserve["reserveBalances"][0]["blockHash"] == source["h"]
            and reserve["reserveBalances"][0]["known"] is True and reserve["reserveBalances"][0]["balanceSompi"] == 0,
            "earlier fee or known zero reserve")
    require(old["header"] == earlier["b"]["header"] and old["header"]["hash"] == report["earlier"]["h"] == pin[0]
            and earlier["child"]["hash"] == h["hash"] != pin[0] and old["header"]["daaScore"] == h["daaScore"] == 30689
            and old["transactions"][0]["outputs"] == report["earlier"]["outs"] == []
            and earlier["source"][0]["feePortion"] == report["earlier"]["origin"] == 96463, "earlier same-DAA block")
    require(earlier["accepted"] == [dict(acceptingBlockHash=b["chainBlockHeader"]["hash"],
                                        acceptedTransactionIds=list(map(txid, b["acceptedTransactions"])))
                                    for b in (data["later.gz"][-1], batch)], "same-DAA receipt mismatch")
    same_tx(old["transactions"][0], batch["acceptedTransactions"][0])
    txs = batch["acceptedTransactions"][1:]
    require(len(txs) == len(pending) == 2 and list(map(txid, pending)) == data["ledger.json"]["pending"]
            and len(confirm["acceptedTransactions"]) == 1, "pending set")
    records = []
    for t, original in zip(txs, pending, strict=True):
        same_tx(t, original)
        src = t["verboseData"]["blockHash"]
        require(src in parents and src != pin[0] and original in parents[src]["transactions"], "virtual source")
        records.append([txid(t), h["hash"], h["daaScore"], src])
    follow_sha = fingerprint(data["follow.gz"])
    require(records == data["final.json"]["accepted"] and next_h["hash"] == data["final.json"]["last"]
            and all(p["sha"] == follow_sha and p["n"] == 2 and p["unit"] == PEERS.get(key)
                    for key, p in data["follow.json"].items())
            and data["follow.json"].keys() == PEERS.keys(), "follow-up history")
    fees, _ = source_fees(txs, set())
    difference, workers = split(fees)
    coin = confirm["acceptedTransactions"][0]
    require(len(fees) == 1 and sum(fees.values()) == report["fee"] == 1470462
            and difference == report["difference"] == 147046 and len(coin["outputs"]) == 1
            and coin["verboseData"]["blockHash"] == report["accepting"] == h["hash"]
            and txid(coin) == blocks[0]["verboseData"]["transactionIds"][0]
            and next_h["hash"] == report["confirm"], "wrong tail fee or accepting block")
    out = coin["outputs"][0]
    require(out["value"] == report["coinbase"] == workers[records[0][-1]] == 1323416, "tail worker value")
    require(data["first-tail.json"].keys() == set("acd") and data["tail.json"].keys() == PEERS.keys(), "tail peers")
    before = data["first-tail.json"]["a"]["first"]
    initial = fleet(data, "first-tail", before, hosts="acd")
    after = data["tail.json"]["b"]["first"]
    seen = fleet(data, "tail", after)
    for name in ("first-tail.json", "tail.json"):
        balances = data[name]["a"]["u"]["reserveBalances"]
        require([r["blockHash"] for r in balances] == [pin[0], h["hash"], next_h["hash"]]
                and all(r["known"] is True and r["balanceSompi"] == 0 for r in balances), "tail reserve observations")
    # Neither read includes the intervening headers back to the confirmation.
    require(before[1] == after[1] and before[0] != after[0] and next_h["hash"] not in (before[0], after[0])
            and len(set(before[2])) == len(before[2]) == 3 and before[0] in before[2]
            and after[2] == [after[0]] and initial == seen, "changed tail observations")
    key = txid(coin) + ":0"
    require(after[1] == report["observe"] == 30691 and set(virtual) == {txid(t) + ":0" for t in txs}
            and seen == {**virtual, key: point(key, out["value"], next_h["daaScore"], out["scriptPublicKey"], True)},
            "virtual outputs changed or double counted")
    return dict(virtualAlreadyPresent=len(virtual), acceptingDaa=h["daaScore"], earlierBlock=pin[0],
                firstTailSink=before[0], tailSink=after[0], tailAncestryVerified=False,
                acceptingBlock=h["hash"], confirmingBlock=next_h["hash"], tailWorkerSompi=out["value"],
                tailDifferenceSompi=difference, earlierDifferenceSompi=report["earlier"]["origin"])


def reconcile(data):
    accepted, path, ordinary, used = history(data)
    fees = accounting(data, accepted, path, ordinary, used)
    balance, virtual = ledger(data, accepted, ordinary)
    return dict(**fees, **balance, **tail(data, virtual), restartVerified=False, reorgVerified=False,
                signaturesChecked=False, settlementVerified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(reconcile(load(parser.parse_args().root)), sort_keys=True))
