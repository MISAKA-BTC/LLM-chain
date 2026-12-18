"""Locate missed TB1 cuts on a verified Testnet12 trace. Never infer a producer host."""
from bisect import bisect_left
from collections import Counter
import gzip
from hashlib import sha256
import json
from pathlib import Path
import sys

from testnet12_blue_merges import BEAT, E, ROOT, classify, page_data, read, verify
from testnet12_public_fence_preflight import require
from testnet12_registrant_observation import digest
from testnet12_submission_routes import UNITS, attempts, events, inventory
from testnet12_tb1_history import samples


def gap_at(trace, scores, blocks, score):
    i = bisect_left(scores, score)
    require(0 < i < len(trace), "cut outside observed trace")
    if scores[i] == score:
        return None
    head, parent = trace[i][0], trace[i-1][0]
    blues = blocks[head]["mergeSetBluesHashes"]
    require(blues and blues[0] == parent == blocks[head]["selectedParentHash"]
            and len(blues) == scores[i]-scores[i-1] and len(set(blues)) == len(blues), "unexplained Blue jump")
    labels = set()
    for k in blues[1:]:
        b = blocks[k]
        require(b["isChainBlock"] is False, "selected block cannot fill a gap")
        if b["blockKind"] == BEAT:
            labels.add(BEAT)
        else:
            raw = bytes(b["header"]["palwCommitment"])
            require(len(raw) >= 266, "short attempt")
            labels.add(f'{b["blockKind"]}/{raw[198:262].hex()}:{int.from_bytes(raw[262:266], "little")}')
    # A jump spans an edge, not individually ordered missing heights. Keep
    # mixed edges together instead of choosing any single producer.
    return head, tuple(sorted(labels))


def first_missing(trace, blocks, offsets, start, count):
    scores = [r[1] for r in trace]
    require(all(a < b for a, b in zip(scores, scores[1:])) and offsets
            and min(offsets) > 0 and 0 <= start <= len(trace) and 0 <= count <= len(trace)-start, "bad trace window")
    at, merges, heads = Counter(), Counter(), set()
    witnesses = []
    for key, base, _, _ in trace[start:start+count]:
        require(base + max(offsets) <= scores[-1], "partial suffix")
        for offset in sorted(offsets):
            edge = gap_at(trace, scores, blocks, base + offset)
            if edge is None:
                continue
            head, labels = edge
            heads.add(head)
            at[offset] += 1
            merges[labels] += 1
            witnesses.append([key, base + offset, head, list(labels)])
            break
    return dict(starts=count, exactAll=count-len(witnesses), distinctJumpEdges=len(heads),
                firstMissing=[dict(blueOffset=k, count=at[k]) for k in sorted(at)],
                edgeGroups=[dict(labels=list(k), count=n) for k, n in sorted(merges.items())],
                witnessSha256=digest(witnesses))


def route_counts(records, logs):
    require(records and len(logs) == 3, "missing attempt or service")
    return dict(attempts=len(records),
                services={unit: dict(Counter(tag for key in records for tag in marks.get(key, ())))
                          for unit, marks in logs.items()},
                allDenied=sum(all("selectedMergeDenied" in marks.get(key, ()) for marks in logs.values())
                              for key in records),
                localProducer=sum(any("producer" in marks.get(key, ()) for marks in logs.values())
                                  for key in records))


def routes(combined, joint, more, peers, suffix, journals, views):
    live = read(views)
    cp, holders, _, retained = inventory(live)
    require([v["who"] for v in live] == [p["who"] for p in peers] and cp["daa"] >= more[-1][2],
            "different peers or early inventory")
    heads = {row[0] for row in more[1:]}
    records = {k: r for k, r in attempts(combined, joint, holders, retained).items() if r["child"] in heads}
    require(len(records) == suffix["signedAttempts"], "missing extension attempts")
    logs, pins = {}, {}
    for i in (0, 1, 3):
        path = journals/f"journal{i}.txt.gz"
        pins[UNITS[i]] = sha256(path.read_bytes()).hexdigest()
        with gzip.open(path, "rt") as stream:
            logs[UNITS[i]] = events(stream, records)
    return dict(**route_counts(records, logs), inventoryDaa=cp["daa"], inventoryBlock=cp["block"],
                viewsSha256=digest(live), journalSha256=pins)


