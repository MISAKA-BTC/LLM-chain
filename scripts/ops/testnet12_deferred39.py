"""Offline public fee observations. Supply E containing deferred39 and epoch35/36/38.

The residual is arithmetic, not a quality-pool balance. Neither a known zero
reserve nor an empty coinbase identifies the disposition of a particular fee.
"""
import argparse
import gzip
from hashlib import sha256
import json
from pathlib import Path

from testnet12_audit_fixtures import require
from testnet12_epoch35_fees import COINBASE, digest as page_digest, reader, source_fees, split
import testnet12_epoch38_branch as branch
from testnet12_resume_observations import PEERS, digest

PINS = {
    "inputs.sha256": "08e9e75e030f7179fd48a43971f526e113c31dcffeb6a2dccce77be3d2ead514",
    "extra.sha256": "f500276d16e44f3321077165cce592bfddf4f9bfa0c50627de4ad72bfd054d27",
}
SELECTED = [30047, 30645, 30646, 30647, 30649, 30650]


def load(root):
    folder = root / "deferred39"
    data = {}
    for name, pin in PINS.items():
        manifest = (folder / name).read_bytes()
        require(sha256(manifest).hexdigest() == pin, "wrong manifest")
        for line in manifest.decode().splitlines():
            checksum, filename = line.split()
            require(Path(filename).name == filename and filename not in data, "invalid fixture")
            raw = (folder / filename).read_bytes()
            require(sha256(raw).hexdigest() == checksum, "changed " + filename)
            if filename != "source.txt":
                data[filename] = json.loads(gzip.decompress(raw) if filename.endswith(".gz") else raw)
    data["early"] = reader(root / "epoch35")("v2-01.gz")["result"]
    reports, blocks, window = branch.load(root)
    data["late"] = window
    data["siblings"] = [blocks["tip-" + key + ".gz"] for key in reports[2]["ids"]]
    return data


