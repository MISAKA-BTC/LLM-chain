"""Explain the 961-header TB1 trace with the selected nodes' GHOSTDAG merges.

Compare public attempt witnesses with the registered keys at the LAST parent.
A blue merge is not PALW credit or evidence of the host running the signer.
"""
from collections import Counter, defaultdict
import gzip
import json
from pathlib import Path
import sys

from testnet12_parent46 import header_bytes, job_ticket, keyed
from testnet12_parent46_signatures import attempt_id, verify_witness
from testnet12_public_fence_preflight import digest64, require, unique_object
from testnet12_registrant_observation import digest
from testnet12_tb1_history import samples

ROOT = Path(__file__).resolve().parents[2] / "docs/evidence/palw"
E = ROOT / "testnet12-fence-30835-rc1"
BEAT = "LEGACY_HEARTBEAT"


def read(path):
    with (gzip.open if path.suffix == ".gz" else open)(path, "rt") as f:
        return json.load(f, object_pairs_hook=unique_object)


def projection(b):
    h, v = b["header"], b["verboseData"]
    require(h["hash"] == v["hash"] and h["blueScore"] == v["blueScore"]
            and v["isHeaderOnly"] is False and v["selectedParentHash"] in h["parentsByLevel"][0],
            "invalid GHOSTDAG header")
    return dict(header=h, **{k: v[k] for k in ("isChainBlock", "selectedParentHash", "mergeSetBluesHashes",
                                              "mergeSetRedsHashes", "blockKind")})


def page_data(folder, identity, trace):
    require(read(folder / "verified.json") == identity, "different peer or import epoch")
    blocks = {}
    cursor = 0
    route = [x[0] for x in trace]
    selected = set(route)
    while cursor < len(trace)-1:
        record = read(folder / f"p{cursor:04d}.json.gz")
        require(record["peer"] == identity, "wrong page source")
        page = record["page"]
        hashes = page["blockHashes"]
        require(hashes[0] == route[cursor] and len(hashes) == len(set(hashes)), "page overlap")
        chain = []
        for key, block in zip(hashes, page["blocks"], strict=True):
            info = projection(block)
            require(key == info["header"]["hash"] and digest64(key)
                    and info["isChainBlock"] is (key in selected), "different selection")
            require(blocks.setdefault(key, info) == info, "inconsistent duplicate")
            if key in selected:
                chain.append(key)
            # Skip the sink anticone and later blocks on the final page.
            if key == route[-1]:
                break
        require(len(chain) > 1 and route[cursor:cursor+len(chain)] == chain, "incomplete selected page")
        cursor += len(chain)-1
    return blocks


def validate_header(k, b, facts, models):
    h = b["header"]
    beat = b["blockKind"] == BEAT
    require(keyed(b"BlockHash64", header_bytes(h, False, heartbeat=beat)).hex() == k == h["hash"], "header changed")
    if beat:
        return BEAT, None, None
    raw = bytes(h["palwCommitment"])
    job_ticket(h)
    model = raw[134:198].hex()
    row = models[model]
    require(b["blockKind"] == ("FALLBACK" if row["base"] else "REAL")
            and raw[2926:2990].hex() == row["artifactRoot"], "different attempt model")
    bond = f"{raw[198:262].hex()}:{int.from_bytes(raw[262:266], 'little')}"
    require(digest(raw[270:2862].hex()) == facts[bond]["keyDigest"]
            and raw[2862:2926].hex() == facts[bond]["bondOperatorId"], "different endpoint identity")
    claim = attempt_id(raw[4:3266]).hex()
    verify_witness(raw, raw[270:2862].hex(), claim, model, bond)
    return row["label"], bond, claim


