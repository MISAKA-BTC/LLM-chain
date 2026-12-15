"""Offline epoch 16/17 boundary observations. Real-node persistence and restore are untested."""
import argparse
import gzip
from hashlib import blake2b, sha256
import json
from pathlib import Path

import testnet12_epoch35 as previous
from testnet12_epoch35_fees import digest as response_digest
from testnet12_audit_fixtures import require
from testnet12_epoch_observations import CARVE, budget_root, expected
from testnet12_resume_observations import PEERS, digest

MANIFEST = "152e131a0ff9de6b7245cf63671dfd23357b1b01e520eda8ec98216d1792ba61"
SWITCH = "a31d6f3f726539acd2a7da7010ea776f7857953db51d7b70d700a9c4fe9b492b"


def bundle(path, pin, count):
    manifest = path.read_bytes()
    require(sha256(manifest).hexdigest() == pin, "wrong manifest")
    result = {}
    for line in manifest.decode().splitlines():
        checksum, name = line.split()
        require(Path(name).name == name and name not in result, "bad fixture name")
        data = (path.parent / name).read_bytes()
        require(sha256(data).hexdigest() == checksum, "changed fixture " + name)
        # All files are pinned. Decode only the allocation and fork observations.
        if name.endswith(".json") and not name.startswith("live"):
            result[name] = json.loads(data)
        elif name.endswith(".gz") and digest(name[:-3]):
            result[name] = json.loads(gzip.decompress(data))
        else:
            result[name] = None
    require(len(result) == count, "missing fixture")
    return result


def load(root):
    data = bundle(root / "epoch36/inputs.sha256", MANIFEST, 87)
    data.update(bundle(root / "epoch35/switch.sha256", SWITCH, 3))
    return previous.load(root), data


def observations(data, group, summary, n):
    fleet = data[group + ".json"]
    require(fleet.keys() == PEERS.keys(), "missing peer")
    ref = fleet["a"]
    path, accepted = ref["seq"], ref["records"]
    require(len(path) == len(set(path)) == n + 2 and len(accepted) == n, "duplicate or missing selected point")
    for peer in fleet.values():
        require(peer["seq"] == path and peer["records"] == accepted and len(peer["rows"]) == n + 1,
                "different selection or acceptance")
        require([r[:4] for r in peer["rows"]] == [r[:4] for r in ref["rows"]], "different child observations")
    require([r["acceptingBlockHash"] for r in accepted] == path[1:-1], "wrong accepting blocks")
    report = data[summary + ".json"]
    totals = report["summary"]
    require(len(report["rows"]) == totals["points"] == n+1 and totals["blocks"] == n
            and totals["ids"] == sum(len(r["acceptedTransactionIds"]) for r in accepted), "wrong traversal counts")
    return path, accepted, ref["rows"], report["rows"]


