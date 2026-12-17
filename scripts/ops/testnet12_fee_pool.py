"""Offline historical fee attribution on the five accrual43 sources only.

Supply the parent of accrual43, the accrual279 captures, and peer indexes.
Quality increments remove the subsidy-only baseline before comparing amounts.
No individual fee balance is stored by the epoch accumulator.
"""
import argparse
from hashlib import sha256
import json
from pathlib import Path

import testnet12_accrual43 as audit
from testnet12_accrual_follow import report
from testnet12_audit_fixtures import require
from testnet12_epoch38_branch import check_block

NON_DAA = "f6f53e79c2fc7f6b4fe2d184be7e4aed5550a60c106356b170ec53160d7528c2"


def quality(pool):
    # split_validator_pool assigns the remainder after participation.
    return pool - pool * 7000 // 10000


def attribute(data, blocks, non_daa, overlay):
    full = audit.history(data)
    reg, workers, sources, tasks = audit.collect(data, full)
    chain = [x["chainBlockHeader"]["hash"] for x in full]
    observed = {h: q for _, h, _, q, _ in overlay["blocks"]}
    rows, visited = [], set()
    for task, worker, source in zip(tasks, workers, sources, strict=True):
        key = task["h"]
        block = blocks[key]
        cb = check_block(block, key, True)
        v = block["verboseData"]
        blue, red = v["mergeSetBluesHashes"], v["mergeSetRedsHashes"]
        members = blue + red
        require(len(set(members)) == len(members) and source in members
                and blue[0] == v["selectedParentHash"] == chain[chain.index(key)-1]
                and v["palwMergeView"] == dict(genuineRedBlocks=red, roundBlocks=[])
                and non_daa[key] == [8, "0000000000000000"], "unexpected merge classification")
        require(block["header"]["daaScore"] == task["daa"] and len(block["transactions"]) == 1
                and cb["verboseData"]["transactionId"] == task["cb"]
                and len(cb["outputs"]) == 1 and cb["outputs"][0]["value"] == worker["amount"]
                and cb["outputs"][0]["scriptPublicKey"] == "0000"+worker["scriptHex"], "wrong worker payment")
        visited.update([key, *members])
        base = 0
        for member in members:
            b = blocks[member]
            coin = check_block(b, member, member == blue[0])
            payload = bytes.fromhex(coin["payload"])
            subsidy = int.from_bytes(payload[8:16], "little")
            kind = b["verboseData"]["blockKind"]
            require(len(payload) >= 16 and int.from_bytes(payload[:8], "little") == b["header"]["blueScore"]
                    and ((kind == "LEGACY_HEARTBEAT" and subsidy == 0)
                         or (kind in ("FALLBACK", "REAL") and subsidy == 444562014000)), "wrong subsidy")
            base += subsidy * 2000 // 10000
            if member != source:
                require(len(b["transactions"]) == 1, "additional fee source")
            else:
                original = data["combined.gz" if len(b["transactions"]) == 3 else source+".gz"]
                require(b["header"] == original["header"] and b["transactions"] == original["transactions"],
                        "changed source")
        fees = sum(x["fee"] for x in reg.values() if x["src"] == source)
        validator = fees * 1000 // 10000
        require(fees == task["gross"] == worker["amount"]+validator, "wrong fee split")
        pool = base+validator
        require(observed[key] == [8, quality(pool).to_bytes(8, "little").hex()], "wrong quality pool")
        increment = quality(pool)-quality(base)
        rows.append(dict(daa=task["daa"], sourceClass="blue" if source in blue else "genuineRed",
                         gross=fees, worker=worker["amount"], validator=validator, participationDelta=validator-increment,
                         qualityDelta=increment, qualityBaseline=quality(base), qualityStored=quality(pool)))
    require(visited == blocks.keys() and len(visited) == 20, "unexpected block coverage")
    return rows


def reconcile(root, folder, peers):
    prior = report(root, folder, peers)
    raw = (folder/"non.json").read_bytes()
    require(sha256(raw).hexdigest() == NON_DAA, "changed non-DAA snapshot")
    data = audit.load(root)
    overlay = json.loads((folder/"overlay.json").read_bytes())
    views = []
    for i in peers:
        view = json.loads((folder/f"merge-{i}.json").read_bytes())
        history = json.loads((folder/f"history-{i}.json").read_bytes())
        require(view["identity"] == history["identity"] and view["unit"] == history["unit"], "changed peer")
        views.append(view["blocks"])
    require(all(v == views[0] for v in views), "inconsistent blocks")
    rows = attribute(data, views[0], json.loads(raw), overlay)
    totals = {k: sum(r[k] for r in rows) for k in ("gross", "worker", "validator", "participationDelta", "qualityDelta")}
    require(totals["validator"] == sum(r["validatorFeeSompi"] for r in prior["crossings"]), "changed totals")
    return dict(units=prior["units"], mergeSha256=audit.fingerprint(views[0]), nonDaaSha256=NON_DAA,
                pathSha256=prior["pathSha256"], rows=rows, totalsSompi=totals, settlementVerified=False)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("root", type=Path)
    p.add_argument("folder", type=Path)
    p.add_argument("peers", nargs="+", type=int)
    args = p.parse_args()
    print(json.dumps(reconcile(args.root, args.folder, args.peers), indent=2))
