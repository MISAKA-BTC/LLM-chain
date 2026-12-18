"""Recheck the pre-enrollment public class records against a selected child.
This diagnostic covers the seven classes at the recorded pre-MAD2 checkpoint.
It never derives a future boundary or emits an enrollment transaction.
"""
import gzip
from hashlib import blake2b
import json
from pathlib import Path
import sys

from testnet12_build_history import checkpoint
from testnet12_parent46 import ROOT_OFFSETS, check_parent, class_inventory, header_bytes, keyed, sized
from testnet12_public_fence_preflight import IDENTITY, history_counts, require
from testnet12_registrant_observation import BASE, REFERENCE, digest, summarize


def genesis_rows():
    folder = Path(__file__).resolve().parents[2] / "consensus/core/src/config/class-manifests"
    genesis = {BASE: "bcf2d9eb7357bd6c267df2df6588393ca71c67d7c802903ca7031948303c793d"
                     "cb78bfe26488f52d0393be08e0cc0777b080e2dce9355d3576036b734545b8df"}
    for width in ("2m", "8k"):
        path = folder / f"qwen25-1.5b-a16-{width}.palwmanifest"
        row, = json.loads(path.read_bytes())["classes"]
        genesis[row["class_id"]] = row["inventory_root"]
    require(len(genesis) == 3, "unexpected initial model set")
    return genesis


def registered_key(bonds, state, key, registrant):
    pairs = [(bytes(r["key"]), bytes(r["value"])) for r in bonds["rows"]]
    require(bonds["collection"] == "bonds" and len(dict(pairs)) == len(pairs)
            and all(len(k) == 68 for k, _ in pairs), "invalid bond collection")
    raw = sized(b"bonds") + len(pairs).to_bytes(8, "little") + b"".join(sized(k)+sized(v) for k, v in pairs)
    require(keyed(b"misaka-palw/state-v2/collection/v1", raw) == state[2:66], "bond root")
    point = key[:64].hex() + ":" + str(int.from_bytes(key[64:], "little"))
    value = dict(pairs).get(key, b"")
    require(len(key) == 68 and digest(point) == registrant["activeBondSha256"] and len(value) == 2753
            and int.from_bytes(value[:4], "little") == 2592, "different registrant bond")
    payload = blake2b(value[4:2596], key=b"kaspa-pq-v2/address/mldsa87").hexdigest()
    require(digest(payload) == registrant["publicKeyDigestSha256"], "different registrant key")


def classify(ref, value, genesis):
    model = ref["classId"]
    require(value[:64].hex() == ref["artifactRoot"] and value[72] == 1, "wrong class or rule")
    if model in genesis:
        require(value[:64].hex() == genesis[model], "genesis manifest mismatch")
    # PalwClassStateV2 in the recorded profile. Only Active and Dormant occur here.
    offset = {0: 82, 3: 90}.get(value[81])
    require(offset and value[-1] in (0, 1), "unexpected class status or flag")
    daa = int.from_bytes(value[offset:offset+8], "little")
    bonded = value[offset+8]
    require(daa == ref["registeredDaa"] and bonded in (0, 1) and len(value) == offset+10+68*bonded
            and (model in genesis) == (daa == 0) == (bonded == 0), "registration route mismatch")
    return dict(name=ref["label"], model=model, registeredDaa=daa, genesis=model in genesis,
                registeredBond=bool(bonded), separateDecisionRequired=bool(bonded)), value[offset+9:-1]


def replay(views, samples):
    snapshot = summarize(views)
    require(len(samples) == len(views) and [s["who"] for s in samples] == [v["who"] for v in views]
            and all(all(s["who"][k] == x for k, x in IDENTITY.items()) for s in samples), "wrong peers")
    require(snapshot["authorityEnrolled"] is False and snapshot["commonAdmissionActive"] is True
            and all(r["miningAuthorized"] is r["marketExists"] is False for r in snapshot["models"]),
            "unexpected admission state")
    head = samples[0]
    for name in ("parent", "child"):
        block = head[name]
        h = block["header"]
        require(keyed(b"BlockHash64", header_bytes(h, False, heartbeat=True)).hex() == h["hash"], "header hash")
        for sample in samples:
            current = sample[name]
            v = current["verboseData"]
            require(current["header"] == h and v["isChainBlock"] is True and v["blockKind"] == "LEGACY_HEARTBEAT"
                    and v["hash"] == h["hash"] and v["selectedParentHash"] in h["parentsByLevel"][0]
                    and checkpoint(current) == checkpoint(block), "different selected block")
    p, c = checkpoint(head["parent"]), checkpoint(head["child"])
    require(all(snapshot["point"][k] == v for k, v in p.items()) and c["parent"] == p["block"]
            and c["blue"] > p["blue"] and c["daa"] >= p["daa"], "unlinked selection")
    proofs = head["proofs"]
    aux = proofs["kernel-aux-v32"]
    state = bytes(aux["statePreimage"])
    require(all(s["proofs"] == proofs for s in samples) and all(
        v["available"] is True and v["header"] == head["child"]["header"] and v["blockHash"] == c["block"]
        and bytes(v["statePreimage"]) == state for v in proofs.values()), "different state")
    roots = {k: state[i:i+64].hex() for k, i in ROOT_OFFSETS.items()}
    refs = json.loads(REFERENCE.read_bytes())["classes"]
    ids = [x["classId"] for x in refs]
    require(ids == [m["model"] for m in snapshot["models"]] and len(set(ids)) == 7, "unexpected models")
    meta = dict(daa=c["daa"], root=c["palwCommitment"], aux=roots["aux"], work=[355649611200]*2, onChain=True)
    check_parent(aux, c["block"], meta, roots, ids, True)
    table = {bytes(r["key"][5:]): bytes(r["value"]) for r in aux["rows"] if r["key"][0] == 212}
    require(history_counts(table) == history_counts({}), "unexpected committee history")
    inventory = class_inventory(proofs["classes"], roots)
    genesis, routes = genesis_rows(), []
    require(set(genesis) <= set(ids) and len(inventory) == 7, "wrong genesis list")
    registrant = snapshot["registrant"]
    for ref in refs:
        model = ref["classId"]
        result, key = classify(ref, inventory[model], genesis)
        require(all(prefix + bytes.fromhex(model) not in table for prefix in
                    (b"n", b"PALW/whole-market/pending/", b"PALW/whole-market/active/")), "existing market or migration")
        if ref["label"] == "SmolLM2-135M":
            require(registrant["model"] == model, "unexpected registrant")
            registered_key(proofs["bonds"], state, key, registrant)
        routes.append(result)
    return dict(parent=p, child=c, peers=len(samples), observationSha256=digest(snapshot), classes=routes,
                collectionSizes={k: len(v["rows"]) for k, v in proofs.items()}, registrantBondAndKeyMatched=True,
                noMarketOrMigrationRows=True, enrollmentEligibilityProven=False, activationAuthorized=False)


if __name__ == "__main__":
    with gzip.open(sys.argv[2]) as stream:
        print(json.dumps(replay(json.loads(Path(sys.argv[1]).read_bytes()), json.load(stream)), indent=2))
