"""Cross-check archived V2, block and acceptance-read RPC fields at the inclusion32 cutoff."""
import argparse
import gzip
import json
from hashlib import sha256
from pathlib import Path

from testnet12_audit_fixtures import read_pinned, require
from testnet12_inclusion_observations import SHA256, reconcile

MANIFEST = "1dca3dd0c7a7d960dc979962717a7d9530797ca74d884ce48f3f3bdbde1bb8b2"
TAIL = "1df1f717cc745c1dd3bc4e2c527e59ac07ad87ef6dc16490a162055f3f065b41"


def load(root):
    raw = (root / "blocks.sha256").read_bytes()
    require(sha256(raw).hexdigest() == MANIFEST, "unexpected block manifest")
    hashes = {line.split()[1]: line.split()[0] for line in raw.decode().splitlines()}
    hashes["tail.gz"] = TAIL

    def read(name):
        data = (root / name).read_bytes()
        require(sha256(data).hexdigest() == hashes[name], "changed " + name)
        return json.loads(gzip.decompress(data) if name.endswith(".gz") else data)

    data = read_pinned(root / "verified.json", SHA256)
    blocks = {name[:-3]: read(name)["block"] for name in hashes if len(name) == 131 and name.endswith(".gz")}
    headers, tail = read("tail.gz")
    require([h["hash"] for h in headers] == [step["h"] for step in tail], "tail header mismatch")
    return data, blocks, read("v2.gz") + tail, read("points.json")


def check_coverage(accepted, reported):
    original_count = sum(pos <= 148 for pos, _ in accepted.values())
    require(original_count == reported == 181 and len(accepted) == 197, "acceptance coverage")
    return original_count


def check_views(peers, cutoff, expected):
    require(set(peers) == set("abcd") and cutoff["daa"] == 30624, "wrong peer set or cutoff")
    for peer in peers.values():
        view = peer["v"]
        require(view["available"] is True and peer["info"]["isSynced"] is True
                and peer["info"]["networkId"] == "testnet-12" and view["sink"] == peer["end"] == cutoff["h"]
                and view["virtualDaa"] == peer["info"]["virtualDaaScore"] == cutoff["daa"], "different peer view")
        require(view == peers["a"]["v"], "peer disagreement")
        # points.py records the address-index request after the successful
        # exact-outpoint query. Do not interpret a missing result as success.
        require(peer["info"]["hasUtxoIndex"] is True and peer.get("error") == "reply exceeds audit budget"
                and "idx" not in peer and "count" not in peer, "address-index audit outcome changed")
        points = {point["outpoint"]: point for point in view["outpoints"]}
        require(len(view["outpoints"]) == len(points) and points.keys() == expected.keys(), "incomplete points")
        for key, payment in expected.items():
            point = points[key]
            require(point["present"] is (payment is not None), "wrong outpoint presence")
            if payment:
                require(point["isCoinbase"] is True and payment == (
                    point["amount"], point["blockDaaScore"], point["scriptVersion"], point["scriptHex"]), "wrong payment")


def compare(data, blocks, chain, peers):
    baseline = reconcile(data)
    require(len(chain) == len({step["h"] for step in chain}) == 158, "chain coverage")
    accepted, spent = {}, {}
    for pos, step in enumerate(chain, 1):
        for tx in step["tx"]:
            require(tx["id"] not in accepted, "repeated V2 acceptance")
            accepted[tx["id"]] = pos, tx
            for _, _, previous, index, *_ in tx["ins"]:
                outpoint = f"{previous}:{index}"
                require(outpoint not in spent, "multiple spends")
                spent[outpoint] = pos, tx["id"]

    original_count = check_coverage(accepted, data["selectedIds"])

    for source, block in blocks.items():
        require(block["header"]["hash"] == block["verboseData"]["hash"] == source, "source mismatch")
        require(block["verboseData"]["transactionIds"] ==
                [tx["verboseData"]["transactionId"] for tx in block["transactions"]], "transaction order")
        require(all(tx["verboseData"]["blockHash"] == source for tx in block["transactions"]), "wrong transaction source")

    def coinbase(source, txid):
        tx = blocks[source]["transactions"][0]
        require(not tx["inputs"] and tx["subnetworkId"] == "01" + "00" * 19
                and tx["verboseData"]["transactionId"] == txid, "wrong coinbase")
        return outputs(tx)

    def outputs(tx):
        return [[out["value"], out["scriptPublicKey"]] for out in tx["outputs"]]

    for source, txid, _ in data["coinbases"]:
        coinbase(source, txid)
        require(blocks[source]["verboseData"]["blockKind"] == "REAL" and txid not in accepted, "candidate credited")

    expected = {}
    for row in data["overlap"]:
        chosen, txid = row["selectedSource"], row["selectedId"]
        pos, tx = accepted[txid]
        require(pos == row["acceptedAt"] and pos >= 2 and chain[pos - 2]["h"] == chosen == tx["src"],
                "selected parent mismatch")
        require(coinbase(row["source"], row["origin"]) == coinbase(chosen, txid) == row["outs"] == tx["outs"],
                "unequal payment")
        amount, script = row["outs"][0]
        require(txid + ":0" not in spent, "selected payment spent before cutoff")
        expected[txid + ":0"] = (amount, chain[pos - 1]["daa"], int(script[:4], 16), script[4:])
        expected[row["origin"] + ":0"] = None

    row = data["nonCoin"][0]
    txid = row["tx"]
    pos, tx = accepted[txid]
    require(pos == row["acceptedAt"] and tx["src"] == row["src"], "wrong V2 origin")

    def ordinary(source):
        matches = [t for t in blocks[source]["transactions"] if t["verboseData"]["transactionId"] == txid]
        require(len(matches) == 1 and matches[0]["verboseData"]["hash"] == row["hash"], "ordinary hash mismatch")
        return {k: v for k, v in matches[0].items() if k != "verboseData"}

    original = ordinary(row["src"])
    require(original == ordinary(row["source"]) and outputs(original) == tx["outs"]
            and original["subnetworkId"] == tx["sn"], "ordinary transaction data mismatch")
    require(len(original["inputs"]) == len(tx["ins"]) == 1, "ordinary input count")
    amount, _, previous, index, *_ = tx["ins"][0]
    input_key = f"{previous}:{index}"
    require(original["inputs"][0]["previousOutpoint"] == dict(transactionId=previous, index=index)
            and spent[input_key] == (pos, txid) and input_key == baseline["ordinary"]["spentInput"]
            and amount - sum(value for value, _ in tx["outs"]) == row["fee"], "ordinary input or fee")
    after, spender = spent[txid + ":0"]
    require(after > pos and spender == baseline["ordinary"]["outputSpentBy"], "wrong later spend")

    check_views(peers, chain[-1], expected)
    return dict(daa=chain[-1]["daa"], acceptedTransactions=len(accepted), selectedSteps=len(chain),
                originalAccepted=original_count, tailAccepted=len(accepted) - original_count,
                archivedNodes=len(peers), acceptedOutpoints=len(baseline["acceptedOutputs"]),
                amountSompi=baseline["amountSompi"], ordinaryFeeSompi=row["fee"], ordinaryAcceptances=1,
                addressIndexErrors={name: p.get("error") for name, p in peers.items()},
                maturityChecked=False, wireBytesReconstructed=False, freshRpc=False, qualification=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(compare(*load(parser.parse_args().root)), sort_keys=True))