def decision(daa):
    # Recorded T12 profile: two-block epochs, uniqueness window 600, reorg horizon 3.
    return (daa // 2 + 1) * 2 + 600 + 3


def crosses(previous, current, target):
    return previous < target <= current


def history(data):
    path, pages, plan = data["path.gz"], data["pages.json"], data["plan.json"]
    keys = [row["acceptingBlockHash"] for row in path]
    ids = [tx for row in path for tx in row["acceptedTransactionIds"]]
    require(pages.keys() == PEERS.keys() and len(set(keys)) == len(path) == 1461 == plan["count"] - 1
            and len(set(ids)) == len(ids) == 1800 and keys[-1] == plan["last"], "wrong history cut")
    fingerprint = page_digest(path)
    for peer in pages.values():
        p = peer["pages"]
        require(peer["sha"] == fingerprint and peer["n"] == len(path) and peer["ids"] == len(ids)
                and p == [[plan["start"], 697, keys[696]], [keys[696], 703, keys[1399]],
                          [keys[1399], 64, data["at-30651.gz"]["tip"]]], "wrong history page")
    v2 = {}
    for name in ("early", "late"):
        page = data[name]
        batch = page["chainBlockAcceptedTransactions"]
        blocks = [entry["chainBlockHeader"]["hash"] for entry in batch]
        start = keys.index(blocks[0])
        require(page["removedChainBlockHashes"] == [] and page["addedChainBlockHashes"] == blocks
                and blocks == keys[start:start + len(batch)], "wrong V2 selection")
        for offset, entry in enumerate(batch, start):
            txs = entry["acceptedTransactions"]
            require([tx["verboseData"]["transactionId"] for tx in txs] == path[offset]["acceptedTransactionIds"],
                    "V2 receipt mismatch")
            v2[keys[offset]] = entry
    return keys, v2


def final_source(data, v2, worker):
    # The last ordinary pair is beyond the V2 cut. Its inputs spend two earlier
    # V2 outputs. The three siblings carry distinct coinbases; only one carries both spends.
    receipt = data["path.gz"][-1]["acceptedTransactionIds"][1:]
    matches = [b for b in data["siblings"] if b["verboseData"]["transactionIds"][1:] == receipt]
    require(len(receipt) == 2 and len(matches) == 1, "missing last fee source")
    block = matches[0]
    before = data["at-30651.gz"]["before"]
    require(before["hash"] == data["path.gz"][-1]["acceptingBlockHash"]
            and block["header"]["hash"] in before["parentsByLevel"][0], "last source is not a parent")
    coinbase = branch.check_block(block, block["header"]["hash"], False)
    payload = bytes.fromhex(coinbase["payload"])
    require(payload[16:19] == bytes([0, 0, 69]) and payload[19:88].hex() == worker["scriptHex"],
            "wrong final worker destination")
    outputs = {(tx["verboseData"]["transactionId"], i): out for entry in v2.values()
               for tx in entry["acceptedTransactions"][1:] for i, out in enumerate(tx["outputs"])}
    result = []
    for tx in block["transactions"][1:]:
        require(len(tx["inputs"]) == 1, "unexpected spend shape")
        inp = tx["inputs"][0]
        point = inp["previousOutpoint"]
        prior = outputs.get((point["transactionId"], point["index"]))
        require(prior is not None and inp["verboseData"] is None, "missing previous output")
        result.append(dict(tx, inputs=[dict(inp, verboseData={"utxoEntry": {"amount": prior["value"]}})]))
    return result


def check_crossings(data, keys, v2):
    tasks = data["plan.json"]["tasks"]
    historical = data["historical.json"][-1]
    h = historical["at"]
    i = keys.index(h)
    require(historical["t"] == 30643 and historical["child"] == keys[i+1] and historical["paid"] == []
            and historical["prev"] == v2[keys[i-1]]["chainBlockHeader"]["daaScore"]
            and historical["daa"] == v2[h]["chainBlockHeader"]["daaScore"]
            and crosses(historical["prev"], historical["daa"], 30643)
            and v2[keys[i+1]]["chainBlockHeader"]["daaScore"] == 30643, "wrong first historical crossing")
    cb = v2[keys[i+1]]["acceptedTransactions"][0]
    require(cb["verboseData"]["blockHash"] == h and cb["subnetworkId"] == COINBASE and cb["outputs"] == [],
            "historical coinbase mismatch")
    observed = {30643: h}
    for t in (30651, 30653):
        sample = data[f"at-{t}.gz"]
        before, block, child = sample["before"], sample["b"], sample["child"]
        key = block["header"]["hash"]
        tx = branch.check_block(block, key, True)
        receipts = sample["accepted"]
        require(sample["t"] == t and sample["source"] == tasks[str(t)] and sample["anchor"] == keys[-1]
                and before["hash"] == block["verboseData"]["selectedParentHash"]
                and crosses(before["daaScore"], block["header"]["daaScore"], t)
                and block["header"]["daaScore"] == child["daaScore"] == t
                and not crosses(t, child["daaScore"], t) and key in child["parentsByLevel"][0]
                and [r["acceptingBlockHash"] for r in receipts] == [key, child["hash"]]
                and receipts[1]["acceptedTransactionIds"] == [tx["verboseData"]["transactionId"]]
                and tx["outputs"] == [], "wrong first crossing or child receipt")
        if t == 30651:
            require(before["hash"] == keys[-1] and before["daaScore"] == 30650, "missing final selected block")
        observed[t] = key
    require(observed[30653] == data["verified.json"]["point"][0], "wrong batch point")
    tests = data["verified.json"]["tests"]
    for t, test in zip((30643, 30651), tests, strict=True):
        total = sum(r["feePortion"] for r in tasks[str(t)])
        require((test["t"], test["h"], test["origin"], test["outs"]) == (t, observed[t], total, []),
                "wrong crossing report")
    require(historical["feePortion"] == tests[0]["origin"], "wrong historical remainder")
    return sorted(observed)


def reconcile(data):
    keys, v2 = history(data)
    crossings = check_crossings(data, keys, v2)
    verified, fleet = data["verified.json"], data["batch39.json"]
    stamp, reference = verified["point"], fleet["a"]
    require(fleet.keys() == PEERS.keys() and stamp[1] == 30653 and stamp[0] in stamp[2], "wrong peer cut")
    for label, unit in PEERS.items():
        peer = fleet[label]
        require(peer["unit"] == unit and peer["first"] == peer["last"] == stamp
                and peer["u"] == reference["u"] and peer["status"] == reference["status"]
                and peer["quality"] == {"deficits": []}, "different peer observation")
    u = reference["u"]
    require(u["available"] is True and [u["sink"], u["virtualDaa"]] == stamp[:2]
            and len(u["outpoints"]) == len(u["reserveBalances"]) == len(reference["status"]) == 6, "bad batch")
    rows, spent = [], set()
    for idx, daa in enumerate(SELECTED):
        target = decision(daa)
        candidates = [r for r in data["plan.json"]["tasks"][str(target)] if r["daa"] == daa]
        require(len(candidates) == 1, "ambiguous scheduled fee")
        task = candidates[0]
        key = task["h"]
        status, reserve, worker = reference["status"][idx], u["reserveBalances"][idx], u["outpoints"][idx]
        require(status["blockFound"] is True and status["available"] is False and status["blockDaaScore"] == daa
                and status["dnsConfirmed"] is False and status["blockIsDnsFinal"] is False, "wrong DNS observation")
        require(reserve["blockHash"] == key and reserve["known"] is True and reserve["balanceSompi"] == 0,
                "unknown or nonzero reserve")
        if key == keys[-1]:
            transactions = final_source(data, v2, worker)
            registration = data["at-30651.gz"]["accepted"][0]
            born = data["at-30651.gz"]["b"]["header"]["daaScore"]
            require(registration["acceptedTransactionIds"] == [task["cb"]] and daa == 30650, "wrong late registration")
        else:
            require(v2[key]["chainBlockHeader"]["daaScore"] == daa, "wrong selected DAA")
            transactions = v2[key]["acceptedTransactions"][1:]
            child = v2[keys[keys.index(key)+1]]
            born = child["chainBlockHeader"]["daaScore"]
            cb = child["acceptedTransactions"][0]
            require(cb["subnetworkId"] == COINBASE and cb["verboseData"]["blockHash"] == key
                    and cb["verboseData"]["transactionId"] == task["cb"] and len(cb["outputs"]) == 1
                    and cb["outputs"][0]["scriptPublicKey"] == "0000" + worker["scriptHex"]
                    and cb["outputs"][0]["value"] == worker["amount"], "wrong coinbase registration")
        groups, _ = source_fees(transactions, spent)
        gross = sum(groups.values())
        remainder, shares = split(groups)
        amount = sum(shares.values())
        require(len(groups) == 1 and (gross, remainder, [amount]) == (task["gross"], task["feePortion"], task["outputs"]),
                "wrong per-source split")
        require(worker["outpoint"] == task["cb"] + ":0" and worker["amount"] == amount
                and worker["present"] is True and worker["isCoinbase"] is True and worker["blockDaaScore"] == born
                and worker["scriptVersion"] == 0 and digest(worker["scriptHex"], 138), "wrong worker observation")
        rows.append([daa, gross, remainder, amount, born, target])
    require(rows == verified["observed"], "wrong observed fee schedule")
    return dict(peers=4, batchDaa=stamp[1], knownZeroReserves=6, emptyCoinbaseCrossings=crossings,
                fees=[dict(selectedDaa=d, feeSompi=g, workerSompi=w, remainderSompi=r, registrationDaa=b,
                           decisionDaa=t, thresholdReachedAtBatch=t <= stamp[1]) for d, g, r, w, b, t in rows],
                dnsAvailable=False, internalParticipationSompi=None, qualityDeferredSompi=None,
                internalBeneficiaries=None, unissuedSompi=None, paidSompi=None, burnedSompi=None,
                internalRegistrationVerified=False, internalFirstDecisionVerified=False, duplicateProcessingExcludedInternally=False,
                finalCoinbaseBodyVerified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(reconcile(load(parser.parse_args().root)), sort_keys=True))
