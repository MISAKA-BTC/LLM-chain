"""Offline SmolLM2 RC3 diagnostics. No public requests.

Prefer one stopped-DB --lead-history 32080 scan through the selected pin.
Supply its PIN and lead-history.json via --native. Optionally replay four
existing JSONL streams, in epoch-20 census order, one object per line:
{"method": ..., "params": ... or null, "result": ...}. Only peer 0 needs
claims tables, committed by all four headers. Never add the sources' counts.
Use --after for a saved legacy-roll census matching the archive tip. Use
--execution INPUT PROFILE BINARY FULL_COMMIT to check the stopped-DB receipt
and preservation record beside the report. No file named inside an input
is opened. The expected commit and the independent pin come from the caller.
For four --archive runs, --sources accepts a separate {"sources": [...]} file.
Each row binds the original --after peer and importEpoch to the recorded
backupManifestSha256 and pinSha256. A match does not establish provenance.
"""
import argparse
from contextlib import ExitStack
from hashlib import blake2b, sha256
import json
import mmap
from pathlib import Path
import struct

from testnet12_first_lead_history import CLASS, FIRST_FROM, RC3, SPAN, audit_history, document, exec_history
from testnet12_mad2_producer import epoch
from testnet12_mad2_handoff import same
from testnet12_parent46 import header_bytes, keyed
from testnet12_parent46_signatures import DOMAIN, ML_PUBLIC_KEY_BYTES, ML_SIGNATURE_BYTES, attempt_id
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_registrant_observation import digest
from paid_devnet_resume import wire_bytes
from palw_fleet_pin import identity, selected
from testnet12_reopen_claims import _parent_rows
from testnet12_offline_db_migration import ARCHIVE_FIELDS, MIN_FREE, check_common_history, check_lead_history, exact_hex, only_fields

EPOCH19 = FIRST_FROM - 2 * SPAN
OPEN = 32506
END = FIRST_FROM - SPAN
# Pinned RC3 decision in the 33,278 census listed in first-lead-history.md.
OPENING_BLOCK = ("0d9c92d9fe533983e796677c37147b140fcb87dae802e38a944a5da1e8f2fdac"
                 "6086e865e4c32efb2be796fa459f5901cc95bd265c90c051ea18ebc8d3e19e03")
# Same immutable parent as first_lead_capture.rs. Keep the carriage separate
# from the chain observation: a verified file digest cannot join two branches.
PARENT_SHA = "6a3319de242aa7ff7722cd6a7d21e32e9f913235d6a572bebcf8c726d5632148"
SOURCE_BINDING_FIELDS = ("peer", "importEpoch", "backupManifestSha256", "pinSha256")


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
    return dict(classId=raw[pos:pos+64].hex(), source="freePrompt" if raw[0] else "attempt",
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
        if value["classId"] == CLASS:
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
    baseline, present, disappeared = {}, set(), {}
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
            # A missing Claim in the next committed post-state is observable.
            # Its budget may have been released, consumed or moved separately.
            for cid in present.difference(current):
                disappeared.setdefault(cid, prev["block"])
            present = set(current)
            for cid, item in current.items():
                require(item["daa"] <= prev["daa"] and item["blue"] <= prev["blue"], "future claim")
                # The opening header commits pre-existing claims. Never fold those
                # into the in-window admissions, even at the same DAA.
                if len(headers) == 1:
                    baseline[cid] = item
                if cid in baseline:
                    require(item == baseline[cid], "changed pre-opening claim")
                    continue
                if cid not in claims:
                    require((item["daa"], item["blue"]) == (prev["daa"], prev["blue"]),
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
                 openingParentSameDaa=opening_parent["daa"] == OPEN, selectedPathLength=len(route),
                 lastEpoch19=prev, boundaryChild=key, boundaryDaa=daa, targetCarriers=attempts),
            dict(claimRootsSha256=digest(roots), claimSnapshots=len(roots), targetClaims=claims,
                 preOpeningClaims=baseline, firstAbsentAfterPresence=disappeared,
                 budgetReleasesKnown=False))


def _census(before):
    report = audit_history(before)
    require(any(m["model"] == CLASS for m in report["models"]), "wrong fleet or model")
    s = before[0][1]
    start = next(r for r in s["opening"] if r["model"] == CLASS)
    require(start["block"] == OPENING_BLOCK and start["blue"] == 131798, "different SmolLM2 decision")
    return start, s["point"]


