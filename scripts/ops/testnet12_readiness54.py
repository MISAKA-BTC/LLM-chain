"""Reconcile historical readiness costs and class status using saved public observations.

The signature checks are separate audit receipts. This replay checks their
identity and the payments, not whether a duty was necessary at an earlier cut.
"""
import argparse
from collections import Counter, defaultdict
import gzip
from hashlib import sha256
import json
from pathlib import Path

from testnet12_audit_fixtures import require
import testnet12_census52 as census
from testnet12_epoch35_fees import digest, source_fees
from testnet12_join53 import same_tx, selected_history, txid
from testnet12_resume_observations import PEERS

PINS = {
    "ledger54": "6a2f4da7ee59dccb77a3116a98646ce14f26a959d31142658bda12485c022163",
    "receipt54": "d0804d1458e87d846f1894749fc7bca2ed19d92fc61d19d7867e22c640aadd6d",
    "pq54more": "9585f11cb5ab57b81455fa61dda9e373a2db6966a12b11c8dadc4548d654ab2b",
}


def load(root):
    data = {}
    for folder, digest in PINS.items():
        manifest = (root / folder / "inputs.sha256").read_bytes()
        require(sha256(manifest).hexdigest() == digest, "changed payment inventory")
        for line in manifest.decode().splitlines():
            pin, name = line.split()
            if not (name.endswith(".json") or name in ("chain.gz", "blocks.gz")):
                continue
            raw = (root / folder / name.replace("/", "-")).read_bytes()
            require(sha256(raw).hexdigest() == pin, "changed payment observation " + name)
            data[name] = json.loads(gzip.decompress(raw) if name.endswith(".gz") else raw)
    page = (root / "epoch35/v2-08.gz").read_bytes()
    require(sha256(page).hexdigest() == "bd66a2a5983c94ef45adc8bddba400ac19f5b98d4441c10acdd362fa198eafe3",
            "changed anchor")
    first = data["chain.gz"][0]["acceptedTransactions"][0]["verboseData"]["blockHash"]
    data["anchor"], = [b["chainBlockHeader"] for b in json.loads(gzip.decompress(page))["result"]["chainBlockAcceptedTransactions"]
                       if b["chainBlockHeader"]["hash"] == first]
    ledger = (root / "join53/ledger.json").read_bytes()
    require(sha256(ledger).hexdigest() == "f74e8a4ad6b466c80e45643be514502baaf1165c7aac869034c35b2b77767534",
            "changed overlapping payments")
    data["ledger"] = json.loads(ledger)
    claims = census.load(root)
    census.inspect(claims)
    data["claims"] = [doc["claim"] for _, doc, _, _ in census.observations(claims)]
    return data


def fleet(data, catalog):
    initial = data["reviewed/pq-spend-prev.json"]["b"]["rows"]
    live = data["pq54more/live.json"]["b"]
    observed = data["classes.json"]["b"]
    keys = {bond: item["digest"] for bond, item in catalog["keys"].items()}
    classes = observed["classes"]
    require(len(initial) == len(keys) == 3 and len(classes) == 7, "missing class or payer")
    require(observed["s"] == live["first"] == data["result.json"]["pin"], "registry and payment cuts differ")
    require(classes.keys() == catalog["classes"].keys() and all(
        row["artifactRoot"] == catalog["classes"][cid]["artifactRoot"] for cid, row in classes.items()),
        "registry roots differ")
    chain_hash, source_hash = digest(data["chain.gz"]), digest(data["blocks.gz"])
    for host, unit in PEERS.items():
        fleet_report, source = data["fleet.json"][host], data["block-check.json"][host]
        require(fleet_report["unit"] == source["unit"] == unit and fleet_report["digest"] == chain_hash
                and fleet_report["n"] == len(data["chain.gz"]) == 279 and fleet_report["tx"] == 66
                and source["sha"] == source_hash, "history digest differs")
        info = data["classes.json"][host]
        spend = data["pq54more/live.json"][host]
        require(data["reviewed/pq-spend-prev.json"][host]["rows"] == initial
                and info["unit"] == spend["unit"] == unit and info["network"] == catalog["network"] == "testnet-12"
                and info["genesis"] == catalog["genesis"] and info["classes"] == classes
                and info["s"] == info["end"] == observed["s"] and info["s"][1] == 30693
                and spend["first"] == spend["last"] == live["first"] and spend["u"] == live["u"]
                and spend["digests"] == keys, "peer registry or payment observations differ")
    u = live["u"]
    require(u["available"] is True and [u["sink"], u["virtualDaa"]] == live["first"][:2], "mixed UTXO read")
    outputs = {o["outpoint"]: o for o in u["outpoints"]}
    require(len(outputs) == len(u["outpoints"]) == 6 and all(o["present"] is True for o in outputs.values()), "terminal inventory")
    return initial, outputs, classes, keys


