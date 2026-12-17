"""Offline T12 epoch35 fee and wallet-age replay from pinned RPC observations.

The fee window ends at the measured epoch cut. Its last coinbase is accepted
by the following selected block. The later UTXO lookup has its own clock.
"""
import argparse
from collections import Counter, defaultdict
import gzip
from hashlib import sha256
import json
from pathlib import Path

from testnet12_audit_fixtures import read_pinned, require


MANIFESTS = {
    "inputs.sha256": "f1d0d724bdd9f6a0b73b95a951ff68b67b827bb211fd3106bd20849d0a10e8dc",
    "pages.sha256": "b0639ea0a07b6997755c7fd6aeb4ef0e7bba0d04a28c78e8077109a1c23a6df9",
}
COINBASE = "01" + "00" * 19
DIFFERENCES = [(30143, 142806), (30182, 163345), (30403, 155345), (30559, 145909), (30611, 190331)]


def reader(root):
    pins = {}
    for name, digest in MANIFESTS.items():
        raw = (root / name).read_bytes()
        require(sha256(raw).hexdigest() == digest, "unexpected manifest " + name)
        for line in raw.decode().splitlines():
            h, file = line.split()
            require(file not in pins, "duplicate pin")
            pins[file] = h

    def read(name):
        if name.endswith(".gz"):
            raw = (root / name).read_bytes()
            require(sha256(raw).hexdigest() == pins[name], "changed input " + name)
            return json.loads(gzip.decompress(raw))
        return read_pinned(root / name, pins[name])

    return read


