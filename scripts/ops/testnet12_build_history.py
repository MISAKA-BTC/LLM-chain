"""Replay the selected receipts and worker fees during the 26398fcac8 build.

Reads only captured RPC responses. The scope is the pinned heartbeat interval,
not the settlement or the validity of all transactions under consensus rules.
"""
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path
import sys

from testnet12_accrual43 import point, transaction
from testnet12_audit_fixtures import require
from testnet12_clock45 import root_after
from testnet12_epoch35_fees import source_fees, split
from testnet12_epoch38_branch import check_block


PINS = "7fa4ede54433dbca2710260fe062874dcf8eb6cf93f450c54575a4732dad8de5"
HISTORY = "790f08f81f96e273e6f25761631aef86e7fe2522d5f0aa68401d1928f993990a"
HEADER_FIELDS = {"acceptedIdMerkleRoot", "bits", "blueScore", "blueWork", "daaScore", "hash",
                 "hashMerkleRoot", "nonce", "pruningPoint", "timestamp", "utxoCommitment", "version"}


def fingerprint(obj):
    return sha256(json.dumps(obj, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def checkpoint(b):
    h, v = b["header"], b["verboseData"]
    return dict(block=h["hash"], parent=v["selectedParentHash"], daa=h["daaScore"], blue=h["blueScore"],
                palwCommitment=h["palwStateRoot"], utxoCommitment=h["utxoCommitment"])


def verify(pins, data, extra, full):
    blocks, receipts = data["blocks"], data["receipts"]
    path = [checkpoint(b) for b in blocks]
    keys = [x["block"] for x in path]
    require(len(keys) == 20 and len(set(keys)) == len(keys) and len(receipts) == len(keys)-1, "wrong path")
    require(pins[0] == path[0] and pins[-1] == path[-1], "wrong endpoints")
    positions = [path.index(p) for p in pins]
    require(positions == sorted(positions), "out of order")
    added = full["addedChainBlockHashes"][:len(receipts)]
    accepted = full["chainBlockAcceptedTransactions"][:len(receipts)]
    require(full["removedChainBlockHashes"] == [] and added == keys[1:] and len(accepted) == len(receipts), "wrong V2 page")
    require(not set(extra).intersection(keys), "selected merge overlap")
    check_block(blocks[0], keys[0], True)
    for key, member in extra.items():
        check_block(member, key, False)
    seen, spent, touched, outputs = set(), set(), set(), {}
    workers, awards, intervals = [], [], []
    links = 0
    for i, (row, entry) in enumerate(zip(receipts, accepted, strict=True), 1):
        b, prev, cp = blocks[i], blocks[i-1], path[i]
        h, v = b["header"], b["verboseData"]
        cb = check_block(b, keys[i], True)
        require(cp["parent"] == keys[i-1] and cp["blue"] > path[i-1]["blue"]
                and cp["daa"] >= path[i-1]["daa"], "broken selected edge")
        intervals.append(h["timestamp"] - prev["header"]["timestamp"])
        h2 = dict(entry["chainBlockHeader"])
        runs = h2.pop("parentsByLevel")
        require(h2.keys() == HEADER_FIELDS and all(type(n) is int and 0 < n <= len(h["parentsByLevel"]) for n, _ in runs)
                and [parents for n, parents in runs for _ in range(n)] == h["parentsByLevel"]
                and all(h[k] == val for k, val in h2.items()) and h2["hash"] == keys[i], "wrong V2 header")
        txs = entry["acceptedTransactions"]
        ids = [t["verboseData"]["transactionId"] for t in txs]
        require(row["acceptingBlockHash"] == keys[i] and row["acceptedTransactionIds"] == ids and ids
                and txs[0] == prev["transactions"][0] and not seen.intersection(ids)
                and len(set(ids)) == len(ids), "wrong receipt")
        seen.update(ids)
        require(root_after(prev["header"]["acceptedIdMerkleRoot"], ids) == h["acceptedIdMerkleRoot"], "receipt root")
        blue = v["mergeSetBluesHashes"]
        require(blue[0] == cp["parent"] and not v["mergeSetRedsHashes"]
                and v["palwMergeView"] == dict(genuineRedBlocks=[], roundBlocks=[])
                and len(set(blue)) == len(blue) and not touched.intersection(blue[1:]), "wrong merge")
        touched.update(blue[1:])
        sources = {cp["parent"]: prev, **{k: extra[k] for k in blue[1:]}}
        fees, members = source_fees(txs[1:], spent)
        require(fees.keys() <= sources.keys(), "unrelated source")
        for t in txs[1:]:
            rec = transaction(t, cp["daa"])
            require(t["subnetworkId"] == "4b" + "00"*19 and rec["fee"] > 0, "wrong lifecycle transaction")
            if rec["prev"] in outputs:
                require(outputs[rec["prev"]] == (rec["amount"], rec["script"], cp["daa"]-rec["age"]), "wrong linked input")
                links += 1
            outputs[t["verboseData"]["transactionId"]+":0"] = (rec["out"], rec["script"], cp["daa"])
        reserve, shares = split(fees)
        expected = []
        for key, src in sources.items():
            source_ids = src["verboseData"]["transactionIds"][1:]
            require(source_ids == members.get(key, []), "source membership")
            original = [dict(t, inputs=[dict(inp, verboseData=None) for inp in t["inputs"]])
                        for t in txs[1:] if t["verboseData"]["blockHash"] == key]
            require(original == src["transactions"][1:], "source transaction")
            if key in shares:
                payload = bytes.fromhex(src["transactions"][0]["payload"])
                require(payload[16:19] == bytes([0, 0, 69]) and len(payload) >= 88, "payee")
                expected.append((shares[key], "0000"+payload[19:88].hex()))
        require([(o["value"], o["scriptPublicKey"]) for o in cb["outputs"]] == expected, "worker outputs")
        if expected:
            require(i+1 < len(path), "unconfirmed coinbase")
            awards.append(dict(block=keys[i], daa=cp["daa"], gross=sum(fees.values()), validatorShare=reserve,
                               worker=sum(shares.values()), sources=len(shares)))
            for j, (amount, script) in enumerate(expected):
                workers.append(point(cb["verboseData"]["transactionId"]+":"+str(j), amount, path[i+1]["daa"], script, True))
    require(touched == extra.keys() and len(touched) == 16, "wrong merge coverage")
    return dict(blocks=len(keys), mergeBlocks=len(extra), receipts=len(receipts), acceptedIds=len(seen),
                lifecycle=len(spent), linkedInputs=links, intervalsMs=intervals, awards=awards,
                kinds=dict(Counter(b["verboseData"]["blockKind"] for b in blocks))), workers


def read(folder, peers, reward_file):
    def load(name):
        return json.loads((folder/name).read_bytes())
    raw = (folder/"pins.json").read_bytes()
    require(sha256(raw).hexdigest() == PINS, "wrong observations")
    pins = json.loads(raw)
    expected = None
    identities, units = [], []
    for i in peers:
        data, extra, full = (load(f"{name}{i}.json") for name in ("peer", "merge", "full"))
        result, workers = verify(pins, data, extra, full)
        digest = fingerprint([data["blocks"], data["receipts"], extra, full["chainBlockAcceptedTransactions"][:result["receipts"]]])
        require(expected is None or expected == digest, "inconsistent peer history")
        expected = digest
        identities.append(data["identity"])
        units.append(data["unit"])
    require(len(set(units)) == len({v["peer"] for v in identities}) == len(peers) in (3, 4)
            and len({(v["genesis"], v["params"], v["schedule"]) for v in identities}) == 1, "wrong peers")
    require(expected == HISTORY, "history differs from the three-node capture")
    rows = load(reward_file)
    require([r["peer"] for r in rows] == identities, "wrong reward peers")
    for row in rows:
        r = row["read"]
        require(row["point"] == rows[0]["point"] and r == rows[0]["read"] and r["available"] is True
                and r["sink"] == row["point"]["block"] and row["point"]["daa"] >= pins[-1]["daa"]
                and r["outpoints"] == workers and r["reserveBalances"] ==
                [dict(known=True, blockHash=x["block"], balanceSompi=0) for x in result["awards"]], "wrong reward view")
    return dict(result, units=units, first=pins[0], last=pins[-1], observations=len(pins), historySha256=expected,
                rewardSelectedDaa=rows[0]["point"]["daa"], rewardVirtualDaa=rows[0]["read"]["virtualDaa"], rewardOutputs=len(workers), rewardSha256=fingerprint(workers),
                totalsSompi={k: sum(x[k] for x in result["awards"]) for k in ("gross", "worker", "validatorShare")},
                settlementVerified=False)


if __name__ == "__main__":
    print(json.dumps(read(Path(sys.argv[1]), list(map(int, sys.argv[3:])), sys.argv[2]), indent=2))