def payment_lines(initial, outputs, payments, data):
    ledger = data["ledger"]
    paths, outside = [], set()
    used, line_payers = set(), set()
    for origin, entry in initial.items():
        current, balance = origin, entry["amount"]
        line = []
        while current in payments:
            require(current not in used, "payment reuse")
            used.add(current)
            paid, ref = payments[current]
            require(balance == ref["input"] and balance - paid["fee"] == ref["amount"]
                    and entry["lock"] == ref["inputLock"] == ref["locking"], "amount or script discontinuity")
            balance -= paid["fee"]
            current = paid["id"]
            line.append(paid)
        require(len(line) == 64 and len({t["payer"] for t in line}) == len({t["bond"] for t in line}) == 1
                and all(a["daa"] < b["daa"] for a, b in zip(line, line[1:])), "disconnected readiness payments")
        line_payers.add(line[0]["payer"])
        outside.add(line[41]["id"])
        split = line[-9]["id"]
        require(ledger["lines"][split] == [t["id"] for t in line[-8:]]
                and ledger["initial"][split] == payments[split][1]["input"], "join53 payment overlap")
        paths.append(dict(origin=origin, bond=line[-1]["bond"], payer=line[-1]["payer"], initial=entry["amount"],
                          closing=balance, last=current, fees=entry["amount"] - balance,
                          firstDaa=line[0]["daa"], lastDaa=line[-1]["daa"], n=len(line)))
        out = outputs[current + ":0"]
        script = out["scriptVersion"].to_bytes(2, "big") + bytes.fromhex(out["scriptHex"])
        require(out["present"] is True and out["isCoinbase"] is False and out["amount"] == balance
                and sha256(script).hexdigest() == entry["lock"], "wrong closing outpoint")
    require(outside == set(data["verified.json"]["outside"]) and len(data["verified.json"]["outside"]) == 3
            and paths == data["result.json"]["paths"] and sum(p["closing"] for p in paths) == ledger["remaining"],
            "different payment boundary or result")
    require(len(used) == len(payments) == 192 and len(line_payers) == 3, "incomplete payment lines")