def _replay(clients, before):
    start, anchor = _census(before)
    require(len(clients) == 4, "four reply streams required")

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
    # Per peer: 2 x (identity + anchor) = 6, opening parent = 1, then
    # selected and side headers plus at most one page per selected edge.
    # Only peer 0 reads H claims tables. Red headers cannot be bounded by Blue.
    h = evidence["claimSnapshots"]
    maximum = 4 * (7 + h + common["sideHeaders"] + common["selectedPathLength"] - 1) + h
    return dict(**common, **evidence, headerPeers=4, claimTablePeers=1, classId=CLASS,
                savedReplyUpperBound=maximum, publicRequestsRequired=0,
                claimBudgetOriginsKnown=False, countsAdditive=False,
                missingEvidence=["nativeBudgetRowsAndReleases", "artifactToModelHistory",
                                 "sameTransitionRemovalAndNonClaimReservations", "otherEpochs"],
                lifetimeNonUseConfirmed=False, migrationAuthorized=False, signingAuthorized=False)


class SavedPeer:
    def __init__(self, stream):
        self.stream = stream
        self.count = 0

    def call(self, method, params=None):
        line = self.stream.readline()
        self.count += 1
        require(line, "missing saved RPC reply")
        item = document(line)
        require(item["method"] == method and same(item["params"], params), "mismatched saved RPC request")
        return item["result"]


def replay_fleet(streams, before):
    """Read recorded JSONL, never pass live RPC adapters to the walker."""
    peers = [SavedPeer(stream) for stream in streams]
    result = _replay(peers, before)
    require(all(not peer.stream.readline() for peer in peers), "unconsumed RPC replies")
    result["savedReplyCount"] = sum(peer.count for peer in peers)
    require(result["savedReplyCount"] <= result["savedReplyUpperBound"], "excess reply coverage")
    return result


def check_anchor(anchor, pin):
    require(all(same(anchor.get(k), pin[k]) for k in ("block", "parent", "daa", "blue", "utxoCommitment"))
            and pin["parentStateRoot"] == anchor.get("palwCommitment"), "different anchor commitments")


def compare_native(before, pin, report, replay=None, *, after=None):
    """Reuse the stopped-DB receipt validator. An archive can have a different tip.

    The native aggregate reports *only the earliest* Attempt per budget model.
    Its merged count is a subset, Riders have no individual IDs, and the
    direct claims table identifies a class, not the allocation owner.
    """
    start, anchor = _census(before)
    only_fields(pin, (*RC3, "block", "parent", "daa", "blue", "utxoCommitment", "parentStateRoot", "vestingStateRoot"),
                "independent pin")
    require(all(pin[k] == v for k, v in RC3.items()) and pin["block"] != pin["parent"]
            and all(uint(pin[k]) and pin[k] > 0 for k in ("blue", "daa"))
            and all(digest64(pin[k]) for k in ("block", "parent", "vestingStateRoot", "utxoCommitment",
                                              "parentStateRoot")), "invalid RC3 archive pin")
    first = report["firstDaa"]
    require(uint(first) and first > 0, "invalid history start")
    check_lead_history(report, pin, first)
    shared = pin["block"] == anchor["block"]
    if shared:
        check_anchor(anchor, pin)
    if after is not None:
        audit_history(before, after)
        check_anchor(after[0][1]["point"], pin)
    if replay is not None:
        require(replay["opening"] == start["block"] and replay["anchor"] == anchor["block"]
                and replay["classId"] == CLASS, "different saved replay")
    links = []
    target = None
    for row in report["models"]:
        counts = row["counts"]
        if row["model"] == CLASS:
            target = counts
        event = counts["earliestAttempt"]
        if event is None:
            continue
        require(not event["dedicatedDebit"] and event["epoch"] == epoch(event["daa"]),
                "unexpected debit under legacy RC3")
        if row["model"] != CLASS and event["class"] != CLASS:
            continue
        match = "noSharedReplay"
        if shared and replay is not None:
            if event["blue"] < start["blue"] or event["daa"] >= END:
                match = "outsideOpeningWindow"
            elif event["class"] != CLASS:
                match = "differentClaimClass"
            else:
                claim = replay["targetClaims"].get(event["claim"])
                match = "notInPostState"
                if claim is not None:
                    require(claim["source"] == "attempt" and claim["firstObservedAt"] == event["acceptedBlock"]
                            and claim["carrier"] == event["carryingBlock"] and claim["daa"] == event["daa"]
                            and claim["blue"] == event["blue"], "different earliest acceptance")
                    match = "sameAdmission"
        absent = replay["firstAbsentAfterPresence"].get(event["claim"]) if match == "sameAdmission" else None
        links.append(dict(budgetModel=row["model"], claimClass=event["class"], claim=event["claim"],
                          match=match, firstAbsentAt=absent))
    if shared and replay is not None:
        # Every new Attempt in the common post-state interval must fit in
        # the archive totals, whatever its class-to-budget attribution.
        observed = sum(row["source"] == "attempt" and row["daa"] >= first
                       for row in replay["targetClaims"].values())
        total = report["unattributedAttempts"] + sum(row["counts"]["attempts"] + row["counts"]["riders"]
                                                    for row in report["models"])
        require(observed <= total, "saved admissions exceed stopped-DB history")
    return dict(scope="offlineSelectedHistory", firstDaa=first, throughDaa=pin["daa"],
                checkedBlocks=report["checkedBlocks"], historyDigest=report["historyDigest"],
                coversEpoch19ByDaa=first <= EPOCH19 and pin["daa"] >= END,
                sharedCensusAnchor=shared, afterCensusMatched=after is not None,
                targetBudgetModel=CLASS, targetCounts=target,
                targetAttributedAttempts=target["attempts"] if target else 0,
                unattributedAttempts=report["unattributedAttempts"], unattributed=report["unattributed"],
                execBudget=exec_history(report, CLASS),
                earliestComparisons=links, budgetReleasesKnown=False, selectedAncestryConfirmed=False,
                countsAdditive=False, publicRequestsRequired=0, lifetimeNonUseConfirmed=False,
                migrationAuthorized=False, signingAuthorized=False)


