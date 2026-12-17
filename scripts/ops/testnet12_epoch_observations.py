"""Recompute allocation budget digests at the public epoch boundary and 240 later cuts.

Reads pinned, offline observations only. A stored child header commits to the
parent state. This reader neither executes that transition nor verifies a payout.
"""
import argparse
import base64
import gzip
from hashlib import blake2b, sha256
import json
from pathlib import Path

from testnet12_audit_fixtures import read_pinned, require

CARVE = 320_084_650_080  # Observed on this historical series only.
INDEX = "8ab5fb6fcf5b5d8e413a25a124cc1fe492c35eb82243ca31f016662fdcb86df8"
REFERENCE = "28569f9c0f6389cb8163c1392eeeadbd23d8cc2232f45c193340a1f5524afc22"
REPORTS = {
    "a.json": "c08d6538532ef5426cb02a5cc75f09fa4c1dc5333de4319f3bda5450b31a3983",
    "d.json": "17098be420833d7e45e3ade4070a5d4c538da438986064dc7701ce5cff2324ca",
    "past.json": "f23e52fcc7649465a45298120348fc34772add35d196fa149fec6c271370c525",
    "compare.json": "7b65276a34966fd50c802585c72960ccf2f99d0ec6a82bc108708eb762dc93b0",
}


def le(n):
    return n.to_bytes(8, "little")


def digest(body):
    return blake2b(le(len(body)) + body, key=b"misaka-palw/bond-budget/header/v1").digest()


def budget_root(preimage):
    marker = b"bond_budget/v1"
    require(preimage.count(marker) == 1, "ambiguous budget root")
    offset = preimage.index(marker) + len(marker)
    return preimage[offset:offset+64]


def budget_prefix(reference):
    raw = base64.b64decode(reference["carriage"], validate=True)
    preimage = bytes(reference["proof"]["statePreimage"])
    # Only use a serialized V1 allocation header authenticated by the recorded state preimage.
    candidates = []
    start = 0
    while (i := raw.find(le(29920), start)) >= 0:
        start = i + 1
        if i >= 83:
            header = raw[i-83:i+80]
            if len(header) == 163 and digest(header) == budget_root(preimage):
                candidates.append(header)
    require(len(candidates) == 1, "missing or ambiguous reference header")
    header, = candidates
    require(header[:10] == b"\x01\x00" + le(18400)
            and header[74:155] == b"\x01" + le(16) + le(29920) + bytes(64), "unexpected reference epoch")
    return header[:75]


def expected(prefix, index, first, count):
    return digest(prefix + le(index) + le(first) + bytes(64) + le(CARVE * count))


def boundary(prefix, a, d, past):
    def positions(source):
        return [{k: v for k, v in row.items() if k != "time"} for row in source["rows"]]

    rows = positions(a)
    require(len(rows) == 4 and rows == positions(d), "boundary observations disagree")
    require(len({r["point"] for r in rows} | {rows[-1]["child"]}) == 5, "repeated position")
    require(past["blocksPrior"] == 1440 and len(past["amounts"]) == 4, "boundary count mismatch")
    result = []
    for j, (daa, count) in enumerate([(29919, 1440), (29920, 1), (29920, 2), (29921, 3)]):
        row = rows[j]
        require(row["available"] is True and (row["j"], row["daa"], row["count"]) == (j, daa, count),
                "missing or changed epoch position")
        require(not j or rows[j-1]["child"] == row["point"], "disconnected selected path")
        epoch, first = (16, 29920) if j else (15, 29200)
        require(expected(prefix, epoch, first, count).hex() == row["budget"]
                and CARVE * count == past["amounts"][j], "budget digest mismatch")
        result.append(dict(point=row["point"], child=row["child"], reportedChildStateRoot=row["state"],
                           daa=daa, index=epoch, startDaa=first, sumA="0", accruedSompi=CARVE*count))
    return result


