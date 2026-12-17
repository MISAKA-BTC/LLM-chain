"""Reconcile two historical three-peer tip reads with the next selected headers.

No prospective anchor or activation profile is emitted. A repeated DAA is
deliberate. These two edges expose the difference between selected and virtual.
"""
import gzip
import json
from pathlib import Path
import sys

from testnet12_build_history import checkpoint, fingerprint
from testnet12_mad2_follow import pending_anchor
from testnet12_parent46 import ROOT_OFFSETS, check_parent, header_bytes, keyed
from testnet12_public_fence_preflight import IDENTITY, history_counts, require, uint


def load(folder, stamp):
    def read(name):
        return json.loads((folder/f"{name}-{stamp}.json").read_bytes())
    with gzip.open(folder/f"child-{stamp}.json.gz") as source:
        return read("capture"), read("child"), json.load(source)


def edge(captures, pairs, proofs):
    require(len(captures) == len(pairs) == len(proofs) == 3 and
            len({c["unit"] for c in captures}) == len({c["peer"] for c in captures}) == 3, "wrong peers")
    data = captures[0]["data"]
    require(all(c["data"] == data and uint(c["epoch"]) and c["start"] <= c["end"] for c in captures)
            and max(c["start"] for c in captures) <= min(c["end"] for c in captures), "inconsistent sample")
    point, view, adm = data["point"], data["view"], data["admission"]
    require(adm["kind"] == "palwMad2Admission" and adm["authorityEnrolled"] is False and adm["authority"] is None
            and adm["selectedBlock"] == point["block"] and adm["selectedDaa"] == point["daa"], "wrong admission")
    for name in ("parent", "child"):
        header = pairs[0][name]["header"]
        require(keyed(b"BlockHash64", header_bytes(header, False, heartbeat=True)).hex() == header["hash"], "header hash")
        for pair in pairs:
            block = pair[name]
            v = block["verboseData"]
            require(header == block["header"] and v["hash"] == header["hash"] and v["isChainBlock"] is True
                    and v["blockKind"] == "LEGACY_HEARTBEAT" and v["selectedParentHash"] in header["parentsByLevel"][0]
                    and checkpoint(block) == checkpoint(pairs[0][name]), "unmatched heartbeat")
    parent, child = (checkpoint(pairs[0][k]) for k in ("parent", "child"))
    require(point == dict(parent, **IDENTITY) and child["parent"] == parent["block"]
            and child["blue"] > parent["blue"] and child["daa"] >= parent["daa"], "unlinked child")
    root = view["nativePostStateRoot"]
    proof = proofs[0]
    require(all(p == proof for p in proofs) and proof["header"] == pairs[0]["child"]["header"]
            and root == child["palwCommitment"], "unmatched post-state")
    state = bytes(proof["statePreimage"])
    roots = {k: state[i:i+64].hex() for k, i in ROOT_OFFSETS.items()}
    kernel = view["kernel"]
    meta = dict(root=root, daa=child["daa"], aux=kernel["auxRoot"], work=[355649611200]*2, onChain=True)
    check_parent(proof, child["block"], meta, roots, [], True)
    rows = [dict(table=r["key"][0], key=bytes(r["key"][5:]).hex(), row=bytes(r["value"]).hex()) for r in proof["rows"]]
    court = {bytes.fromhex(r["key"]): bytes.fromhex(r["row"]) for r in rows if r["table"] == 212}
    require(len(rows) == kernel["totalRows"] and fingerprint(rows) == kernel["rowsSha256"]
            and len(court) == view["courtRows"] and all(uint(n) for n in view["history"].values())
            and history_counts(court) == view["history"] == history_counts({}), "wrong kernel or history")
    return dict(parent=parent, child=child, postRoot=root, virtualDaa=data["virtualDaa"], admissionDaa=adm["nowDaa"],
                rows=len(rows), courtRows=len(court), history=view["history"], rowsSha256=fingerprint(rows),
                headerIntervalMs=pairs[0]["child"]["header"]["timestamp"] - pairs[0]["parent"]["header"]["timestamp"])


def review(first, second):
    require([(c["unit"], c["peer"], c["epoch"]) for c in first[0]] ==
            [(c["unit"], c["peer"], c["epoch"]) for c in second[0]], "changed peer or import")
    a, b = edge(*first), edge(*second)
    require(a["child"] == b["parent"] and a["parent"]["daa"] == b["parent"]["daa"] == 31705
            and b["child"]["daa"] == 31706 and a["postRoot"] != b["postRoot"], "wrong repeated DAA")
    old = a["parent"]
    try:
        pending_anchor(b["parent"], old["block"], old["daa"], old["blue"])
    except ValueError as err:
        require(str(err) == "missed_or_detached_anchor", "wrong refusal")
    else:
        raise ValueError("stale parent accepted")
    return dict(units=[r["unit"] for r in first[0]], edges=[a, b], supersededParentRejected=True,
                diagnosticOnly=True, activationAuthorized=False, enrollmentEligibilityProven=False)


def with_models(first, second, rows, registry):
    report = review(first, second)
    require(len(rows) == 3 and [x[0] for x in rows] == [c["peer"] for c in second[0]]
            and all(x[1] == rows[0][1] for x in rows), "different admission peers")
    view = rows[0][1]
    head = report["edges"][-1]["child"]
    root = view["root"]
    require(root["selectedBlock"] == head["block"] and root["selectedDaa"] == head["daa"]
            and root["authorityEnrolled"] is False and root["authority"] is None, "wrong enrollment point")
    prior = {r["classId"]: r for r in registry["classes"]}
    require(len(prior) == len(registry["classes"]) == len(view["models"]) == 7
            and prior.keys() == {m["model"] for m in view["models"]}, "different models")
    models = []
    for m in view["models"]:
        row = prior[m["model"]]
        require(all(row[k] == m[k] for k in ("registeredTirInventoryRoot", "containerBinding"))
                and m["miningAuthorized"] is False, "different registration or authorization")
        models.append(dict(model=m["model"], name=row["label"], recoveryOnly=row["base"],
                           hasTir=m["registeredTirInventoryRoot"] is not None, bound=m["containerBinding"] is not None,
                           activeRegistrant=m["activeContainerRegistrantBond"] is not None, miningAuthorized=False))
    return dict(report, models=models, selectedDaa=head["daa"], admissionDigest=fingerprint(view),
                authorityEnrolled=False, priorRegistryDaa=registry["checkpoint"]["daa"])


if __name__ == "__main__":
    base = Path(__file__).resolve().parents[2]
    registry = json.loads((base/"docs/evidence/palw/devnet-seven-1216/registry.json").read_bytes())
    samples = [load(Path(sys.argv[1]), s) for s in ("1797548844807868000", "1797548962589220000")]
    print(json.dumps(with_models(*samples, json.loads(Path(sys.argv[2]).read_bytes()), registry), indent=2))