def check_execution(run, pin_bytes, report_bytes, inputs, profile, binary, commit, *, bound=False):
    """Bind already saved artifacts without opening the DB or executing the binary."""
    exact_hex(commit, 40, "expected full execution commit")
    require(not (run / "failed.json").exists(), "failed archive run")
    receipt = document((run / "receipt.json").read_bytes())
    preserved = document((run / "preserved.json").read_bytes())
    source = inputs.read_bytes()
    cfg = document(source)
    report = document(report_bytes)
    if bound:
        # These are Linux paths in an archived receipt. Never resolve or open them on the audit host.
        from testnet12_tb1_rc3 import PROFILE
        optional = ("minimumNativeBytes",) if "minimumNativeBytes" in cfg else ()
        only_fields(cfg, (*ARCHIVE_FIELDS, "leadHistoryThroughBlock", *optional), "bound archive input")
        paths = [cfg[k] for k in ("backup", "binary", "profile", "pin")]
        require(all(isinstance(p, str) and p.startswith("/") and "\0" not in p
                    and not set(p[1:].split("/")).intersection(("", ".", "..")) for p in paths)
                and len(set(paths)) == 4 and not any(p.startswith(paths[0]+"/") for p in paths[1:]),
                "invalid bound archive paths")
        require(uint(cfg["minimumFreeBytes"]) and cfg["minimumFreeBytes"] >= MIN_FREE
                and all(uint(cfg[k]) and cfg[k] > 0 for k in optional), "invalid archive reserves")
        require(cfg["profileSha256"] == PROFILE, "wrong RC3 archive profile")
    manifest = exact_hex(cfg.get("backupManifestSha256"), 64, "backup manifest")
    expected = dict(schema="misaka.selected-lead-history/v1", activationAllowed=False, ledgerWrites=False,
                    inputSha256=sha256(source).hexdigest(), sourceManifestSha256=manifest,
                    pinSha256=sha256(pin_bytes).hexdigest(), reportSha256=sha256(report_bytes).hexdigest(),
                    profileSha256=sha256(profile.read_bytes()).hexdigest(),
                    binarySha256=exact_hex(cfg.get("binarySha256"), 64, "archive binary"))
    for key in ("scope", "firstDaa", "historyDigest", "checkedBlocks", "priorBlock", "priorDaa", "unattributedAttempts"):
        expected[key] = report[key]
    require(all(same(receipt.get(k), v) for k, v in expected.items())
            and all(cfg.get(k) == expected[k] for k in ("pinSha256", "profileSha256")),
            "different stopped-DB execution receipt")
    require(same(cfg.get("leadHistoryThroughBlock"), receipt.get("leadHistoryThroughBlock"))
            and ("leadHistoryThroughBlock" in cfg) == ("commonPrefix" in report)
            and ("leadHistoryThroughBlock" in cfg) == ("leadHistoryThroughBlock" in receipt),
            "different common block in archive receipt")
    if "commonPrefix" in report:
        through = exact_hex(cfg["leadHistoryThroughBlock"], 128, "common block in archive input")
        check_common_history(report, document(pin_bytes), report["firstDaa"], through)
    namespace = preserved.get("namespace")
    require(preserved.get("manifestSha256") == manifest
            and all(uint(preserved.get(k)) and preserved[k] > 0 for k in ("bytes", "files"))
            and isinstance(namespace, dict) and namespace.get("backupReadOnly") is True
            and namespace.get("interfaces") == ["lo"]
            and all(isinstance(namespace.get(side), dict)
                    and all(isinstance(namespace[side].get(k), str) and namespace[side][k] for k in ("net", "mnt"))
                    for side in ("parent", "child"))
            and all(namespace["parent"][k] != namespace["child"][k] for k in ("net", "mnt")),
            "different archive preservation record")
    # Check the exact image whose SHA-256 the wrapper recorded. Never use a
    # package version, the helper checkout HEAD or the node's commit here.
    with binary.open("rb") as stream, mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as image:
        require(len(image) >= 64 and image[:6] == b"\x7fELF\x02\x01" and struct.unpack_from("<H", image, 18)[0] == 62
                and sha256(image).hexdigest() == expected["binarySha256"] and image.find(commit.encode("ascii")) >= 0,
                "different archive image or missing embedded full commit")
    return dict(sourceCommit=commit, binarySha256=expected["binarySha256"], inputSha256=expected["inputSha256"],
                pinSha256=expected["pinSha256"], reportSha256=expected["reportSha256"], manifestSha256=manifest)



