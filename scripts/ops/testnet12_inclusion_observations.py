"""Offline inclusion32 regression. Supply the external verified.json file."""
import argparse
import json
from pathlib import Path

from testnet12_audit_fixtures import read_pinned, require
from testnet12_resume_observations import digest

SHA256 = "db7c579a6143a5bb918a8e29e02b4f16c99cb39d6e65a5d1356a8110949bf239"


def credited(inclusions, accepted):
    """Match both transaction ID and source. Count each accepted transaction once."""
    result = {}
    for source, txid, value in inclusions:
        if accepted.get(txid) == source:
            require(txid not in result, "duplicate acceptance")
            result[txid] = value
    require(result.keys() == accepted.keys(), "missing accepted inclusion")
    return result


def reconcile(data):
    candidates = {}
    for source, origin, merge in data["coinbases"]:
        require(digest(source) and digest(origin) and type(merge) is int and merge > 0, "bad candidate")
        require(source not in candidates, "duplicate candidate")
        candidates[source] = (origin, merge)
    origins = {row[0] for row in candidates.values()}
    require(len(candidates) == len(origins) == 29, "missing candidate or repeated coinbase")
    spent = data["spent"]
    require(len(spent) == 33 and all(key.endswith(":0") and digest(key[:-2]) and digest(tx)
                                     for key, tx in spent.items()), "bad spending records")

    def check_order(row):
        accepted, merge = row["acceptedAt"], row["mergeAt"]
        require(type(accepted) is int and type(merge) is int and 0 <= accepted < merge
                and row["source"] in candidates and candidates[row["source"]][1] == merge,
                "acceptance must precede the recorded candidate merge")

    accepted, inclusions, scripts = {}, [], set()
    require(len(data["overlap"]) == 6, "expected six pairs")
    for row in data["overlap"]:
        check_order(row)
        source, origin = row["source"], row["origin"]
        selected, txid = row["selectedSource"], row["selectedId"]
        require(candidates[source][0] == origin and digest(selected) and selected not in candidates
                and digest(txid) and txid not in origins and txid not in accepted, "coinbase identity mismatch")
        require(len(row["outs"]) == 1 and row["spent"] == []
                and all(tx + ":0" not in spent for tx in (origin, txid)), "missing or spent pair")
        amount, script = row["outs"][0]
        require(type(amount) is int and amount > 0 and digest(script, 142), "bad output")
        scripts.add(script)
        # The audit reports one shared output description for each pair.
        inclusions.extend([(source, origin, amount), (selected, txid, amount)])
        accepted[txid] = selected
    require(len(scripts) == 1 and len({r["source"] for r in data["overlap"]}) == 6
            and len(set(accepted.values())) == 6, "unexpected destinations or repeated sources")
    coins = credited(inclusions, accepted)
    total = sum(coins.values())
    require(type(data["amount"]) is int and total == data["amount"] == 3_799_913, "coinbase amount mismatch")

    require(len(data["nonCoin"]) == 1, "expected one ordinary transaction")
    row = data["nonCoin"][0]
    check_order(row)
    tx, src, later = row["tx"], row["src"], row["source"]
    require(digest(tx) and tx.startswith("572d6c14") and digest(src) and src.startswith("2fb75fc7")
            and later.startswith("1ae1e671") and src not in candidates and tx not in origins and tx not in coins
            and digest(row["hash"]), "wrong ordinary inclusion")
    inputs = [key for key, spender in spent.items() if spender == tx]
    require(len(inputs) == 1 and tx + ":0" in spent and inputs[0] != tx + ":0", "missing spend linkage")
    fee = row["fee"]
    require(type(fee) is int and fee == 806_462, "unexpected ordinary fee")
    charges = credited([(src, tx, fee), (later, tx, fee)], {tx: src})
    return dict(acceptedOutputs={txid + ":0": amount for txid, amount in coins.items()},
                amountSompi=total, maturityChecked=False, currentUtxoSetChecked=False,
                ordinary=dict(tx=tx, reportedAcceptedSource=src, laterInclusion=later,
                              spentInput=inputs[0], outputSpentBy=spent[tx + ":0"],
                              accountingEntries=len(charges), feeSompi=sum(charges.values())),
                rawTransactionsCompared=False, v2AcceptanceIndependentlyChecked=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture", type=Path)
    print(json.dumps(reconcile(read_pinned(parser.parse_args().fixture, SHA256)), sort_keys=True))
