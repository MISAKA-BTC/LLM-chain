"""Correlate journal observations with an independently checked public DAG.

A refused work item can still be in a selected block's blue merge set.
Use each (source, target) pair, not the last color seen for a source.
"""
from collections import Counter
import re

from testnet12_blue_merges import require, digest
from testnet12_work_refusals import H, DROP, WORK

BEAT = re.compile(r"\[palw-heartbeat-miner\] heartbeat #\d+ " + H + r"\b")


def observations(log, base):
    drops, own, merges, beats = [], [], {}, set()
    carriers = set()
    for line in log.splitlines():
        if "is disqualified from virtual chain" in line:
            m = DROP.search(line)
            require(m and m[2] == base, "unexpected rejection")
            drops.append(m.groups())
        if "heartbeat #" in line:
            m = BEAT.search(line)
            require(m, "malformed heartbeat")
            # The optional carrier count and the slot decision share a
            # beat number and hash. Only the latter is a role observation.
            if re.match(r" carries [1-9]\d* lifecycle carrier", line[m.end():]):
                require(m[1] not in carriers, "repeated carrier observation")
                carriers.add(m[1])
            else:
                require(m[1] not in beats, "repeated heartbeat")
                beats.add(m[1])
        if "work refused scope=candidate" not in line:
            continue
        m = WORK.search(line)
        require(m and m[8] == base, "unexpected class or refusal")
        kind, origin, src, color, target, parent, daa, model = m.groups()
        if kind == "own":
            require(src == target and color == "self" and origin == "own-block", "unexpected own record")
            own.append((src, model, parent, daa))
        else:
            require(src != target and color != "self" and origin == "merge" and (src, target) not in merges,
                    "ambiguous merge")
            merges[src, target] = (color, parent, int(daa))
    require(carriers <= beats, "carrier without role observation")
    require(Counter(drops) == Counter(own) and len({k for k, *_ in own}) == len(own), "unpaired or repeated refusal")
    return {k: (parent, int(daa)) for k, _, parent, daa in own}, merges, beats


def compare(log, base, blocks, trace):
    """Inputs are a journal slice and the checked page_data and trace for a window inside it."""
    own, merges, beats = observations(log, base)
    selected = {r[0] for r in trace}
    require(not selected.intersection(own) and not beats.intersection(own), "own refusal attributed to heartbeat")
    for key in own.keys() & blocks.keys():
        require((blocks[key]["selectedParentHash"], blocks[key]["header"]["daaScore"]) == own[key]
                and blocks[key]["blockKind"] == "FALLBACK",
                "different own candidate")
    pairs = {}
    for key, *_ in trace[1:]:
        child = blocks[key]
        for color, group in (("blue", child["mergeSetBluesHashes"][1:]), ("genuine-red", child["mergeSetRedsHashes"])):
            for src in group:
                if blocks[src]["blockKind"] == "FALLBACK":
                    require(bytes(blocks[src]["header"]["palwCommitment"])[134:198].hex() == base, "different model")
                    pairs[src, key] = color
    counts = Counter()
    for pair, (color, parent, daa) in merges.items():
        src, target = pair
        if target not in selected or target == trace[0][0]:
            continue
        require(pairs.get(pair) == color and blocks[target]["selectedParentHash"] == parent
                and blocks[target]["header"]["daaScore"] == daa, "wrong selected merge")
        counts[color] += 1
    return dict(own=len(own), ownDigest=digest(sorted(own.items())), mergePairs=len(merges),
                mergeDigest=digest(sorted(merges.items())), uniqueSources=len({k for k, _ in merges}),
                ownInWindow=len(own.keys() & blocks.keys()), expected=dict(Counter(pairs.values())),
                confirmed=dict(counts), observedBeats=len(beats), beatsInSelected=len(beats & selected),
                beatsOnSide=len((beats & blocks.keys()) - selected), beatsOutside=len(beats - blocks.keys()))