def _census_digest(block, daa, cohort, mask):
    """Borsh tuple and single length-framed part used by first_exec::census_digest."""
    raw = (bytes.fromhex(block) + struct.pack("<QI", daa, len(cohort))
           + b"".join(struct.pack("<Q", rank) + bytes.fromhex(model) for rank, model in cohort)
           + bytes([mask]))
    return blake2b(struct.pack("<Q", len(raw)) + raw, key=b"MISAKA/first-exec/census/v1").hexdigest()


def exec_census_preview(before, after, pin, report):
    """Read-only v4 cross-check for the initial RC3 roster. No operator-supplied mask.

    This aggregate cannot resolve a past class change or a missing owner.
    Refuse ambiguous intervals. A digest is only a check against native replay.
    """
    compare_native(before, pin, report, after=after)
    snap = after[0][1]
    opened = snap["opening"]
    budget = report.get("execBudget")
    require(opened and report["firstDaa"] <= min(o["daa"] for o in opened)
            and budget is not None and report["unattributedAttempts"] == 0,
            "incomplete first EXEC interval or unknown owner")
    require(not snap["budget"]["allocationRollPending"] and snap["budget"].get("firstExecPool") is None,
            "allocation roll or prior EXEC pool")
    ranks = {blue: i for i, blue in enumerate(sorted({o["blue"] for o in opened}))}
    cohort = sorted((ranks[o["blue"]], o["model"]) for o in opened)
    used = {r["model"] for r in budget["owners"]}
    require(None not in used, "unattributed historical EXEC")
    for row in report["models"]:
        counts = row["counts"]
        event = counts["earliestAttempt"]
        # Old readers have exactly one class witness and none for Riders.
        # A missing aggregate is sufficient only when that witness covers
        # the entire row. Never infer non-use from the first Attempt alone.
        complete = (counts["classMismatches"] == 0 if "classMismatches" in counts
                    else counts["attempts"] == 1 and counts["riders"] == 0)
        require(complete and (event is None or event["class"] == row["model"]),
                "incomplete or ambiguous class and budget owner")
        used.add(row["model"])
    used.update(r["model"] for r in snap["budget"]["models"] if r["reservedSompi"])
    if "firstExecEvidence" in report:
        # A V1 event summary is not a lifetime replay. Never hand out a
        # migration bitmap from partial coverage or a current zero balance.
        evidence = report["firstExecEvidence"]
        seen = {r["model"] for r in evidence["models"] if r["activity"]["writes"]}
        return dict(scope="firstExecIntervalObservationOnly", cohort=cohort, throughDaa=pin["daa"],
                    selectedBlock=pin["block"], unusedMask=None, census=None,
                    observedActivity=sorted(seen | used),
                    lifetimeNonUseConfirmed=False, migrationAuthorized=False, signingAuthorized=False)
    mask = sum(1 << i for i, (_, model) in enumerate(cohort) if model not in used)
    return dict(scope="unsignedCensusComparisonOnly", cohort=cohort, throughDaa=pin["daa"],
                selectedBlock=pin["block"], unusedMask=mask,
                census=_census_digest(pin["block"], pin["daa"], cohort, mask),
                lifetimeNonUseConfirmed=False, migrationAuthorized=False, signingAuthorized=False)