def verify_chain(prior, data):
    base = previous.reconcile(**prior)
    early = observations(data, "early36", "early36-verified", 10)
    late = observations(data, "switch36", "switch36-final", 6)
    require(early[0][-2:] == late[0][:2] and early[2][-1][:4] == late[2][0][:4] and early[3][-1] == late[3][0],
            "inconsistent segment overlap")
    path = early[0][:-2] + late[0]
    accepted = early[1] + late[1]
    require(len(set(path)) == len(path) and path[:3] == prior["before"]["addedChainBlockHashes"][-3:]
            and accepted[:2] == prior["before"]["acceptedTransactionIds"][-2:], "wrong epoch35 continuation")
    txids = [tx for row in accepted for tx in row["acceptedTransactionIds"]]
    require(len(txids) == len(set(txids)) == 21 and all(digest(tx) for tx in txids), "duplicate acceptance")
    start, index, count = 29920, 16, base["selectedBlocks"] - 1
    parent = prior["proof"][1][0]
    inventory = prior["proof"][0]["rows"]
    class_root = bytes(prior["proof"][0]["statePreimage"])[130:194]
    events, roll = [], []
    for i, (obs, reported) in enumerate(zip(early[2][:-1] + late[2], early[3][:-1] + late[3])):
        tip, child = path[i:i+2]
        response = data[child + ".gz"]
        header = response["header"]
        daa = parent["daaScore"]
        require(tip == parent["hash"] and tip in header["parentsByLevel"][0]
                and header["hash"] == child == response["blockHash"] and response["available"] is True
                and response["collection"] == "classes" and response["rows"] == inventory, "wrong parent or inventory")
        preimage = bytes(response["statePreimage"])
        state = blake2b(preimage, key=b"misaka-palw/state-v2/state-root/v1").hexdigest()
        require(state == header["palwStateRoot"] and preimage[:2] == b"\x16\x00" and preimage[130:194] == class_root,
                "wrong child commitment")
        require(response_digest(response) == obs[0], "different child response digest")
        require(obs[1:4] == [header["daaScore"], class_root.hex(), 130],
                "peer header or class root mismatch")
        require(daa == 30632 + i // 2, "wrong boundary DAA")
        if daa == start + 720:
            roll.append(dict(oldCount=count, oldAmount=count * CARVE, at=tip, index=i - 10))
            index, start, count = index + 1, daa, 0
        count += 1
        require(budget_root(preimage) == expected(prior["prefix"], index, start, count), "wrong budget commitment")
        event = dict(point=tip, daa=daa, header=child, epoch=index, count=count, accrued=count * CARVE,
                     classes=class_root.hex(), state=state)
        require(event == reported, "changed boundary report")
        events.append(event)
        parent = header
    require(roll == data["switch36-final.json"]["roll"] and len(roll) == 1 and roll[0]["oldCount"] == 1440
            and events[-1]["count"] == 1 and events[-1]["epoch"] == 17, "wrong epoch transition")
    return events, accepted


def check_selected(data, name, event, classes, side):
    fleet, summary = data[name + ".json"], data[name + "-selected.json"]
    tip, daa, index = event["point"], event["daa"], event["epoch"]
    now = daa + 1
    start = 29920 + (index - 16) * 720
    epoch = dict(index=index, startDaa=start, sumA="0", accruedSompi=event["accrued"])
    pending = now >= start + 720
    require(fleet.keys() == summary["frames"].keys() == PEERS.keys()
            and len({p["version"]["instance"][0] for p in fleet.values()}) == 4, "missing selected peer")
    first = fleet["a"]
    parents = set(first["first"]["virtualParentHashes"])
    require(tip in parents and side not in parents, "wrong common parents")
    for label, peer in fleet.items():
        frame = peer["first"]
        extra = label == "c" and name != "point37"
        require(frame == peer["last"] == summary["frames"][label] and frame["sink"] == tip
                and frame["virtualDaaScore"] == daa and set(frame["virtualParentHashes"]) == parents | ({side} if extra else set()),
                "unexpected virtual parents")
        require(all(v == first[k] for k, v in peer.items() if k not in ("start", "end", "first", "last", "version"))
                and peer.keys() == first.keys(), "peer selected state mismatch")
    header = data[tip + ".gz"]["header"]
    require(first["head"][:3] == [tip, daa, header["blueScore"]] and first["head"][4] is True
            and first["head"][5] == header["palwStateRoot"], "different selected header")
    allocation = previous.view(first, "alloc", now)
    require(allocation["tipBlock"] == tip and allocation["nowDaa"] == now and allocation["engine"] is True
            and allocation["truncated"] is False and allocation["epoch"] == epoch and allocation["modelCount"] == 0
            and allocation["models"] == [] and allocation["allocationRollPending"] is pending
            and allocation["nextAllocationEpochDaa"] == start+720 and allocation["baseAttemptHasBlockRoom"] is True
            and allocation["baseAttemptBudgetModel"] == previous.BASE_MODEL, "wrong allocation view")
    require(set(first["admission"]) == set(classes), "class coverage mismatch")
    for key in [None, *classes]:
        row = previous.view(first["admission"], key, now) if key else previous.view(first, "governance", now)
        require(row["selectedBlock"] == tip and row["selectedDaa"] == daa and row["nowDaa"] == now
                and row["authorityEnrolled"] is False and row["authority"] is None, "unexpected authority")
        model = row["model"]
        if key is not None:
            require(model["model"] == key and model["authorized"] is False and model["miningAuthorized"] is False
                    and model["effectiveAdmissionYes"] is None and model["selectedEpochAllocation"] is None
                    and model["selectedAllocationEpoch"] == index and model["nextAllocationBoundaryDaa"] == start+720,
                    "unexpected model authorization")
    require(summary["selected"] == dict(tip=tip, score=daa, evaluation=now, epoch=epoch, pending=pending, next=start+720,
            count=0, room=True, classes=classes, authority=False, **previous.services(first, tip, daa)), "selected summary mismatch")


def convergence(data, events, records):
    result = data["convergence.json"]
    side, child = result["side"], events[-1]["header"]
    path = [r["point"] for r in events[-3:]] + [child]
    selected = result["selected"]
    require(len(selected) == len(set(selected)) == 5 and selected[:4] == path and result["child"] == child
            and result["included"] is True and side in data[child + ".gz"]["header"]["parentsByLevel"][0]
            and side not in {r["point"] for r in events} | set(selected), "side must be a non-selected parent")
    snapshots = [data[k + ".json"] for k in ("parent39", "again39", "later39")]
    canonical = snapshots[-1]["a"]
    body = canonical["b"]
    require(body["header"]["hash"] == side and body["header"]["daaScore"] == 30639
            and body["header"]["palwStateRoot"] == events[-4]["state"]
            and body["verboseData"]["selectedParentHash"] == events[-4]["point"], "wrong sibling")
    for fleet, n in zip(snapshots, (1, 3, 5)):
        require(fleet.keys() == PEERS.keys(), "missing side observation")
        for label, obs in fleet.items():
            if n < 5 and label != "c":
                require("b" not in obs and "cannot find header " + side[:96] in obs["error"], "missing error evidence")
                continue
            block, delta = obs["b"], obs["q"]
            verbose = block["verboseData"]
            require(block["header"] == body["header"] and verbose["isChainBlock"] is False
                    and verbose["hash"] == side and verbose["childrenHashes"] == ([child] if n == 5 else []),
                    "side block became selected or child differs")
            require(delta["removedChainBlockHashes"] == [side] and delta["addedChainBlockHashes"] == selected[:n]
                    and delta["acceptedTransactionIds"] == canonical["q"]["acceptedTransactionIds"][:n]
                    and [row["acceptingBlockHash"] for row in delta["acceptedTransactionIds"]] == selected[:n],
                    "inconsistent side-to-selected traversal")
    require(canonical["q"]["acceptedTransactionIds"][:3] == records[-3:], "different selected receipts")
    initial, again, later = snapshots
    first = initial["c"]["at"]
    missing = [again[k]["at"] for k in ("a", "b", "d")]
    require(all(initial[k]["at"] < again[k]["at"] < later[k]["at"] for k in PEERS)
            and first == result["start"] and max(missing) == result["lastMissing"]
            and max(row["at"] for row in later.values()) == result["allFound"]
            and min(missing) - first == result["minimumSeconds"] > 0, "wrong arrival observations")


def reconcile(prior, data):
    events, records = verify_chain(prior, data)
    convergence(data, events, records)
    for name, i in (("point37", 10), ("point39", 14), ("direct40", 16)):
        check_selected(data, name, events[i], prior["verified"]["classes"], data["convergence.json"]["side"])
    return dict(peers=4, recomputedChildStates=len(events), boundary=events[-3:], lateSideSelected=False,
                admissionSnapshots=[30637, 30639, 30640], miningAuthorized=0, authorityEnrolled=False,
                realNodePersistenceVerified=False, realNodeRestoreVerified=False, headerHashesRecomputed=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(reconcile(*load(parser.parse_args().root)), sort_keys=True))