def review(history, folder, capture, extension=None, journals=None, views=None):
    require((journals is None and views is None) or all((extension, journals, views)), "incomplete log inputs")
    proof = verify(folder, history, capture)
    clocks = read(E/"tb1-close-diagnostics-306.json")
    require(proof == read(E/"blue-merges-302.json") and clocks["traceSha256"] == proof["traceSha256"], "different history")
    peers = [read(history/f"time{i}.json.gz") for i in (0, 1, 3)]
    trace = samples(peers, read(E/"shared-301.json")["captures"][-1]["point"])[::-1]
    blocks = page_data(folder/"0", peers[0]["who"], trace)
    route = read(E/"ordinary-deployed-31560.json")
    stop = read(E/"linux-start-286.json")["after3"]
    positions = {k: i for i, (k, _, _, _) in enumerate(trace)}
    update_ix, stop_ix = positions[route["afterBlock"]], positions[stop["block"]]
    require(0 < update_ix < stop_ix and trace[update_ix][2] == route["afterDaa"]
            and trace[stop_ix][2] == stop["daa"], "different observation boundaries")
    base = read(E/"tb1-paid-clock-304.json")["results"]["paidPreview"]["rounds"]
    require(clocks["wide"] == {k: dict(v, vssAndFreezeBlue=[2*x for x in v["vssAndFreezeBlue"]])
                               for k, v in base.items()}, "unexpected schedule changes")
    checks = {}
    for name, rounds in (("existing", base), ("doubleBlue", clocks["wide"])):
        offsets = {n for v in rounds.values() for n in v["vssAndFreezeBlue"]}
        horizon = max(v["deadlineExclusiveDaa"] for v in rounds.values())
        n = sum(blue + max(offsets) <= trace[-1][1] and daa + horizon <= trace[-1][2] for _, blue, daa, _ in trace)
        all_cuts = first_missing(trace, blocks, offsets, 0, n)
        require(n == clocks[name]["complete"] and n-all_cuts["exactAll"] == clocks[name]["firstHold"].get("skippedBlue", 0),
                "first missing cut count differs")
        result = dict(allCuts=all_cuts, lastCompleteStartDaa=trace[n-1][2] if n else None)
        # Only count starts with a full PANEL preparation suffix. Later
        # phases can be outside this segment and are not credited.
        prep = set(rounds["PANEL"]["vssAndFreezeBlue"][:5])
        for label, begin in [("afterUpdate", update_ix), ("afterStop", stop_ix)]:
            eligible = sum(row[1]+max(prep) <= trace[-1][1] for row in trace[begin:])
            result[label] = first_missing(trace, blocks, prep, begin, eligible)
        checks[name] = result
    result = dict(traceSha256=proof["traceSha256"], mergeSetsSha256=proof["mergeSetsSha256"],
                  updateDaa=route["afterDaa"], stopDaa=stop["daa"], throughDaa=trace[-1][2],
                  suffixScope="PANEL first five cuts only, overlapping starts", schedules=checks,
                  hostIdentified=False, actualRecovery=False)
    if extension is not None:
        more = read(extension/"trace.json")
        require(more and more[0] == trace[-1] and len(more) > 1
                and all(a[1] < b[1] and a[2] <= b[2] for a, b in zip(more, more[1:])),
                "extension does not continue this trace")
        merged = page_data(extension/"0", peers[0]["who"], more)
        for node, peer in zip((1, 3), peers[1:], strict=True):
            require(page_data(extension/str(node), peer["who"], more) == merged, "different extension")
        require(all(blocks[k] == merged[k] for k in blocks.keys() & merged.keys()), "changed overlap")
        # Recheck signatures and uniqueness across the join, not just per page.
        joint = trace + more[1:]
        facts = {f["bond"]: f for f in read(capture)[0]["data"]["facts"]}
        models = {m["classId"]: m for m in read(ROOT/"devnet-seven-1216/registry.json")["classes"]}
        combined = blocks | merged
        classify(combined, joint, facts, models, stop["blue"])
        suffix = classify(merged, more, facts, models, stop["blue"])
        after = joint[stop_ix:]
        checks = {}
        for name, rounds in (("existing", base), ("doubleBlue", clocks["wide"])):
            cuts = set(rounds["PANEL"]["vssAndFreezeBlue"][:5])
            n = sum(row[1] + max(cuts) <= after[-1][1] for row in after)
            checks[name] = first_missing(after, combined, cuts, 0, n)
        result["extension"] = dict(firstDaa=more[0][2], lastDaa=more[-1][2], lastBlue=more[-1][1],
                                   registeredKeyReference=proof["registeredKeyReference"], traceSha256=digest(more),
                                   peers=3, additionalMerges=suffix, panelFromStop=checks)
        if journals is not None:
            result["extension"]["routes"] = routes(combined, joint, more, peers, suffix, journals, views)
    return result


if __name__ == "__main__":
    print(json.dumps(review(*map(Path, sys.argv[1:])), sort_keys=True, indent=2))
