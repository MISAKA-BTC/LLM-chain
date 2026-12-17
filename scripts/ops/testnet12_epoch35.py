"""Offline epoch35 cross-check. Supply the parent of epoch35, epoch25 and exec24."""
import argparse
import gzip
from hashlib import blake2b, sha256
import json
from pathlib import Path

from testnet12_audit_fixtures import read_pinned, require
from testnet12_epoch_observations import CARVE, REFERENCE, REPORTS, boundary, budget_prefix, budget_root, expected, le
from testnet12_resume_observations import PEERS, digest

# The budget model at this recorded cutoff, independent of room or admission.
BASE_MODEL = (
    "f1c5635c6e47e96e7af864789c94523335dc56584af297cb8cc19021c228b897"
    "bee1a50145597e45f8ca2727349bf4aa352a98cc05274b7f059a176642f623c8"
)
PINS = {
    "pre.json": "e3cebf54677398badaa6523f593165c15e0df079a58189ae246360f82f7e26c5",
    "before.gz": "ab832f84a7f5753c0e0dcf276a69ba888d350a5b8fbb05e1f39d54d3c7116375",
    "verified.json": "e07a36064e32794be0ff5715f72f8e34f6410314a40332fbf9b23715d8da9e06",
    "pages.json": "453f22c4e47ca54c2d159b5e085c0a64379a96eb462718eeebc4e5ad230ab438",
    "proof.gz": "bfeeecb59353318bb46171f258b6812bfb84f0d487530fb187a6dc1569941269",
}


def load(root):
    def compressed(path, pin):
        raw = path.read_bytes()
        require(sha256(raw).hexdigest() == pin, "changed fixture " + path.name)
        return json.loads(gzip.decompress(raw))

    prefix = budget_prefix(compressed(root / "exec24/source.gz", REFERENCE))
    edge = boundary(prefix, *(read_pinned(root / "epoch25" / name, REPORTS[name])
                              for name in ("a.json", "d.json", "past.json")))
    data = {(name.split(".")[0]): (compressed if name.endswith(".gz") else read_pinned)(root / "epoch35" / name, pin)
            for name, pin in PINS.items()}
    return dict(prefix=prefix, edge=edge, **data)


def chain(before, pages, edge, tip):
    blocks, rows = before["addedChainBlockHashes"], before["acceptedTransactionIds"]
    require(before["removedChainBlockHashes"] == [] and len(blocks) == len(set(blocks)) == len(rows) == 1427,
            "incomplete or disconnected branch")
    require(blocks[:4] == [r["child"] for r in edge], "wrong allocation boundary")
    count = blocks.index(tip) + 1
    require(count == 1425 and pages.keys() == PEERS.keys(), "wrong cut or peer set")
    ids = set()
    for block, row in zip(blocks[:count], rows[:count]):
        require(digest(block) and row["acceptingBlockHash"] == block, "different accepting block")
        for tx in row["acceptedTransactionIds"]:
            require(digest(tx) and tx not in ids, "repeated or malformed accepted transaction")
            ids.add(tx)
    require(len(ids) == 1753, "wrong acceptance count")

    def checksum(values):
        return sha256(json.dumps(values, sort_keys=True, separators=(",", ":")).encode()).hexdigest()

    hashes, receipts = checksum(blocks[:count]), checksum(rows[:count])
    for label, page in pages.items():
        require(page["node"] == PEERS[label] and page["count"] == count and page["ids"] == len(ids)
                and page["first"] == blocks[0] and page["last"] == tip
                and page["blocks"] == hashes and page["sha"] == receipts, "inconsistent peer cut")
        cursor, offset = edge[0]["point"], 0
        for start, size, end in page["pages"]:
            require(start == cursor and type(size) is int and 0 < size <= len(blocks) - offset, "bad page link")
            offset += size
            require(blocks[offset-1] == end, "wrong page end")
            cursor = end
        require(offset == page["full"] == len(blocks) and cursor == page["terminal"], "truncated page set")
    return count, len(ids), blocks[count]


