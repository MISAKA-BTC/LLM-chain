"""Offline accrual43 replay. Supply the parent of accrual43.

The schedule estimates fee portions. The observations end before the decisions
and do not establish allocation, settlement, a reorg or durable recovery.
"""
import argparse
import gzip
from hashlib import sha256
import json
from pathlib import Path

from testnet12_audit_fixtures import require
from testnet12_deferred39 import crosses, decision
from testnet12_epoch35_fees import COINBASE, digest as fingerprint, source_fees, split
from testnet12_epoch38_branch import check_block
from testnet12_resume_observations import PEERS, digest

MANIFEST = "e51764a1c7731f52e9d382eb0fe72c736dbfcf1c8fd0bbc209586c120caa134d"


def load(root):
    folder = root / "accrual43"
    raw = (folder / "inputs.sha256").read_bytes()
    require(sha256(raw).hexdigest() == MANIFEST, "changed accrual manifest")
    data = {}
    for line in raw.decode().splitlines():
        checksum, name = line.split()
        require(name not in data and Path(name).name == name, "invalid fixture name")
        body = (folder / name).read_bytes()
        require(sha256(body).hexdigest() == checksum, "changed " + name)
        data[name] = json.loads(gzip.decompress(body) if name.endswith(".gz") else body)
    require(len(data) == 15, "incomplete observations")
    return data


def history(data):
    plan, checked = data["plan.json"], data["checked.json"]
    for name in ("series.gz", "extended.gz"):
        page = data[name]
        keys = page["addedChainBlockHashes"]
        require(not page["removedChainBlockHashes"] and len(set(keys)) == len(keys)
                and keys == [b["chainBlockHeader"]["hash"] for b in page["chainBlockAcceptedTransactions"]],
                "wrong selected path")
    initial, full = (data[k]["chainBlockAcceptedTransactions"] for k in ("series.gz", "extended.gz"))
    require(plan["count"] == 24 and len(initial) == 25 and len(full) == checked["n"] == 26
            and initial[1:] == full[:24] and plan["last"] == initial[-2]["chainBlockHeader"]["hash"]
            and full[-1]["chainBlockHeader"]["hash"] == checked["tip"]
            and full[-1]["chainBlockHeader"]["acceptedIdMerkleRoot"] == checked["root"], "wrong history overlap")
    parent = plan["start"]
    ids = set()
    for entry in [initial[0], *full]:
        h, txs = entry["chainBlockHeader"], entry["acceptedTransactions"]
        require(parent in h["parentsByLevel"][0][1] and txs[0]["verboseData"]["blockHash"] == parent
                and txs[0]["subnetworkId"] == COINBASE and not txs[0]["inputs"], "wrong accepted parent coinbase")
        for tx in txs:
            txid = tx["verboseData"]["transactionId"]
            require(digest(txid) and txid not in ids, "duplicate receipt")
            ids.add(txid)
        parent = h["hash"]
    return full


def point(key, value, daa=0, script="", coinbase=False):
    return dict(outpoint=key, present=value > 0, amount=value, blockDaaScore=daa, scriptVersion=0,
                scriptHex=script[4:], isCoinbase=coinbase)


def transaction(tx, daa):
    require(len(tx["inputs"]) == len(tx["outputs"]) == 1, "wrong transaction shape")
    inp, out = tx["inputs"][0], tx["outputs"][0]
    prev, entry = inp["previousOutpoint"], inp["verboseData"]["utxoEntry"]
    require(prev["index"] == 0 and entry["isCoinbase"] is False and entry["scriptPublicKey"] == out["scriptPublicKey"]
            and out["scriptPublicKey"].startswith("0000") and daa > entry["blockDaaScore"], "wrong predecessor")
    return dict(prev=prev["transactionId"] + ":0", amount=entry["amount"], out=out["value"],
                script=out["scriptPublicKey"], daa=daa, age=daa - entry["blockDaaScore"],
                fee=entry["amount"] - out["value"], src=tx["verboseData"]["blockHash"])