def inspect(data):
    catalog = data["pq54more/refs/inputs.json"]
    initial, outputs, classes, keys = fleet(data, catalog)
    _, _, records, newer = selected_history(data["anchor"], data["chain.gz"])
    result = data["result.json"]
    require(records[-1]["acceptingBlockHash"] == result["terminal"] and len(data["blocks.gz"]) == 58
            and result["rows"] == 192 and result["new"] == 66 and result["extensionFees"] == data["verified.json"]["totalFees"]
            and result["innerNegatives"] == 264 and result["outerNegatives"] == 462, "extension result")
    messages, signatures = set(), set()
    require(len(newer) == 66, "extension coverage")
    payments, summary = {}, {}
    spans = defaultdict(list)
    spent, seen = set(), set()
    for source, expected in (("dag12-pay", 126), ("pq54more", 66)):
        inner = data[source + "/input/inner.json"]
        outer = data["verified.json" if source == "pq54more" else source + "/verified.json"]
        txs = data[source + "/input/spends-b.json"]["txs"]
        require(inner["networkInterfaces"] == outer["network"] == ["lo"] and min(inner["uid"], outer["uid"]) > 0
                and outer["negative"] == expected * 7 and outer["inputs"] == expected and outer["keys"] == 3,
                "verification scope")
        require(inner["alg"] == "ML-DSA-87" and len(inner["rows"]) == len(outer["rows"]) == len(txs) == expected
                and sum(t["fee"] for t in outer["rows"]) == outer["totalFees"], "receipt count or sum")
        for index, (row, paid, raw) in enumerate(zip(inner["rows"], outer["rows"], txs, strict=True)):
            ref, tx = raw["ref"], raw["tx"]
            cid, ident, prev = row["classId"], row["txid"], paid["prev"]
            require(ident == ref["id"] == paid["id"] and ident not in seen and prev not in payments
                    and row["bond"] == paid["bond"] and row["key"] == keys[row["bond"]] == paid["payer"] == paid["seat"]
                    and row["root"] == classes[cid]["artifactRoot"] == catalog["classes"][cid]["artifactRoot"]
                    and row["checked"] is True and row["controls"].keys() ==
                    {"differentGenesis", "differentSpan", "legacyContext", "otherRegisteredKey"}
                    and all(v is False for v in row["controls"].values())
                    and row["sigBytes"] == 4627 and row["publicKeyBytes"] == 2592 and paid["controls"] ==
                    ["wrongKey", "wrongPurpose", "outpoint", "inputAmount", "outputAmount", "sourceScript", "carrier"],
                    "inconsistent payer or verification receipt")
            require(paid["msg"] not in messages and paid["signature"] not in signatures, "duplicate signature receipt")
            messages.add(paid["msg"])
            signatures.add(paid["signature"])
            seen.add(ident)
            inp, = tx["inputs"]
            out, = tx["outputs"]
            require(ref["outpoint"] == [prev, 0] and inp["previousOutpoint"] == dict(transactionId=prev, index=0)
                    and ref["daa"] == paid["daa"] and ref["isCoinbase"] is False and ref["amount"] == out["value"]
                    and sha256(bytes.fromhex(out["scriptPublicKey"])).hexdigest() == ref["locking"]
                    and type(paid["fee"]) is int and paid["fee"] > 0, "payment reference")
            payments[prev] = (paid, ref)
            if source == "pq54more":
                accepted = newer[index]
                header, source_ids, originals = data["blocks.gz"][ref["source"]]
                require(header["hash"] == ref["source"] and source_ids == list(map(txid, originals))
                        and accepted["verboseData"]["hash"] == ref["hash"], "source block")
                original = originals[source_ids.index(ident)]
                same_tx(original, accepted)
                body = {k: v for k, v in original.items() if k not in ("payload", "verboseData")}
                for field in ("inputs", "outputs"):
                    body[field] = [{k: v for k, v in x.items() if k != "verboseData"} for x in body[field]]
                require(body == tx, "spending transaction")
                fees, ids = source_fees([accepted], spent)
                require(ids == {ref["source"]: [ident]} and fees == {ref["source"]: paid["fee"]}
                        and sha256(bytes.fromhex(accepted["payload"])).hexdigest() == ref["payloadSHA256"]
                        and accepted["inputs"][0]["previousOutpoint"] == inp["previousOutpoint"]
                        and accepted["outputs"][0]["value"] == out["value"]
                        and accepted["outputs"][0]["scriptPublicKey"] == out["scriptPublicKey"], "accepted payment mismatch")
            spans[cid, paid["payer"]].append(row["span"])
            if cid not in summary:
                summary[cid] = dict(status=classes[cid]["status"], fees=0, newFees=0, n=0, payers=Counter(),
                                    claims=Counter(c["phase"] for c in data["claims"] if c["classId"] == cid),
                                    first=paid["daa"])
            item = summary[cid]
            item["fees"] += paid["fee"]
            item["newFees"] += paid["fee"] if source == "pq54more" else 0
            item["n"] += 1
            item["payers"][paid["payer"]] += 1
            item["last"] = paid["daa"]
    payment_lines(initial, outputs, payments, data)
    require(summary == data["byclass.json"], "different class summary")
    intervals = Counter(b-a for series in spans.values() for a, b in zip(series, series[1:]))
    return dict(statusObservedAt=data["classes.json"]["b"]["s"][:2], summary=summary, proofSpanDeltas=intervals,
                totalFees=sum(v["fees"] for v in summary.values()), historicalMiningAuthorization=None,
                signatureReverified=False, unnecessaryFees=None, liveRecovery=None)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(inspect(load(parser.parse_args().root)), sort_keys=True))
