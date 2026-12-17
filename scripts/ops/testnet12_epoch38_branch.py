"""Offline epoch38 sibling and registration cross-check. Pass evidence parent E.

The four u responses are batches at one sink. The V2 window ends at registration.
Neither source observes a subsequent restart or branch restoration.
"""
import argparse
import gzip
from hashlib import sha256
import json
from pathlib import Path

import testnet12_epoch38 as accounting
from testnet12_audit_fixtures import require
from testnet12_epoch35_fees import COINBASE, digest as view_digest, source_fees, split
from testnet12_resume_observations import PEERS, digest

MANIFEST = "d7882bdb722367823ca89d4f1d70ef6f8aa3870bf089e6763b14a999b02bea75"
WINDOW = "5b95c4962aa1fe3de5d6df1b46131c0a8a3b3dcf683057d4f047abd5a7382c58"


def load(root):
    def read(path, pin):
        raw = path.read_bytes()
        require(sha256(raw).hexdigest() == pin, "changed " + path.name)
        return raw

    folder = root / "epoch38"
    manifest = read(folder / "blocks.sha256", MANIFEST)
    data = {}
    for line in manifest.decode().splitlines():
        pin, name = line.split()
        require(Path(name).name == name and name not in data, "bad fixture name")
        raw = read(folder / name, pin)
        data[name] = json.loads(gzip.decompress(raw) if name.endswith(".gz") else raw)
    window = json.loads(gzip.decompress(read(root / "epoch36/at50-v2.gz", WINDOW)))
    return accounting.load(root), data, window


def check_block(block, key, selected):
    h, v, txs = block["header"], block["verboseData"], block["transactions"]
    require(digest(key) and key == h["hash"] == v["hash"] and v["isChainBlock"] is selected
            and v["isHeaderOnly"] is False and v["selectedParentHash"] in h["parentsByLevel"][0],
            "wrong block identity or selection")
    ids = [t["verboseData"]["transactionId"] for t in txs]
    require(txs and ids == v["transactionIds"] and len(ids) == len(set(ids)) and all(map(digest, ids))
            and all(t["verboseData"]["blockHash"] == key for t in txs)
            and txs[0]["subnetworkId"] == COINBASE and txs[0]["inputs"] == [], "wrong block transactions")
    return txs[0]


def mature_scripts(data, origins):
    fleet = data["blocks.json"]
    blocks = fleet["a"]["blocks"]
    require(fleet.keys() == PEERS.keys() and len(blocks) == 5 and all(p["blocks"] == blocks for p in fleet.values()),
            "different maturity blocks")
    path = [b["header"]["hash"] for b in blocks]
    require(len(set(path)) == 5 and all(b["verboseData"]["selectedParentHash"] == prev
            for b, prev in zip(blocks[1:], path)), "disconnected maturity history")
    txs = [check_block(b, key, True) for b, key in zip(blocks, path)]
    scripts = []
    receipts = data["inclusions.json"]
    require(len(receipts) == 2 and receipts[0][-1] == receipts[1][0], "bad maturity overlap")
    for idx, origin, page in zip((1, 3), origins, receipts):
        tx = txs[idx]
        require(path[idx:idx+2] == [origin["origin"], origin["registration"]]
                and [b["header"]["daaScore"] for b in blocks[idx:idx+2]] == [origin["originDaa"], origin["registered"]]
                and [r["acceptingBlockHash"] for r in page] == path[idx-1:idx+2]
                and page[-1]["acceptedTransactionIds"] == [origin["id"]] == [tx["verboseData"]["transactionId"]]
                and len(tx["outputs"]) == 1 and tx["outputs"][0]["value"] == origin["amount"], "wrong maturity registration")
        scripts.append(tx["outputs"][0]["scriptPublicKey"])
    require(len(set(scripts)) == 2, "maturity destinations conflated")
    return scripts


def accepted(window, blocks, fee):
    path, batch = window["addedChainBlockHashes"], window["chainBlockAcceptedTransactions"]
    parent, selected, child = fee["parent"], fee["selected"], fee["registered"]
    source = fee["source"]["blockHash"]
    require(not window["removedChainBlockHashes"] and len(path) == len(set(path)) == 50
            and [b["chainBlockHeader"]["hash"] for b in batch] == path and path[-3:] == [parent, selected, child]
            and set(path).intersection(fee["ids"]) == {selected}, "wrong selected path")
    for entry, key in zip(batch[-3:], path[-3:]):
        raw = blocks[key]["header"]
        # These three headers each have a single level, encoded as one V2 run.
        fields = ("hash", "version", "acceptedIdMerkleRoot", "bits", "blueScore", "blueWork", "daaScore",
                  "hashMerkleRoot", "nonce", "pruningPoint", "timestamp", "utxoCommitment")
        expected = {field: raw[field] for field in fields}
        expected["parentsByLevel"] = [[1, raw["parentsByLevel"][0]]]
        require(len(raw["parentsByLevel"]) == 1 and entry["chainBlockHeader"] == expected, "different V2 header")
    ids = [tx["verboseData"]["transactionId"] for entry in batch for tx in entry["acceptedTransactions"]]
    require(len(ids) == len(set(ids)) == 60 and set(ids).intersection(fee["ids"].values()) == {fee["ids"][selected]},
            "duplicate or wrong sibling acceptance")
    selected_txs, registered = [entry["acceptedTransactions"] for entry in batch[-2:]]
    require(len(selected_txs) == 2 and selected_txs[0] == blocks[parent]["transactions"][0]
            and registered == [blocks[selected]["transactions"][0]], "wrong accepted coinbase or registration")
    ordinary = selected_txs[1]
    # Only the V2 view populates the previous output. Compare all other fields.
    raw = blocks[source]["transactions"]
    require(len(raw) == 2 and len(ordinary["inputs"]) == 1 and ordinary["verboseData"] == fee["source"]
            and dict(ordinary, inputs=[dict(ordinary["inputs"][0], verboseData=None)]) == raw[1],
            "ordinary source mismatch")
    groups, members = source_fees([ordinary], set())
    require(groups == {source: fee["fee"]} and members == {source: [fee["source"]["transactionId"]]}
            and split(groups) == (fee["remainder"], {source: fee["amount"]}), "source fee mismatch")
    return registered[0]["verboseData"]["transactionId"], ordinary