def classify(blocks, trace, facts, models, boundary, *, quarantined_red=frozenset()):
    # A wire-verified red heartbeat can lack a PALW commitment. Record
    # its position only. Never let it stand for a valid parent, attempt
    # or opening. The normal header-only classifier stays strict.
    seen_quarantine = set()
    used = set()
    selected = {x[0] for x in trace}
    segments = defaultdict(Counter)
    by_owner = defaultdict(Counter)
    claims = set()
    accounted = []
    side_by_period = defaultdict(Counter)
    for key, blue, daa, timestamp in trace:
        b = blocks[key]
        h = b["header"]
        require([h["blueScore"], h["daaScore"], h["timestamp"]] == [blue, daa, timestamp]
                and b["isChainBlock"] and b["blockKind"] == BEAT, "unexpected selected header")
        validate_header(key, b, facts, models)
    for parent, child in zip(trace, trace[1:]):
        k, prev = parent[:2]
        head, blue = child[:2]
        selected_child = blocks[head]
        group = "fromStopObservation" if prev >= boundary else "earlier"
        s = segments[group]
        s["edges"] += 1
        s["blueDelta"] += blue-prev
        blues = selected_child["mergeSetBluesHashes"]
        reds = selected_child["mergeSetRedsHashes"]
        require(k == selected_child["selectedParentHash"] == blues[0]
                and len(blues) == blue-prev and len(set(blues+reds)) == len(blues)+len(reds), "wrong merge sets")
        info = [head, k, blues, reds]
        accounted.append(info)
        for color, hashes in (("blue", blues[1:]), ("red", reds)):
            for key in hashes:
                require(key not in used and key not in selected and blocks[key]["isChainBlock"] is False, "reused side block")
                used.add(key)
                b = blocks[key]
                if key in quarantined_red:
                    require(color == "red" and b["blockKind"] == BEAT and b["header"]["palwStateRoot"] == "0"*128
                            and b["header"]["palwCommitment"] == [], "unexpected quarantined side")
                    seen_quarantine.add(key)
                    name, bond, claim = "UNCOMMITTED_RED_HEARTBEAT", None, None
                else:
                    name, bond, claim = validate_header(key, b, facts, models)
                if claim is not None:
                    require(claim not in claims, "repeated attempt")
                    claims.add(claim)
                counts = by_owner[name, bond]
                counts[color] += 1
                side_by_period[name, bond][group+"."+color] += 1
                s[color + "." + b["blockKind"]] += 1
                if b["selectedParentHash"] == blocks[k]["selectedParentHash"]:
                    counts[color + "SharesParentWithSelectedParent"] += 1
                if key in selected_child["header"]["parentsByLevel"][0]:
                    counts[color + "DirectParent"] += 1
    require(seen_quarantine == quarantined_red, "unused or selected quarantine")
    require(sum(s["blueDelta"] - s["edges"] for s in segments.values())
            == sum(c["blue"] for c in by_owner.values()) == trace[-1][1]-trace[0][1]-len(trace)+1, "unexplained gaps")
    return dict(sideBlocks=len(used), signedAttempts=len(claims), attemptsSha256=digest(sorted(claims)),
                mergeSetsSha256=digest(accounted), segments=dict(segments), groups=[
                    dict(model=m, bond=b, byPeriod=dict(side_by_period[m,b]), **stats) for (m, b), stats in sorted(by_owner.items())])


def verify(base, history, capture):
    prior = read(E / "shared-301.json")["captures"][-1]
    last = prior["point"]
    observed = [read(history / f"time{i}.json.gz") for i in (0, 1, 3)]
    newest = samples(observed, last)
    trace = newest[::-1]
    require(digest(newest) == read(E / "shared-timing-301.json")["traceSha256"], "different timing capture")
    pin = read(E / "linux-start-286.json")["after3"]
    require([pin["block"], pin["blue"], pin["daa"]] in [x[:3] for x in trace], "missing stop observation")
    views = read(capture)
    require(digest(views) == prior["rpcSha256"] and all(v["data"] == views[0]["data"] for v in views)
            and views[0]["data"]["cp"] == last, "unverified reference keys")
    facts = {f["bond"]: f for f in views[0]["data"]["facts"]}
    models = {m["classId"]: m for m in read(ROOT / "devnet-seven-1216/registry.json")["classes"]}
    common = None
    for node, source in zip((0, 1, 3), observed, strict=True):
        blocks = page_data(base/str(node), source["who"], trace)
        if common is None:
            common = blocks
        else:
            require(common == blocks, "peer disagreement on headers, colors or ancestry")
    result = classify(common, trace, facts, models, pin["blue"])
    return dict(peers=len(observed), firstDaa=trace[0][2], lastDaa=last["daa"], traceSha256=digest(newest),
                selectedHeartbeats=len(trace), boundaryBlue=pin["blue"], registeredKeyReference=last["block"],
                originHostDetermined=False, workCreditChecked=False, **result)


if __name__ == "__main__":
    print(json.dumps(verify(*map(Path, sys.argv[1:])), indent=2))