def _source_bindings(sources, after):
    only_fields(sources, ("sources",), "archive source list")
    rows = sources["sources"]
    require(isinstance(rows, list) and len(rows) == 4, "expected four archive source bindings")
    epochs = {p["peer"]: p["importEpoch"] for p, _ in after}
    bindings = {}
    for row in rows:
        only_fields(row, SOURCE_BINDING_FIELDS, "archive source")
        peer, generation = row["peer"], row["importEpoch"]
        require(isinstance(peer, str) and peer in epochs and peer not in bindings,
                "expected one source binding per observed peer")
        require(uint(generation) and generation == epochs[peer], "different archive source importEpoch")
        for field in ("backupManifestSha256", "pinSha256"):
            exact_hex(row[field], 64, field)
        bindings[peer] = row
    return bindings


def compare_archives(before, after, archives, reader, *, sources=None):
    """Compare four recorded sources. Peer labels are supplied by the collector.

    Equal reports only describe the common interval. Neither a copy with a
    different manifest nor a local receipt authenticates the originating node.
    Keep all subsequent uses visible and never turn this into a release vote.
    """
    audit_history(before, after)
    expected = {p["peer"] for p, _ in after}
    require(len(archives) == len(expected) == 4 and {a[0] for a in archives} == expected,
            "expected one archive per observed peer")
    bindings = _source_bindings(sources, after) if sources is not None else None
    profile, binary, commit = reader
    through = after[0][1]["point"]["block"]
    baseline = image = None
    manifests, receipts = set(), []
    for peer, pin_file, report_file, inputs in archives:
        pin_bytes, report_bytes = Path(pin_file).read_bytes(), Path(report_file).read_bytes()
        pin, report = document(pin_bytes), document(report_bytes)
        evidence = check_execution(Path(report_file).parent, pin_bytes, report_bytes,
                                   Path(inputs), Path(profile), Path(binary), commit, bound=bindings is not None)
        if bindings is not None:
            require(bindings[peer]["backupManifestSha256"] == evidence["manifestSha256"],
                    "different archive source manifest")
            require(bindings[peer]["pinSha256"] == evidence["pinSha256"], "different archive source pin")
        require(evidence["manifestSha256"] not in manifests, "repeated archive manifest")
        manifests.add(evidence["manifestSha256"])
        current = evidence["binarySha256"]
        require(image is None or image == current, "archive reader changed")
        image = current
        # Validate both independent endpoints. A later use on a single node
        # must not be hidden by a match at the earlier shared cutoff.
        full = compare_native(before, pin, report)
        shared_pin, part = check_common_history(report, pin, report["firstDaa"], through)
        require(baseline is None or same(baseline, report["commonPrefix"]), "inconsistent common history")
        baseline = report["commonPrefix"]
        receipts.append(dict(peer=peer, archiveBlock=pin["block"], archiveDaa=pin["daa"],
                             additionalBlocks=full["checkedBlocks"] - part["checkedBlocks"],
                             entireHistoryDigest=full["historyDigest"], entireExecBudget=full["execBudget"],
                             entireTargetCounts=full["targetCounts"], unattributedAttempts=full["unattributedAttempts"],
                             execution=evidence))
        if bindings is not None:
            receipts[-1]["importEpoch"] = bindings[peer]["importEpoch"]
    preview = exec_census_preview(before, after, shared_pin, part)
    result = dict(scope="fourArchiveComparisonOnly", sources=receipts, commonBlock=through,
                  checkedBlocks=part["checkedBlocks"], historyDigest=part["historyDigest"],
                  firstDaa=part["firstDaa"], commonCensus=preview, sourceIdentityVerified=False,
                  lifetimeNonUseConfirmed=False, migrationAuthorized=False, signingAuthorized=False,
                  deploymentAuthorized=False, publicRequestsRequired=0)
    if bindings is not None:
        result.update(sourceBindingsMatched=True, sourceBindingFields=list(SOURCE_BINDING_FIELDS))
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--carriage", type=Path, help="optional saved 33,240 parent.bin for separate marker scan")
    parser.add_argument("--native", type=Path, nargs=2, metavar=("PIN", "REPORT"))
    parser.add_argument("--exec-census", action="store_true", help="compare an unsigned v4 census against a complete saved interval")
    parser.add_argument("--after", type=Path, help="optional saved epoch-21 census matching the archive pin")
    parser.add_argument("--execution", nargs=4, metavar=("INPUT", "PROFILE", "BINARY", "FULL_COMMIT"))
    parser.add_argument("--archive", nargs=4, action="append", metavar=("PEER", "PIN", "REPORT", "INPUT"),
                        help="four saved runs with the same leadHistoryThroughBlock, one per peer")
    parser.add_argument("--reader", nargs=3, metavar=("PROFILE", "BINARY", "FULL_COMMIT"))
    parser.add_argument("--sources", type=Path, action="append", metavar="FILE",
                        help="independent source bindings for the four --archive runs")
    parser.add_argument("census", type=Path)
    parser.add_argument("streams", type=Path, nargs="*")
    args = parser.parse_intermixed_args(argv)
    if args.archive or args.reader or args.sources:
        if args.sources and len(args.sources) != 1:
            parser.error("supply --sources only once")
        if (not args.archive or len(args.archive) != 4 or not args.reader or not args.after
                or args.native or args.streams or args.execution or args.carriage or args.exec_census):
            parser.error("four --archive entries require --reader and --after in a separate comparison")
        before, after = (document(p.read_bytes())["observations"] for p in (args.census, args.after))
        sources = document(args.sources[0].read_bytes()) if args.sources else None
        result = compare_archives(before, after, args.archive, args.reader, sources=sources)
        print(json.dumps(result, indent=2, allow_nan=False))
        return
    if args.exec_census and not args.after:
        parser.error("--exec-census requires --after and --native")
    if (args.after or args.execution) and not args.native:
        parser.error("--after and --execution require --native PIN REPORT")
    if len(args.streams) not in (0, 4) or not (args.native or args.streams):
        parser.error("provide --native PIN REPORT and/or four saved reply streams")
    before = document(args.census.read_bytes())["observations"]
    with ExitStack() as stack:
        streams = [stack.enter_context(p.open("rb")) for p in args.streams]
        replay = replay_fleet(streams, before) if streams else None
        result = dict(savedClaims=replay, publicRequestsRequired=0, migrationAuthorized=False,
                      signingAuthorized=False, lifetimeNonUseConfirmed=False, execution=None)
        if args.native:
            pin, report = (p.read_bytes() for p in args.native)
            after = document(args.after.read_bytes())["observations"] if args.after else None
            result["native"] = compare_native(before, document(pin), document(report), replay, after=after)
            if args.exec_census:
                result["execCensus"] = exec_census_preview(before, after, document(pin), document(report))
            if args.execution:
                inputs, profile, binary, commit = args.execution
                result["execution"] = check_execution(args.native[1].parent, pin, report,
                                                      Path(inputs), Path(profile), Path(binary), commit)
        else:
            # Keep the original four-stream CLI shape. Its legacy "model"
            # field is the Claim class, never a verified budget owner.
            result = dict(replay, model=replay["classId"])
            result["targetClaims"] = {cid: dict(row, model=row["classId"])
                                      for cid, row in replay["targetClaims"].items()}
        if args.carriage:
            result["retainedMarkers"] = retained_markers(args.carriage.read_bytes())
        print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