def collect(data, full):
    spent, reg, workers, sources, tasks = set(), {}, [], [], []
    for i, entry in enumerate(full):
        txs = entry["acceptedTransactions"][1:]
        if not txs:
            continue
        h = entry["chainBlockHeader"]
        groups, members = source_fees(txs, spent)
        require(len(groups) == 1 and i+1 < len(full), "missing source or registration child")
        source, = groups
        block = data["combined.gz" if len(txs) == 2 else source + ".gz"]
        coin = check_block(block, source, False)
        require(source in h["parentsByLevel"][0][1] and source not in sources
                and block["verboseData"]["transactionIds"][1:] == members[source], "wrong source membership")
        sources.append(source)
        for tx, raw in zip(txs, block["transactions"][1:], strict=True):
            row = transaction(tx, h["daaScore"])
            require(dict(tx, inputs=[dict(tx["inputs"][0], verboseData=None)]) == raw, "changed source transaction")
            reg[tx["verboseData"]["transactionId"] + ":0"] = row
        portion, shares = split(groups)
        amount = shares[source]
        child = full[i+1]
        cb = child["acceptedTransactions"][0]
        payload = bytes.fromhex(coin["payload"])
        require(payload[16:19] == bytes([0, 0, 69]) and len(cb["outputs"]) == 1
                and cb["outputs"][0]["scriptPublicKey"] == "0000" + payload[19:88].hex()
                and cb["outputs"][0]["value"] == amount, "wrong Worker amount or destination")
        txid = cb["verboseData"]["transactionId"]
        workers.append(point(txid + ":0", amount, child["chainBlockHeader"]["daaScore"],
                             cb["outputs"][0]["scriptPublicKey"], True))
        tasks.append(dict(h=h["hash"], daa=h["daaScore"], feePortion=portion,
                          gross=groups[source], outputs=[amount], cb=txid))
    require(len(reg) == 6 and len(sources) == 5 and reg == data["checked.json"]["reg"], "wrong transaction records")
    return reg, workers, sources, tasks


def lineage(reg, report):
    rows, links, outputs = [], [], []
    keys = list(reg)
    for first, last in zip(keys[:3], keys[3:], strict=True):
        a, b = reg[first], reg[last]
        require(b["prev"] == first and a["out"] == b["amount"] and a["script"] == b["script"]
                and a["daa"] + b["age"] == b["daa"], "broken transaction lineage")
        rows.append([first, last, a["amount"], a["fee"], b["fee"], b["out"], b["age"]])
        links.append([first, last, b["daa"]])
        outputs.append(point(last, b["out"], b["daa"], b["script"]))
    require(rows == report["rows"], "wrong six-transaction accounting")
    return links, [point(key, 0) for key in keys[:3]] + outputs