def verify_state(proof, head, child, prefix, count):
    response, (parent, header) = proof
    tip, daa, blue, previous, _, state = head
    require((parent["hash"], parent["daaScore"], parent["blueScore"], parent["palwStateRoot"]) == (tip, daa, blue, state)
            and previous in parent["parentsByLevel"][0] and tip in header["parentsByLevel"][0]
            and response["available"] is True and response["collection"] == "classes"
            and response["blockHash"] == header["hash"] == child and response["header"] == header, "wrong child state")
    preimage = bytes(response["statePreimage"])
    require(blake2b(preimage, key=b"misaka-palw/state-v2/state-root/v1").hexdigest() == header["palwStateRoot"],
            "child does not commit to the reported parent state")
    root = budget_root(preimage)
    require(root == expected(prefix, 16, 29920, count), "wrong selected budget")
    # V22 places classes after the two 64-byte bonds and reserved_exposure roots.
    rows = response["rows"]
    classes = []
    collection = blake2b(key=b"misaka-palw/state-v2/collection/v1")
    collection.update(le(7) + b"classes" + le(len(rows)))
    for row in rows:
        key, value = bytes(row["key"]), bytes(row["value"])
        require(len(key) == 64, "invalid class ID")
        classes.append(key.hex())
        collection.update(le(len(key)) + key + le(len(value)) + value)
    require(preimage[:2] == b"\x16\x00" and preimage[130:194] == collection.digest()
            and len(set(classes)) == len(classes) == 7, "class inventory mismatch")
    return root.hex(), classes


def view(peer, name, daa):
    record = peer[name]
    require(record["available"] is True and record["found"] is True and record["nowDaa"] == daa,
            "missing or stale " + name)
    return record["data"]


def admission(peer, tip, daa, classes, count):
    now = daa + 1
    allocation = view(peer, "alloc", now)
    epoch = dict(startDaa=29920, index=16, accruedSompi=CARVE * count, sumA="0")
    next_daa = epoch["startDaa"] + 720
    require(allocation["engine"] is True and allocation["truncated"] is False
            and allocation["tipBlock"] == tip and allocation["nowDaa"] == now and allocation["epoch"] == epoch
            and allocation["allocationRollPending"] is False and allocation["nextAllocationEpochDaa"] == next_daa
            and allocation["models"] == [] and allocation["modelCount"] == 0
            and allocation["baseAttemptBudgetModel"] == BASE_MODEL and BASE_MODEL in classes and allocation["baseAttemptHasBlockRoom"] is True,
            "different allocation, roll state or base capacity")
    require(set(peer["admission"]) == set(classes), "missing model admission view")
    for key in [None, *classes]:
        data = view(peer["admission"], key, now) if key else view(peer, "governance", now)
        require(data["selectedBlock"] == tip and data["selectedDaa"] == daa and data["nowDaa"] == now
                and data["authority"] is None and data["authorityEnrolled"] is False, "different admission authority")
        model = data["model"]
        if key is None:
            require(model is None, "unexpected governance model")
            continue
        require(model["model"] == key and model["authorized"] is False and model["miningAuthorized"] is False
                and model["selectedAllocationEpoch"] == epoch["index"] and model["nextAllocationBoundaryDaa"] == next_daa
                and all(model[field] is None for field in ("selectedEpochAllocation", "effectiveAdmissionYes",
                        "effectiveAdmissionAuthority", "latestProposal", "latestDecision", "pendingAdmissionAuthority")),
                "unexpected allocation or authorization")
    return dict(epoch=epoch, count=allocation["modelCount"], pending=allocation["allocationRollPending"],
                room=allocation["baseAttemptHasBlockRoom"], next=next_daa, authority=False, classes=classes)


