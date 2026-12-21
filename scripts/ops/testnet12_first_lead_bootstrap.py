"""Read-only SmolLM2 bootstrap audit, RC3. Supply four pinned RPC adapters.

observe_fleet(clients, before) only reads. Replay the same calls offline with
a saved epoch-20 census and four JSONL streams, one per peer in census order.
Each line is {"method": ..., "params": ... or null, "result": ...}. Peer 0
supplies the complete claims tables committed by the four matching headers.
Neither a missing claim nor a carrying block establishes lifetime non-use.
"""
import argparse
from contextlib import ExitStack
from hashlib import sha256
import json
from pathlib import Path
import struct

from testnet12_first_lead_history import CLASS, FIRST_FROM, SPAN, audit_history, document
from testnet12_mad2_handoff import same
from testnet12_parent46 import header_bytes, keyed
from testnet12_parent46_signatures import DOMAIN, ML_PUBLIC_KEY_BYTES, ML_SIGNATURE_BYTES, attempt_id
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_registrant_observation import digest
from paid_devnet_resume import wire_bytes
from palw_fleet_pin import identity, selected
from testnet12_reopen_claims import _parent_rows

OPEN = 32506
END = FIRST_FROM - SPAN
# Pinned RC3 decision in the 33,278 census listed in first-lead-history.md.
OPENING_BLOCK = ("0d9c92d9fe533983e796677c37147b140fcb87dae802e38a944a5da1e8f2fdac"
                 "6086e865e4c32efb2be796fa459f5901cc95bd265c90c051ea18ebc8d3e19e03")
# Same immutable parent as first_lead_capture.rs. Keep the carriage separate
# from the chain observation: a verified file digest cannot join two branches.
PARENT_SHA = "6a3319de242aa7ff7722cd6a7d21e32e9f913235d6a572bebcf8c726d5632148"


def retained_markers(raw):
    """Necessary byte patterns in the v22 Borsh carriage, NOT decoded table entries."""
    require(sha256(raw).hexdigest() == PARENT_SHA and raw[:2] == b"\x16\0", "wrong public parent")
    # PalwClaimStateV2::Attempt prefix = source, class, bond, pwu, accepted_daa.
    # PalwBudgetClaimRowV1::model = Some((model, allocation_epoch)), accepted_daa.
    model = bytes.fromhex(CLASS)

    def matches(prefix, skip):
        count = start = 0
        while (at := raw.find(prefix, start)) >= 0:
            offset = at + len(prefix) + skip
            if offset + 8 <= len(raw) and OPEN <= struct.unpack_from("<Q", raw, offset)[0] < END:
                count += 1
            start = at + 1
        return count

    return dict(parentDaa=33240, parentSha256=PARENT_SHA, attemptPatterns=matches(b"\0"+model, 68+8),
                budgetModelPatterns=matches(b"\1"+model+struct.pack("<Q", 19), 0),
                nativeRowsDecoded=False, selectedAncestryConfirmed=False, lifetimeNonUseConfirmed=False,
                migrationAuthorized=False)


def _claim(raw):
    """Read only the v22 prefix. The variable FreePrompt spent set precedes the class."""
    require(raw and raw[0] in (0, 1), "unknown claim source")
    pos = 1
    if raw[0]:
        require(len(raw) >= 9, "truncated FreePrompt")
        quanta, spent = struct.unpack_from("<II", raw, pos)
        require(0 < quanta and spent <= quanta, "invalid FreePrompt spent count")
        pos += 8 + 4 * spent
    # class id, outpoint, pwu, accepted_daa, optional rebound_daa, accepting blue, carrier
    require(len(raw) > pos + 148 and raw[pos+148] in (0, 1), "invalid claim prefix")
    daa = struct.unpack_from("<Q", raw, pos + 140)[0]
    blue_pos = pos + 149 + raw[pos+148] * 8
    require(len(raw) >= blue_pos + 72, "missing claim acceptance")
    return dict(model=raw[pos:pos+64].hex(), source="freePrompt" if raw[0] else "attempt",
                daa=daa, blue=struct.unpack_from("<Q", raw, blue_pos)[0],
                carrier=raw[blue_pos+8:blue_pos+72].hex())