def schedule(data, full, tasks, workers, reg):
    plan, extra = data["plan.json"]["tasks"], data["supplement.json"]
    require(set(plan) == {"31263", "31265", "31267"} and extra["tasks"].keys() == {"31267"}
            and plan["31267"] == tasks[3:4] and extra["tasks"]["31267"] == tasks[3:], "wrong replacement rows")
    # Replace the existing decision bucket, never append its duplicated first item.
    merged = {**plan, **extra["tasks"]}
    require(all(rows == [t for t in tasks if decision(t["daa"]) == int(key)] for key, rows in merged.items())
            and sum(map(len, merged.values())) == len(tasks), "incorrect decision grouping")
    target = tasks[-1]
    fees = [r["fee"] for r in reg.values() if r["src"] == data["combined.gz"]["header"]["hash"]]
    separate = sum(f // 10 for f in fees)
    total = sum(row["feePortion"] for row in merged["31267"])
    require(fees == extra["fees"] == [832125, 729237] and sum(fees) == target["gross"] == 1561362
            and target["feePortion"] == separate + 1 == 156136 and target["outputs"] == [1405226]
            and target["daa"] == 30663 and workers[-1]["blockDaaScore"] == extra["cbDAA"] == 30664
            and total == extra["portion"] == 240433, "wrong combined rounding or decision amount")
    # A different block first crossed 30663. Its empty coinbase does not settle this new obligation.
    past = extra["past"]
    require(past["h"] == full[-3]["chainBlockHeader"]["hash"] != target["h"] and past["t"] == 30663
            and crosses(full[-4]["chainBlockHeader"]["daaScore"], full[-3]["chainBlockHeader"]["daaScore"], past["t"])
            and past["outs"] == full[-2]["acceptedTransactions"][0]["outputs"] == [], "wrong prior crossing")
    return separate, total


def check_peers(data, full, tasks, workers, sources, links, outputs):
    def block_digest(block):
        return fingerprint([block["header"], block["transactions"]])

    def view(row, tip, daa, points, reserves):
        u = row["u"]
        require(row["first"] == row["last"] and u["available"] is True and u["sink"] == tip
                and u["virtualDaa"] == daa, "mixed read point")
        require(u["outpoints"] == points and u["reserveBalances"] ==
                [dict(balanceSompi=0, blockHash=t["h"], known=True) for t in reserves], "wrong observed output or reserve")

    initial = full[-3]["chainBlockHeader"]["hash"]
    tip = full[-1]["chainBlockHeader"]["hash"]
    fleet, early, extended, combined = (data[k + ".json"] for k in ("fleet", "lineage", "extended", "combined"))
    require(all(f.keys() == PEERS.keys() for f in (fleet, early, extended, combined)), "missing peer")
    control = data["test.gz"]
    require(control["sample"]["sink"] == control["replay"]["tip"] == initial
            and control["sample"]["read"] == fleet["a"]["u"], "wrong original sample")
    source_hashes = [block_digest(data[s + ".gz"]) for s in sources[:-1]]
    receipts = [fingerprint(r) for r in full[:24]]
    extended_hash = fingerprint(data["extended.gz"])
    combined_hash = block_digest(data["combined.gz"])
    moving = 0
    for key, unit in PEERS.items():
        a, b, c, d = (f[key] for f in (fleet, early, extended, combined))
        require(a["unit"] == b["unit"] == c["unit"] == d["unit"] == unit and
                a["first"][:2] == [initial, 30663] and c["first"] == d["first"] == tip, "wrong peer or tip")
        view(a, initial, 30663, workers[:-1], tasks[:-1])
        # Only compare the historical prefix here. Three reads straddled a sink change.
        require(b["first"] == initial and b["full"] == source_hashes and b["hashes"] == receipts
                and b["removed"] == [], "different original source or receipt")
        moving += b["first"] != b["last"]
        view(c, tip, 30664, outputs, [])
        view(d, tip, 30664, workers[-1:], tasks[-1:])
        require(c["sha"] == extended_hash and c["links"] == links and d["hash"] == combined_hash,
                "wrong extended history or combined block")
    require(moving == 3, "changed initial read stability")
    return moving


def reconcile(data):
    full = history(data)
    reg, workers, sources, tasks = collect(data, full)
    links, outputs = lineage(reg, data["checked.json"])
    separate, total = schedule(data, full, tasks, workers, reg)
    moving = check_peers(data, full, tasks, workers, sources, links, outputs)
    last = tasks[-1]
    return dict(peers=4, initialLineageReadsWithChangedSink=moving, ordinaryTransactions=len(reg),
                lineages=len(links), sourceBlocks=len(sources), combinedSource=sources[-1],
                acceptedBlock=last["h"], acceptedDaa=last["daa"], registeredBlock=data["checked.json"]["tip"],
                registeredDaa=workers[-1]["blockDaaScore"], workerOutpoint=workers[-1]["outpoint"],
                fees=data["supplement.json"]["fees"], grossSompi=last["gross"], workerSompi=workers[-1]["amount"],
                perTransactionFloorSompi=separate, sourceFloorSompi=last["feePortion"],
                decisionDaa=decision(last["daa"]), replacementPortions=[t["feePortion"] for t in tasks[-2:]],
                scheduledSompi=total, decisionObserved=False, settlementVerified=False, reorgUndoRedoVerified=False,
                ibdVerified=False, restartVerified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(reconcile(load(parser.parse_args().root)), sort_keys=True))