def peer_batches(fleet, blocks, fee, script, points):
    child, selected = fee["registered"], fee["selected"]
    daa = blocks[child]["header"]["daaScore"]
    require(fleet.keys() == PEERS.keys(), "missing peer")
    stamp = fleet["a"]["f"]
    require(stamp[:2] == [child, daa] and len(stamp[2]) == len(set(stamp[2])) == 4
            and set(stamp[2]).intersection(points) == points.keys() - {selected} and child in stamp[2],
            "wrong virtual parents")
    for view in fleet.values():
        u = view["u"]
        require(view["f"] == stamp == view["g"] and u["available"] is True and [u["sink"], u["virtualDaa"]] == stamp[:2]
                and view["blocks"].keys() == points.keys(), "mixed or unavailable peer view")
        rows = {row["outpoint"]: row for row in u["outpoints"]}
        require(len(u["outpoints"]) == 3 and rows.keys() == set(points.values()), "missing or duplicate outpoint")
        for key, point in points.items():
            block = blocks[key]
            fingerprint, chosen = view["blocks"][key]
            require(fingerprint == view_digest([block["header"], block["transactions"]]) and chosen is (key == selected),
                    "peer block digest or selection mismatch")
            row = rows[point]
            require(row["present"] is chosen and row["isCoinbase"] is chosen and row["scriptVersion"] == 0
                    and row["amount"] == (fee["amount"] if chosen else 0)
                    and row["blockDaaScore"] == (daa if chosen else 0)
                    and row["scriptHex"] == (script[4:] if chosen else ""), "wrong sibling UTXO")
    return daa


def reconcile(reports, data, window):
    projection = accounting.reconcile(*reports)
    report, origins, fee = reports
    payee, payer = mature_scripts(data, origins)
    source = fee["source"]["blockHash"]
    parent, selected, child = fee["parent"], fee["selected"], fee["registered"]
    keys = {source, parent, child, *fee["ids"]}
    blocks = {k: data["tip-" + k + ".gz"] for k in keys}
    require(len(keys) == 6 and len(data) == 9, "unexpected block set")
    coinbases = {k: check_block(b, k, k in {parent, selected, child}) for k, b in blocks.items()}
    require(blocks[parent]["verboseData"]["selectedParentHash"] == report["rows"][3]["tip"]
            and blocks[child]["verboseData"]["selectedParentHash"] == selected
            and blocks[child]["header"]["daaScore"] == 30650, "wrong registration edge")
    # The fee-paying source names its worker script after blue score, subsidy and version.
    payload = bytes.fromhex(coinbases[source]["payload"])
    require(digest(payee, 142) and payee.startswith("0000") and payload[16:18] == bytes(2)
            and payload[18] == 69 and payload[19:88].hex() == payee[4:], "wrong source payee")
    points = {}
    for key, txid in fee["ids"].items():
        b, tx = blocks[key], coinbases[key]
        require(b["header"]["daaScore"] == 30649 and b["verboseData"]["selectedParentHash"] == parent
                and source in b["header"]["parentsByLevel"][0] and tx["verboseData"]["transactionId"] == txid
                and len(tx["outputs"]) == 1 and tx["outputs"][0]["scriptPublicKey"] == payee
                and tx["outputs"][0]["value"] == fee["amount"], "wrong sibling parent or payment")
        points[key] = txid + ":0"
    registered, tx = accepted(window, blocks, fee)
    require(tx["inputs"][0]["verboseData"]["utxoEntry"]["scriptPublicKey"] == payer
            and len(tx["outputs"]) == 1 and tx["outputs"][0]["scriptPublicKey"] == payer, "wrong fee payer")
    daa = peer_batches(data["digest.json"], blocks, fee, payee, points)
    require(registered == projection["selectedTransactionId"] and projection["selectedStasisCredits"] == 1
            and projection["selectedStasisSompi"] == fee["amount"], "projection mismatch")
    return dict(siblingOutpoints=points, selectedOutpoint=points[selected], registrationBlock=child,
                registrationDaa=daa, registeredSompi=fee["amount"], distinctMaturityScripts=2,
                peerBatches=4, presentPerBatch=1, acceptedOnceInWindow=True, windowEndsAtRegistration=True,
                individualReadsVerified=False, headerAndTxIdsRecomputed=False, sdkExecuted=False,
                restartVerified=False, reorgRestoreVerified=False, noRecreditAfterRestoreVerified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(reconcile(*load(parser.parse_args().root)), sort_keys=True))