def _claims(peer, h):
    request = dict(blockHash=h["hash"], collection="claims")
    reply = peer.call("getPalwStateProof", request)
    require(reply["available"] is True and same(reply["header"], h), "missing or different parent state")

    class Saved:
        def call(self, method, params):
            require(method == "getPalwStateProof" and params == request, "different collection request")
            return reply

    root, _ = _parent_rows(Saved(), dict(block=h["hash"], palwCommitment=h["palwStateRoot"]), "claims")
    found = {}
    for row in reply["rows"]:
        value = _claim(wire_bytes(row["value"]))
        if value["model"] == CLASS:
            found[wire_bytes(row["key"]).hex()] = value
    return root, found


def _header(peer, key, on_chain):
    block = peer.call("getBlock", dict(hash=key, includeTransactions=False))["block"]
    h, v = block["header"], block["verboseData"]
    beat = h["powAlgoId"] == 8
    require(digest64(key) and h["hash"] == v["hash"] == key and v["isChainBlock"] is on_chain
            and uint(h["blueScore"]) and uint(h["daaScore"]) and digest64(h["palwStateRoot"])
            and v["selectedParentHash"] in h["parentsByLevel"][0]
            and keyed(b"BlockHash64", header_bytes(h, False, heartbeat=beat)).hex() == key,
            "header, selection or parent changed")
    attempt = None
    if not beat:
        raw = wire_bytes(h["palwCommitment"])
        require(len(raw) == 3270 + ML_SIGNATURE_BYTES and raw[:6] == b"PAV2\x06\0"
                and raw[6:70] == DOMAIN and struct.unpack_from("<I", raw, 266)[0] == ML_PUBLIC_KEY_BYTES
                and struct.unpack_from("<I", raw, 3266)[0] == ML_SIGNATURE_BYTES, "unknown attempt format")
        if raw[134:198].hex() == CLASS:
            attempt = attempt_id(raw[4:3266]).hex()
    return h, v, attempt


def _route(peer, start, anchor):
    """Stop at the saved selected block, even if the page includes newer blocks."""
    route = [start["block"]]
    seen = set(route)
    while route[-1] != anchor["block"]:
        page = peer.call("getVirtualChainFromBlock", dict(startHash=route[-1],
                         includeAcceptedTransactionIds=False, minConfirmationCount=None))
        added = page["addedChainBlockHashes"]
        require(page["removedChainBlockHashes"] == [] and isinstance(added, list) and added,
                "missing or reorganized selected path")
        for key in added:
            require(digest64(key) and key not in seen and len(route) <= anchor["blue"]-start["blue"],
                    "repeated or oversized selected path")
            route.append(key)
            seen.add(key)
            if key == anchor["block"]:
                break
    return route


