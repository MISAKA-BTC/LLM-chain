"""Validate one pre-enrollment T12 template capture and replay remote miner predicates offline."""
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys

from testnet12_blue_merges import E, ROOT, read
from testnet12_public_fence_preflight import IDENTITY, digest64, require, uint, unique_object
from testnet12_registrant_observation import digest


def collect_aligned(peers, bond, pay_address):
    """Start the read-only template survey only after every peer is pinned.

    Actual start/end times are retained. A slow RPC, publication, or missing
    template must not turn into a synthetic overlapping observation.
    """
    from concurrent.futures import ThreadPoolExecutor
    import time
    from testnet12_paid_producer import _pin
    from testnet12_public_fence_observe import admission_read

    require(len(peers) in (3, 4) and len({id(peer) for peer in peers}) == len(peers), "distinct clients required")
    tx, index = bond.split(":")
    models = read(ROOT/"devnet-seven-1216/registry.json")["classes"]
    keys = [m["classId"] for m in sorted(models, key=lambda m: m["label"] != "PALW-BASE-0")]

    def sample(peer, before):
        who, cp, parents = before
        start = time.time_ns()
        template = peer.call("getBlockTemplate", dict(payAddress=pay_address, extraData=[]))
        data = []
        for key in keys:
            facts = peer.call("getPalwProducerFacts", dict(withBond=True, bondTransactionId=tx,
                                                           bondIndex=int(index), classId=key))
            facts = {k: v for k, v in facts.items() if k not in ("palwRetentionDir", "lockedBondOutpoints")}
            data.append(dict(model=key, facts=facts, admission=admission_read(peer, key)))
        end = time.time_ns()
        return dict(who=who, cp=cp, parents=parents, start=start, end=end, data=data,
                    stable=_pin(peer) == before, synced=template["isSynced"], header=template["block"]["header"], bond=bond)

    with ThreadPoolExecutor(len(peers)) as pool:
        initial = list(pool.map(_pin, peers))
        return list(pool.map(sample, peers, initial))


def check(rows):
    require(len(rows) in (3, 4) and len(set(r["who"]["peer"] for r in rows)) == len(rows)
            and max(r["start"] for r in rows) < min(r["end"] for r in rows), "missing overlapping peer observations")
    models = {m["classId"]: m["label"] for m in read(ROOT/"devnet-seven-1216/registry.json")["classes"]}
    routes = read(E/"submission-routes-303.json")["groups"]
    bond, = [v["bond"] for v in routes if v["bond"].startswith("e3469ff8") and models[v["model"]] == "PALW-BASE-0"]
    cp = rows[0]["cp"]
    require(digest64(cp["block"]) and all(uint(cp[k]) for k in ("daa", "virtualDaa", "blue"))
            and cp["nowDaa"] == max(cp["daa"]+1, cp["virtualDaa"]) and cp["virtualDaa"] >= cp["daa"], "wrong clocks")
    for r in rows:
        h = r["header"]
        require(r["stable"] is r["synced"] is True and r["who"]["peer"] and r["start"] < r["end"]
                and all(r["who"][k] == v for k, v in IDENTITY.items()), "unstable or foreign peer")
        require(r["cp"] == cp and r["bond"] == bond and r["parents"] == rows[0]["parents"]
                and cp["block"] in r["parents"] and len(set(r["parents"])) == len(r["parents"])
                and sorted(h["parentsByLevel"][0]) == sorted(r["parents"]), "different parent set")
        require(h["daaScore"] == cp["virtualDaa"] and h["blueScore"] == rows[0]["header"]["blueScore"] > cp["blue"],
                "wrong candidate")
        require(len(r["data"]) == len(models) == 7 and {v["model"] for v in r["data"]} == set(models)
                and r["data"] == rows[0]["data"], "different producer responses")
        for v in r["data"]:
            f, a = v["facts"], v["admission"]
            require(f["chainPoint"] == cp["block"] == a["selectedBlock"] and a["selectedDaa"] == cp["daa"]
                    and f["daaScore"] == h["daaScore"] and a["nowDaa"] == cp["nowDaa"]
                    and f["classId"] == v["model"] == a["model"]["model"]
                    and f["available"] is f["bondKnown"] is True
                    and f["bondRegisteredPubkey"] == rows[0]["data"][0]["facts"]["bondRegisteredPubkey"]
                    and len(f["bondRegisteredPubkey"]) == 5184
                    and f["isBaseClass"] is (models[v["model"]] == "PALW-BASE-0")
                    and a["authorityEnrolled"] is a["model"]["miningAuthorized"] is False
                    and "MAD2 authority is not enrolled at the selected parent" in f["notReadyReason"], "wrong authorization")
    return dict(peers=len(rows), point=cp, candidateBlue=rows[0]["header"]["blueScore"], candidateDaa=cp["virtualDaa"],
                directParents=len(rows[0]["parents"]), parentsSha256=digest(sorted(rows[0]["parents"])),
                bond=bond, responses=7*len(rows), enrolled=False, miningAuthorized=0)


def review(binary, capture):
    rows = read(capture)
    result = check(rows)
    raw = subprocess.check_output([str(binary)], input=json.dumps(rows).encode())
    checks = json.loads(raw, object_pairs_hook=unique_object)
    require(len(checks) == 7 and len({m["templateDigest"] for m in checks}) == 7
            and [m["model"] for m in checks] == [m["model"] for m in rows[0]["data"]]
            and all(digest64(m["templateDigest"]) and m["observedHold"] is True
                    and m["singleDenialControls"] == len(rows) for m in checks), "wrong native checks")
    return dict(result, checks=checks, captureSha256=sha256(capture.read_bytes()).hexdigest(),
                auditSha256=sha256(binary.read_bytes()).hexdigest(), submitted=False, producerHostIdentified=False)


if __name__ == "__main__":
    print(json.dumps(review(*map(Path, sys.argv[1:])), indent=2))
