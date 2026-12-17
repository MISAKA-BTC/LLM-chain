"""Read-only T12 archive triage. A positive sample cannot prove history coverage.

Use a child-authenticated accounting point and fixed selected historical hashes.
An unavailable transaction vector must never be counted as an empty market.
"""
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
from hashlib import sha256

from testnet12_public_fence_preflight import IDENTITY, digest64, require, snapshot, uint
from testnet12_pq_prepare import encoded


def sample(rpc, block):
    require(digest64(block), "invalid sample id")
    data = rpc.call("getBlock", dict(hash=block, includeTransactions=False))["block"]
    h, v = data["header"], data["verboseData"]
    require(h["hash"] == v["hash"] == block and v["isChainBlock"] is True, "not the selected block")
    daa, blue = h["daaScore"], h["blueScore"]
    require(uint(daa) and uint(blue) and uint(v["blueScore"]) and blue == v["blueScore"], "invalid scores")
    parent = v["selectedParentHash"]
    if block == IDENTITY["genesis"]:
        require(daa == blue == 0 and not h["parentsByLevel"], "invalid genesis")
        parent = None
    else:
        require(digest64(parent) and parent != block and parent in h["parentsByLevel"][0], "invalid selected parent")
    # With includeTransactions=false the transactions array is intentionally empty.
    ids, header_only = v["transactionIds"], v["isHeaderOnly"]
    require(type(header_only) is bool and type(ids) is list and all(map(digest64, ids))
            and len(set(ids)) == len(ids) and not (header_only and ids), "invalid body projection")
    mode = "headerOnly" if header_only else "idsObserved" if ids else "noTransactionIds"
    return dict(block=block, parent=parent, blue=blue, daa=daa, headerSha256=sha256(encoded(h)).hexdigest(),
                palwCommitment=h["palwStateRoot"], utxoCommitment=h["utxoCommitment"],
                projection=mode, count=len(ids), idsSha256=sha256(encoded(ids)).hexdigest())


def member(rpc, peers):
    info, node = rpc.call("getInfo"), rpc.call("getPalwNodeStatus")
    key, epoch = info["p2pId"], node["importSessionEpoch"]
    require(info["isSynced"] is True and key in peers and uint(epoch) and peers[key] == epoch
            and node["importSessionAvailable"] is True and node["pruningImportStable"] is True
            and node["importSessionPhase"] == ("legacy-stable" if epoch == 0 else "idle")
            and dict(genesis=node["genesisHash"], params=node["consensusParamsId"],
                     schedule=node["consensusScheduleId"]) == IDENTITY, "changed peer or import")
    return key, epoch


def edge(a, b):
    require(b["parent"] == a["block"] and b["blue"] > a["blue"] and b["daa"] >= a["daa"],
            "not adjacent selected blocks")


def observe(rpc, peers, origin, successor, older):
    cp = origin["checkpoint"]
    who = member(rpc, peers)
    anchor = sample(rpc, cp["block"])
    require(all(anchor[k] == cp[k] for k in ("parent", "blue", "daa", "palwCommitment", "utxoCommitment")),
            "anchor moved")
    child = sample(rpc, origin["postInventory"]["child"])
    edge(anchor, child)
    require(child["palwCommitment"] == origin["vestingRoot"], "wrong post-state root")
    genesis = sample(rpc, IDENTITY["genesis"])
    # Genesis can precede the retention root. Use an independently supplied
    # successor and check its selected parent on every node.
    first = sample(rpc, successor)
    edge(genesis, first)
    history = [sample(rpc, block) for block in older]
    for a, b in zip(history, history[1:]):
        edge(a, b)
    points = [genesis, first, *history, anchor]
    require(all(a["blue"] < b["blue"] and a["daa"] <= b["daa"] for a, b in zip(points, points[1:])),
            "unordered sample")
    require(sample(rpc, cp["block"]) == anchor and sample(rpc, child["block"]) == child
            and member(rpc, peers) == who, "unstable historical view")
    return who, points


def collect(clients, capture, origin, successor, older):
    """Pass clients in a stable local order and the original PQ capture and validated origin."""
    require(len(clients) == 4 and 1 <= len(older) <= 32, "expected four peers and a bounded historical interval")
    _, peers, _ = snapshot(capture["before"])
    require(snapshot(capture["after"])[1] == peers and
            all(encoded(capture[k]["checkpoint"]) == encoded(origin["checkpoint"]) for k in ("before", "after")),
            "capture mismatch")
    start = datetime.now(timezone.utc).isoformat()
    with ThreadPoolExecutor(4) as pool:
        answers = list(pool.map(lambda rpc: observe(rpc, peers, origin, successor, older), clients))
    require(dict(who for who, _ in answers) == peers, "duplicate observer")
    results = []
    for group in zip(*(rows for _, rows in answers), strict=True):
        first = group[0]
        keys = ("block", "parent", "blue", "daa", "headerSha256")
        require(all(all(row[k] == first[k] for k in keys) for row in group), "different selected headers")
        ids = {(row["idsSha256"], row["count"]) for row in group if row["projection"] == "idsObserved"}
        require(len(ids) <= 1, "inconsistent projected transaction IDs")
        digest, count = next(iter(ids), (None, None))
        results.append(dict({k: first[k] for k in keys}, peers=[r["projection"] for r in group],
                            idsSha256=digest, count=count))
    return dict(scope="selected_header_and_id_samples_only", started=start,
                ended=datetime.now(timezone.utc).isoformat(), captureSha256=origin["captureSha256"],
                postSha256=origin["postInventory"]["captureSha256"], samples=results,
                missingOnAll=[r["block"] for r in results if r["count"] is None],
                historyVerified=False, settlementVerified=False, activationAllowed=False)