def services(peer, tip, daa):
    committee, pool = view(peer, "committee", daa), view(peer, "checkPool", daa)
    profile, funds = peer["profile"], peer["funds"]
    require(committee["network"] == "testnet-12" and committee["selectedTip"] == tip and committee["nowDaa"] == daa
            and committee["selectedTipBlueScore"] == peer["head"][2] and committee["commonAdmissionActiveNow"] is True
            and committee["initialRecovery"]["state"] == committee["bootstrapPreparation"]["state"] == "absent"
            and committee["mad2PlanId"] == committee["scheduledTb1PlanId"] == profile["admission_plan"]
            and committee["commonRolesActivationDaa"] == profile["activation_daa"] <= daa
            and profile["service_until_exclusive"] == 28714 < daa, "committee or service window mismatch")
    exposure = pool["exposureSompi"]
    require(pool["commonRolesActive"] is True and pool["point"] == tip
            and exposure == profile["service_bond_sompi"] == 20_165_333_013
            and funds["available"] is True and funds["sink"] == tip
            and funds["virtualDaa"] == peer["first"]["virtualDaaScore"], "candidate funding snapshot mismatch")
    seats = pool["seats"]
    points = {s["transactionId"] + ":" + str(s["index"]) for s in seats}
    require(len(points) == len(seats) == len({s["operator"] for s in seats}) == 24
            and all(digest(s["operator"]) and digest(s["transactionId"]) for s in seats)
            and len(funds["outpoints"]) == len(points) and points == {o["outpoint"] for o in funds["outpoints"]},
            "duplicate or missing operators or bonds")
    for out in funds["outpoints"]:
        require(out["present"] is True and type(out["amount"]) is int and out["amount"] >= exposure,
                "insufficient or absent candidate output")
    aux, leases = peer["kernel"], peer["leasePage"]
    require(all(page["available"] is True and page["more"] is False and page["tipDaa"] == daa for page in (aux, leases))
            and all(aux[k] == leases[k] for k in ("auxRoot", "ledgerRoot", "totalRows"))
            and set(leases["keys"]) <= set(aux["auxKeys"]), "inconsistent auxiliary inventory")
    keys = {bytes.fromhex(k) for k in aux["auxKeys"]}
    require(len(keys) == len(aux["auxKeys"]) == 91 and not any(k.startswith((b"TB1", b"EXEC/", b"VSS/", b"ROLE/")) for k in keys),
            "unexpected service records")
    return dict(pool=len(points), minimum=min(o["amount"] for o in funds["outpoints"]), exposure=exposure,
                aux=len(keys), ledger=aux["ledgerRoot"])


def reconcile(pre, before, pages, proof, verified, prefix, edge):
    require(pre.keys() == PEERS.keys() and len({p["version"]["instance"][0] for p in pre.values()}) == 4,
            "missing peer")
    def comparison(peer):
        return {k: v for k, v in peer.items() if k not in ("start", "end", "version")}
    peer = pre["a"]
    require(all(comparison(p) == comparison(peer) and all(p["version"][k] == peer["version"][k] for k in ("binary", "profile"))
                for p in pre.values()), "different selected views")
    tip, daa, _, previous, selected, _ = peer["head"]
    require(selected is True and daa == 30632 and peer["first"] == peer["last"]
            and peer["first"]["sink"] == tip and peer["first"]["virtualDaaScore"] == daa, "different selected point")
    records, accepted, child = chain(before, pages, edge, tip)
    require(before["addedChainBlockHashes"][records-2] == previous, "wrong predecessor")
    root, classes = verify_state(proof, peer["head"], child, prefix, records)
    calculated = dict(tip=tip, score=daa, evaluation=daa+1, records=records, accepted=accepted, child=child, budgetRoot=root,
                      **admission(peer, tip, daa, classes, records), **services(peer, tip, daa))
    require(all(verified[k] == v for k, v in calculated.items()), "reported summary mismatch")
    return dict(selectedDaa=daa, evaluationDaa=daa+1, selectedBlocks=records, acceptedIds=accepted,
                accruedSompi=calculated["epoch"]["accruedSompi"], budgetRoot=root, allocatedModels=calculated["count"],
                baseAttemptHasBlockRoom=calculated["room"], classes=len(classes), miningAuthorized=0,
                authorityEnrolled=calculated["authority"], fundedCandidates=calculated["pool"],
                minimumSompi=calculated["minimum"], exposureSompi=calculated["exposure"],
                committeeAppointmentVerified=False, headerHashesRecomputed=False, payoutVerified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    print(json.dumps(reconcile(**load(parser.parse_args().root)), sort_keys=True))