def _window(peer, start, anchor, read_claims):
    route = _route(peer, start, anchor)
    selected_ids = set(route)
    prev = None
    headers, roots, attempts, claims, sides = [], [], [], {}, set()
    for key in route:
        h, v, attempt = _header(peer, key, True)
        if prev is None:
            require(h["daaScore"] == start["daa"] == OPEN and h["blueScore"] == start["blue"],
                    "wrong opening")
            prev = selected(peer, v["selectedParentHash"])
            opening_parent = prev
        blue, daa = h["blueScore"], h["daaScore"]
        blues, reds = v["mergeSetBluesHashes"], v["mergeSetRedsHashes"]
        require(blues and blues[0] == prev["block"] == v["selectedParentHash"]
                and blue - prev["blue"] == len(blues) and daa >= prev["daa"]
                and len(set(blues + reds)) == len(blues) + len(reds), "broken edge or merge set")
        headers.append((key, blues, reds))
        if read_claims:
            # This child commits the preceding parent's POST-state. The opening
            # itself supplies the baseline, the first epoch-20 child closes coverage.
            root, current = _claims(peer, h)
            roots.append(root)
            for cid, item in current.items():
                require(item["daa"] <= prev["daa"] and item["blue"] <= prev["blue"], "future claim")
                if cid not in claims:
                    require(len(headers) == 1 or (item["daa"], item["blue"]) == (prev["daa"], prev["blue"]),
                            "missing earlier claim observation")
                    claims[cid] = dict(item, firstObservedAt=prev["block"])
                require(all(claims[cid][k] == val for k, val in item.items()), "claim identity changed")
        if daa >= END:
            break
        if attempt:
            attempts.append(dict(claim=attempt, carrier=key, acceptingCandidate=key, source="own"))
        for color, keys in (("blue", blues[1:]), ("red", reds)):
            for side in keys:
                require(side not in selected_ids and side not in sides, "reused merge carrier")
                sides.add(side)
                _, _, attempt = _header(peer, side, False)
                if attempt:
                    attempts.append(dict(claim=attempt, carrier=side, acceptingCandidate=key, source=color))
        prev = dict(block=key, daa=daa, blue=blue)
    require(prev and prev["daa"] < END <= daa, "missing boundary child")
    return (dict(opening=start["block"], openingParent=opening_parent, anchor=anchor["block"], pathSha256=digest(route),
                 headerAndMergeSha256=digest(headers), transitions=len(headers)-1, sideHeaders=len(sides),
                 lastEpoch19=prev, boundaryChild=key, boundaryDaa=daa, targetCarriers=attempts),
            dict(claimRootsSha256=digest(roots), claimSnapshots=len(roots), targetClaims=claims))


def observe_fleet(clients, before):
    """Caller supplies authenticated read adapters in the same order as the census."""
    report = audit_history(before)
    require(len(clients) == 4 and any(m["model"] == CLASS for m in report["models"]), "wrong fleet or model")
    s = before[0][1]
    start = next(r for r in s["opening"] if r["model"] == CLASS)
    require(start["block"] == OPENING_BLOCK and start["blue"] == 131798, "different SmolLM2 decision")
    anchor = s["point"]

    def pin(peer, expected):
        require(same(identity(peer), expected), "changed peer or import")
        require(all(same(anchor[k], v) for k, v in selected(peer, anchor["block"]).items()), "changed anchor")

    for i, (peer, (expected, _)) in enumerate(zip(clients, before)):
        pin(peer, expected)
        window, rows = _window(peer, start, anchor, i == 0)
        if i == 0:
            common, evidence = window, rows
        require(same(window, common), "different selected or merged history")
    for peer, (expected, _) in zip(clients, before):
        pin(peer, expected)
    for record in common["targetCarriers"]:
        item = evidence["targetClaims"].get(record["claim"])
        record["sameClaimAndCarrierObserved"] = bool(item and item["source"] == "attempt"
            and item["carrier"] == record["carrier"] and item["firstObservedAt"] == record["acceptingCandidate"])
    return dict(**common, **evidence, headerPeers=4, claimTablePeers=1, model=CLASS,
                missingEvidence=["nativeBudgetRowsAndReleases", "artifactToModelHistory",
                                 "sameTransitionRemovalAndNonClaimReservations", "otherEpochs"],
                lifetimeNonUseConfirmed=False, migrationAuthorized=False, signingAuthorized=False)


class SavedPeer:
    def __init__(self, stream):
        self.stream = stream

    def call(self, method, params=None):
        line = self.stream.readline()
        require(line, "missing saved RPC reply")
        item = document(line)
        require(item["method"] == method and same(item["params"], params), "mismatched saved RPC request")
        return item["result"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--carriage", type=Path, help="optional saved 33,240 parent.bin for separate marker scan")
    parser.add_argument("census", type=Path)
    parser.add_argument("streams", type=Path, nargs=4)
    args = parser.parse_args()
    with ExitStack() as stack:
        peers = [SavedPeer(stack.enter_context(p.open("rb"))) for p in args.streams]
        result = observe_fleet(peers, document(args.census.read_bytes())["observations"])
        require(all(not peer.stream.readline() for peer in peers), "unconsumed RPC replies")
        if args.carriage:
            result["retainedMarkers"] = retained_markers(args.carriage.read_bytes())
        print(json.dumps(result, indent=2, allow_nan=False))