def digest(rows):
    return sha256(json.dumps(rows, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def selected(read, fees, stamp):
    original = read("before.gz")
    ids = original["acceptedTransactionIds"]
    keys = original["addedChainBlockHashes"]
    require(not original["removedChainBlockHashes"] and [r["acceptingBlockHash"] for r in ids] == keys, "original chain")
    reports = read("pages.json")
    require(set(reports) == set("abcd"), "incomplete chain reports")
    for report in reports.values():
        require((report["count"], report["sha"], report["blocks"]) ==
                (1425, digest(ids[:1425]), digest(keys[:1425])), "accepted history mismatch")
    require(len(fees["pages"]) == 10, "incomplete V2 history")
    blocks = []
    previous = reports["b"]["pages"][0][0]
    for i, (name, count, *_) in enumerate(fees["pages"]):
        require(name == f"v2-{i:02d}.gz", "V2 page order")
        page = read(name)
        result = page["result"]
        batch = result["chainBlockAcceptedTransactions"]
        require(page["after"] == previous and not result["removedChainBlockHashes"] and len(batch) == count
                and [b["chainBlockHeader"]["hash"] for b in batch] == result["addedChainBlockHashes"], "V2 page boundaries")
        previous = result["addedChainBlockHashes"][-1]
        blocks.extend(batch)
    path = [b["chainBlockHeader"]["hash"] for b in blocks]
    require(len(set(path)) == len(path) and path[:len(keys)] == keys and path[-1] == stamp[0]
            and blocks[-1]["chainBlockHeader"]["daaScore"] == stamp[1], "disconnected lookup point")
    epoch = read("verified.json")
    require(epoch["records"] == len(fees["rows"]) == 1425 and path[1424:1426] == [epoch["tip"], epoch["child"]]
            and epoch["score"] == blocks[1424]["chainBlockHeader"]["daaScore"] == 30632, "epoch cut")
    seen = set()
    for j, block in enumerate(blocks[:1426]):
        txs = block["acceptedTransactions"]
        observed = [t["verboseData"]["transactionId"] for t in txs]
        require(observed and observed == ids[j]["acceptedTransactionIds"] and len(set(observed)) == len(observed)
                and seen.isdisjoint(observed), "transaction coverage")
        require(txs[0]["subnetworkId"] == COINBASE and not txs[0]["inputs"], "missing coinbase")
        seen.update(observed)
    require(len(seen) - len(blocks[1425]["acceptedTransactions"]) == epoch["accepted"] == 1753, "accepted count")
    return blocks[:1426]


def source_fees(transactions, spent):
    groups = Counter()
    members = defaultdict(list)
    for tx in transactions:
        require(tx["subnetworkId"] != COINBASE and tx["payload"].startswith("010032"), "unexpected fee transaction")
        value = 0
        for inp in tx["inputs"]:
            prev = inp["previousOutpoint"]
            point = (prev["transactionId"], prev["index"])
            require(point not in spent, "repeated fee input")
            spent.add(point)
            value += inp["verboseData"]["utxoEntry"]["amount"]
        fee = value - sum(o["value"] for o in tx["outputs"])
        require(type(fee) is int and fee >= 0, "invalid fee")
        source = tx["verboseData"]["blockHash"]
        groups[source] += fee
        members[source].append(tx["verboseData"]["transactionId"])
    return dict(groups), dict(members)


def split(groups):
    # Only the observed historical 10% fee share. Combine transactions of
    # one source before flooring, even when several sources have one payee.
    reserve = sum(amount // 10 for amount in groups.values())
    return reserve, {src: amount - amount // 10 for src, amount in groups.items() if amount}


def wallet_age(observation, original_daa, registered_daa, now, output):
    script = output["scriptPublicKey"]
    require(observation["present"] is True and observation["isCoinbase"] is True
            and observation["amount"] == output["value"] and observation["scriptVersion"] == int(script[:4], 16)
            and observation["scriptHex"] == script[4:], "worker UTXO mismatch")
    require(observation["blockDaaScore"] == registered_daa and registered_daa - original_daa in (0, 1)
            and now >= registered_daa, "registration DAA mismatch")
    age = now - registered_daa
    return "stasis" if age < 500 else "pending" if age < 1000 else "mature"


def lookup(fleet, individual, stamp):
    require(stamp[1] == 30634 and set(fleet) == set("abcd") and len({r["node"] for r in fleet.values()}) == 4
            and individual["summary"] == fleet["b"], "lookup observations")
    rows, details = individual["rows"], individual["details"]
    for peer in fleet.values():
        require(peer["first"] == peer["last"] == stamp and len(peer["trace"]) == 8
                and all(call[2:4] == stamp[:2] for call in peer["trace"]), "moving lookup")
        require(peer["outputs"] == digest(rows) and peer["reservations"] == digest(details)
                and (peer["present"], peer["amount"], peer["known"], peer["reserve"]) == (289, 228304290, 269, 0),
                "lookup digest or totals")
    points = {row["outpoint"]: row for row in rows}
    known = {row["blockHash"] for row in details if row["known"] is True and row["balanceSompi"] == 0}
    require(len(points) == len(rows) == 289 and len(known) == len(details) == 269, "ambiguous lookup")
    return points, known


def inspect(root):
    read = reader(root)
    fees, confirm = read("fees.gz"), read("confirm.json")
    stamp = confirm["point"]
    blocks = selected(read, fees, stamp)
    points, known = lookup(read("fleet-fees.json"), read("individual-1797376037.json"), stamp)
    sources = {}
    for block, source, _, ids, amount, script, _, _ in read("sources.json")["groups"]:
        require((block, source) not in sources, "duplicate source")
        sources[block, source] = (ids, amount, script)
    spent, ages, differences = set(), Counter(), []
    gross = paid = reserved = changed = groups_count = tx_count = 0
    for i, record in enumerate(fees["rows"]):
        current, child = blocks[i:i+2]
        header = current["chainBlockHeader"]
        key, daa = header["hash"], header["daaScore"]
        cb = child["acceptedTransactions"][0]
        txid = cb["verboseData"]["transactionId"]
        payload = bytes.fromhex(cb["payload"])
        require((record["hash"], record["daa"], record["cb"]) == (key, daa, txid)
                and cb["verboseData"]["blockHash"] == key and len(payload) >= 16
                and int.from_bytes(payload[:8], "little") == header["blueScore"] and payload[8:16] == bytes(8),
                "wrong coinbase or subsidy")
        txs = current["acceptedTransactions"][1:]
        groups, members = source_fees(txs, spent)
        reserve, shares = split(groups)
        require(groups == record["fees"] and record["match"] is True
                and sorted(shares.values()) == record["outputs"] == record["expected"], "fee allocation")
        expected = []
        for source, share in shares.items():
            require((key, source) in sources, "missing source")
            ids, amount, script = sources.pop((key, source))
            require(ids == members[source] and amount == groups[source], "source membership")
            expected.append((share, script))
        outputs = cb["outputs"]
        require(sorted(expected) == sorted((o["value"], o["scriptPublicKey"]) for o in outputs), "worker payment")
        if outputs:
            require(key in known, "missing reserve observation")
            known.remove(key)
        registered = child["chainBlockHeader"]["daaScore"]
        for index, output in enumerate(outputs):
            point = f"{txid}:{index}"
            require(point in points, "missing or reused output")
            ages[wallet_age(points.pop(point), daa, registered, stamp[1], output)] += 1
            changed += int(registered != daa)
        amount = sum(groups.values())
        if reserve != amount // 10:
            differences.append([key, daa, reserve, amount // 10])
        gross += amount
        reserved += reserve
        paid += sum(o["value"] for o in outputs)
        groups_count += len(groups)
        tx_count += len(txs)
    require(not sources and not points and not known, "unmatched observation")
    require(differences == confirm["groupSwitch"] and [row[1:] for row in differences] ==
            [[daa, amount, amount + 1] for daa, amount in DIFFERENCES], "per-source rounding")
    require(changed == confirm["changedDaa"] == 135 and dict(ages) == confirm["ages"] == {"stasis": 206, "pending": 83},
            "wallet age classification")
    totals = dict(fees=gross, paid=paid, reserved=reserved, sourceGroups=groups_count, diffPerBlock=len(differences))
    require(gross == paid + reserved == 253671314 and reserved == 25367024 and groups_count == 289 and tx_count == 328
            and all(fees["totals"][k] == v for k, v in totals.items()), "fee totals")
    return dict(**totals, blocks=len(fees["rows"]), transactions=tx_count, ages=dict(ages), changedDaa=changed,
                lookupDaa=stamp[1], groupSwitch=differences, sourceBlocksRehashed=False,
                validatorSettlementVerified=False, walletSelectionVerified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="pinned epoch35 directory")
    print(json.dumps(inspect(parser.parse_args().root), sort_keys=True))