def inspect(root, reference):
    manifest = (root / "headers.sha256").read_bytes()
    require(sha256(manifest).hexdigest() == INDEX, "wrong observation manifest")
    hashes = {name: h for h, name in (line.split() for line in manifest.decode().splitlines())}

    def read(name):
        data = (root / "headers" / name).read_bytes()
        require(sha256(data).hexdigest() == hashes[name], "changed input " + name)
        return json.loads(gzip.decompress(data) if name.endswith(".gz") else data)

    source = reference.read_bytes()
    require(sha256(source).hexdigest() == REFERENCE, "wrong source")
    prefix = budget_prefix(json.loads(gzip.decompress(source)))
    a, d, past, summary = [read_pinned(root / name, h) for name, h in REPORTS.items()]
    edge = boundary(prefix, a, d, past)
    rows = read("coinbase25.gz")["rows"]
    path = [r[0] for r in rows]
    require(len(path) == len(set(path)) == 241 and past["first"] == path[0], "wrong heartbeat path")
    samples, sample_positions = {}, {}
    for label in "abcd":
        peer = read(f"epoch-{label}.json")
        require(peer["path"] == path, "different selected path")
        positions = {item[1] for item in peer["samples"]}
        require(len(positions) == len(peer["samples"]) and positions <= set(path[:-1]), "duplicate or foreign peer sample")
        sample_positions[label] = positions
        for sample in peer["samples"]:
            samples.setdefault(sample[1], []).append((sample[2], sample[5]))
    rpc = 0
    for j, row in enumerate(rows[:-1]):
        data = read(f"{j:03d}.gz")
        h = data["header"]
        raw = base64.b64decode(data["pre"], validate=True)
        require(data["point"] == row[0] and row[0] in h["parentsByLevel"][0] and h["hash"] == path[j+1]
                and h["daaScore"] == rows[j+1][1],
                "different parent or child")
        encoded = json.dumps(h, sort_keys=True, separators=(",", ":")).encode()
        require(sha256(encoded).hexdigest() == rows[j+1][2], "child header changed")
        require(blake2b(raw, key=b"misaka-palw/state-v2/state-root/v1").hexdigest() == h["palwStateRoot"],
                "child does not commit to recorded parent preimage")
        count = 1127 + j
        require(budget_root(raw) == expected(prefix, 16, 29920, count) and data["amount"] == CARVE*count,
                "selected position accrual mismatch")
        require(row[3:5] == ["LEGACY_HEARTBEAT", 0], "unexpected block kind or subsidy")
        if row[0] in samples:
            rpc += 1
            for daa, epoch in samples[row[0]]:
                require(daa == row[1] and epoch == dict(index=16, startDaa=29920, sumA="0", accruedSompi=CARVE*count),
                        "different RPC allocation")
    observed = dict(points=len(rows)-1, ties=sum(x[1] == y[1] for x, y in zip(rows[:-2], rows[1:-1])),
                    rpc=rpc, withOutputs=sum(x[5] > 0 for x in rows[:-1]),
                    outputCount=sum(x[5] for x in rows[:-1]), outputSum=sum(x[6] for x in rows[:-1]))
    require(all(summary[k] == v for k, v in observed.items()), "different output accounting")
    observed.update(rpcAllFour=len(set.intersection(*sample_positions.values())),
                    rpcByPeer={label: len(points) for label, points in sample_positions.items()})
    return dict(boundary=edge, boundaryStateRootsRecomputed=False, laterStateRootsRecomputed=240,
                unobservedAccrualCounts=[4, 1126], laterHeartbeatCuts=observed, selfSubsidySompi=0,
                firstAccruedSompi=1127*CARVE, lastAccruedSompi=1366*CARVE,
                settlement="undetermined", reorgVerified=False, ibdVerified=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("reference", type=Path)
    args = parser.parse_args()
    print(json.dumps(inspect(args.root, args.reference), sort_keys=True))
