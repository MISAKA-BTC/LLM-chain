"""Read-only reconciliation after IBM installed a pair but another child won.

This reports only the examined selected history and local intent at read time.
No result authorizes a new parent, signature, withdrawal or resend.
"""
from graphlib import TopologicalSorter
from hashlib import blake2b, sha256
import json
import os
import stat

import testnet12_mad2_dispatch as dispatch
from testnet12_mad2_window_worker import FEE_INPUTS
from testnet12_mad2_model_fees import read_record
from testnet12_mad2_payments import canonical, private_directory, require
from testnet12_mad2_handoff import same
from testnet12_selected_carrier import BODY, c, chained, digest64, root, transaction_hash


def mailbox_bytes(path):
    # The miner hashes exact file bytes. Parsing and then re-encoding loses whitespace and ordering.
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        before = os.fstat(stream.fileno())
        require(stat.S_ISREG(before.st_mode) and before.st_uid == os.geteuid() and before.st_nlink == 1
                and not before.st_mode & 0o077 and 0 < before.st_size <= 1 << 20, "unsafe heartbeat file")
        raw = stream.read(before.st_size + 1)
        after = path.lstat()
        require(len(raw) == before.st_size == after.st_size and os.path.samestat(before, after)
                and before.st_ctime_ns == after.st_ctime_ns, "changed heartbeat file")
        return raw


# This reader is also shipped with the older pinned RC3 operations archive.
HOLD = "first-unsubmitted-hold"


def installed(stage, expected, req, *, withdrawal=None):
    """Caller holds issuer_lock. Reconcile the original native journals and the live mailbox."""
    active = dispatch.PACKET
    base = active.parent.parent
    hold = base / HOLD
    packet = active
    if withdrawal is None:
        require(not os.path.lexists(hold), "unresolved first enrollment hold")
    else:
        private_directory(hold)
        packet = hold / active.parent.name / active.name
        require(not os.path.lexists(active.parent)
                and set(hold.iterdir()) == {packet.parent, hold/"intent.json", hold/"withdrawn.json"},
                "active inbox reappeared or incomplete withdrawal")
        intent = read_record(hold/"intent.json")
        require("withdrawn" not in intent and same(withdrawal, dict(intent, withdrawn=True))
                and same(withdrawal, read_record(hold/"withdrawn.json"))
                and intent["requestSha256"] == sha256(canonical(req)).hexdigest()
                and intent["stageId"] == req["stageId"] and intent["origin"] == req["point"]["block"]
                and intent["releaseFees"] is False and intent["resendAuthorized"] is False,
                "different withdrawal records")
    return _mailbox(stage, expected, req, packet, withdrawal)


def _mailbox(stage, expected, req, packet, withdrawal=None):
    active = dispatch.PACKET
    base = active.parent.parent
    private_directory(packet.parent)
    original, hashes = dispatch.original(stage, expected, req)
    saved = read_record(base / dispatch.DISPATCH)
    require(same(saved, dict(request=req, transactionHashes=hashes))
            and mailbox_bytes(packet) == original
            and blake2b(original).hexdigest() == req["packetBlake2b"], "inconsistent original dispatch")
    for path in (packet.parent / dispatch.SUBMIT, packet.with_suffix(".submitted-child"),
                 packet.with_suffix(".submitted-child.tmp")):
        try:
            os.lstat(path)
        except FileNotFoundError:
            continue
        raise ValueError("submission evidence present, inspect original")
    require(set(packet.parent.iterdir()) == {packet}, "unexpected file in first heartbeat directory")
    if withdrawal is not None:
        require(not os.path.lexists(active.parent) and withdrawal["mailboxSha256"] == sha256(original).hexdigest(),
                "withdrawn packet changed")
    return dict(hashes=hashes, mailboxSha256=sha256(original).hexdigest(), nativeIntentObserved=False,
                childPointerObserved=False, resendAuthorized=False)


def frontier(peer, sink):
    # getBlockDagInfo exposes the body tips as well as the selected virtual parents.
    # A valid side block need not be a virtual parent.
    info = peer.call("getBlockDagInfo")
    require(info["sink"] == sink, "changed audit tip")
    tips, parents = info["tipHashes"], info["virtualParentHashes"]
    for group in (tips, parents):
        require(isinstance(group, list) and 0 < len(group) <= 512 and all(map(digest64, group))
                and len(set(group)) == len(group), "invalid frontier")
    require(sink in parents and dispatch.gate.uint(info["virtualDaaScore"]), "wrong virtual parents or clock")
    return dict(tips=sorted(tips), parents=sorted(parents), virtual=info["virtualDaaScore"])


# Four pre-issuance tip inventories from the 1.7B binding observation at DAA 31,890.
# A tip hash commits its entire past. Only an exact match to this earlier receipt
# can terminate the side walk before it reaches a selected-chain junction.
PRE_ISSUE_SHA256 = "c249ccf93f8efc5d09dab6682c7a05e42788071a8c521185fb14b1d9eb44ca6b"


def prior_tips(raw):
    if raw is None:
        return {}
    require(sha256(raw).hexdigest() == PRE_ISSUE_SHA256, "wrong pre-issuance receipt")
    inventories = json.loads(raw, object_pairs_hook=dispatch.gate.unique_object)
    require(len(inventories) == 4, "incomplete pre-issuance receipt")
    tips = {}
    for rows in inventories:
        for row in rows:
            key = row["block"]
            require(digest64(key) and digest64(row["parent"]) and dispatch.gate.uint(row["daa"])
                    and row["daa"] <= 31890 and dispatch.gate.uint(row["blue"])
                    and dispatch.gate.uint(row["txs"]) and row["txs"] > 0, "bad pre-issuance tip")
            if row["chain"] is False:
                require(same(row, tips.setdefault(key, row)), "inconsistent pre-issuance tip")
    return tips


def check_merge_sources(key, parents, selected, blues, reds, body):
    """Cross-check the node's merge listing against the direct parent edges.

    Acceptance roots only bind accepted IDs. A losing sibling carrying an
    unaccepted transaction may already have disappeared from the tip list.
    Its body still needs inspection. This is a consistency check on the
    authenticated peer, not independent recomputation of GHOSTDAG colors.
    """
    require(all(isinstance(v, list) and all(map(digest64, v)) for v in (parents, blues, reds))
            and len(parents) == len(set(parents)) and selected in parents
            and blues and blues[0] == selected, "invalid merge parents")
    sources = set(blues + reds)
    require(len(sources) == len(blues) + len(reds) and key not in sources
            and sources.issuperset(parents), "incomplete or repeated merge sources")
    # Every non-selected member is reachable through another parent, possibly
    # through intermediate members of this merge. Never rely on RPC ordering.
    remaining = sources - {selected}
    pending = set(parents) & remaining
    graph = {}
    while pending:
        member = pending.pop()
        remaining.remove(member)
        _, view, direct = body(member)
        require(view["isChainBlock"] is False and isinstance(direct, list) and direct
                and all(map(digest64, direct)) and len(direct) == len(set(direct))
                and view["selectedParentHash"] in direct and member not in direct and key not in direct,
                "invalid merged ancestry")
        graph[member] = direct
        pending.update(remaining.intersection(direct))
    require(not remaining, "disconnected merge source")
    TopologicalSorter(graph).prepare()
    return {p for direct in graph.values() for p in direct if p not in sources}


def history(peer, start, sink, ids, hashes, *, before=None, prefix=None):
    return _history(peer, start, sink, ids, hashes, 2, before=before, prefix=prefix)


def vote_history(peer, start, sink, ids, hashes, *, before=None):
    """Scan one decision carrier from scratch. Never resume a paired enrollment audit."""
    return _history(peer, start, sink, ids, hashes, 1, before=before, prefix=None)


def _history(peer, start, sink, ids, hashes, count_required, *, before, prefix):
    """Verify every acceptance root and body, including merges and the unaccepted tip."""
    require(len(ids) == len(hashes) == len(set(ids)) == len(set(hashes)) == count_required
            and all(digest64(h) for h in [start, sink, *ids, *hashes]) and start != sink, "invalid scope")
    prior_inventory = prior_tips(before)
    cut = frontier(peer, sink)
    bodies, known, commitments = {}, set(), {}
    source_ids = {}

    def body(key):
        require(digest64(key), "invalid block")
        if key not in bodies:
            require(len(bodies) < 512, "body budget exceeded")
            block = c.block(peer, key, True)
            require(block["header"]["hash"] == block["verboseData"]["hash"] == key, "wrong body")
            leaves = []
            source_ids[key] = set()
            for tx in block["transactions"]:
                txid, signed = transaction_hash(tx, identifier=True), transaction_hash(tx)
                meta = tx["verboseData"]
                require((meta["transactionId"], meta["hash"], meta["blockHash"]) == (txid, signed, key),
                        "different transaction data")
                require(txid not in ids and signed not in hashes, "possible inclusion, inspect original")
                require(all(c.point(i["previousOutpoint"]) not in (c.ENROLLMENT_INPUT, c.CONSENT_FEE_INPUT)
                            for i in tx["inputs"]), "conflicting fee input")
                require(tx["subnetworkId"] != "4b" + "00"*19 or not bytes.fromhex(tx["payload"]).startswith(
                        (b"MAD2AU01", b"MAD2BD01")), "other enrollment in examined history")
                source_ids[key].add(txid)
                leaves.append(bytes.fromhex(signed))
            require(root(leaves, BODY).hex() == block["header"]["hashMerkleRoot"], "body commitment")
            if key in prior_inventory:
                prior_row = prior_inventory[key]
                require(block["verboseData"]["selectedParentHash"] == prior_row["parent"]
                        and block["header"]["daaScore"] == prior_row["daa"]
                        and block["header"]["blueScore"] == prior_row["blue"]
                        and len(leaves) == prior_row["txs"], "changed pre-issuance tip")
            header = block["header"]
            commitments[key] = sha256(canonical([key, header["daaScore"], header["hashMerkleRoot"],
                                                 header["acceptedIdMerkleRoot"], header["parentsByLevel"][0],
                                                 block["verboseData"]["selectedParentHash"]])).hexdigest()
            # Drop transaction bodies after verifying them, including large merged blocks.
            bodies[key] = (block["header"]["acceptedIdMerkleRoot"], block["verboseData"],
                           block["header"]["parentsByLevel"][0])
        return bodies[key]

    merged = set() if prefix is None else set(prefix.get("mergedBlocks", []))

    successor = None if prefix is None else prefix.get("firstSelectedChild")

    def checkpoint(key):
        # The first edge of a resumed scan starts AFTER this block, so its
        # merge lists are not checked again by the loop. Bind both lists
        # in the same order used by the rolling trail, including colors.
        _, view, _ = bodies[key]
        return sha256(canonical(["T12/enrollment/checkpoint/v6", successor, commitments[key], sorted(merged),
                                 view["mergeSetBluesHashes"], view["mergeSetRedsHashes"]])).hexdigest()

    # A prefix comes only from the controller's independently pinned four-peer
    # receipt. Re-read the boundary body. Never infer continuity from DAA.
    anchor = start if prefix is None else prefix["tip"]
    prior, origin, _ = body(anchor)
    require(origin["isChainBlock"] is True, "origin is off chain")
    if prefix is None:
        chain = sha256(canonical(["T12/enrollment/trail/v1", ids, hashes, commitments[start]])).hexdigest()
        previous = dict(edges=0, bodies=0, acceptedIdsChecked=0)
    else:
        require(prefix["origin"] == start and anchor != start and prefix["tipCommitment"] == checkpoint(anchor),
                "changed history checkpoint")
        chain, previous = prefix["chainSha256"], prefix
    cursor, seen, count = anchor, {anchor}, 0
    earlier = set()
    while cursor != sink:
        page = peer.call("getVirtualChainFromBlock", dict(startHash=cursor, includeAcceptedTransactionIds=True,
                                                         minConfirmationCount=None))
        added, groups = page["addedChainBlockHashes"], page["acceptedTransactionIds"]
        require(page["removedChainBlockHashes"] == [] and added and len(added) == len(groups), "incomplete page")
        for key, group in zip(added, groups, strict=True):
            require(cursor != sink and key not in seen and key == group["acceptingBlockHash"], "moved or repeated tip")
            seen.add(key)
            current, view, parents = body(key)
            require(view["isChainBlock"] is True and view["selectedParentHash"] == cursor and cursor in parents,
                    "broken selected path")
            if cursor == start:
                successor = key
            accepted = group["acceptedTransactionIds"]
            require(isinstance(accepted, list) and set(ids).isdisjoint(accepted), "possible acceptance, inspect original")
            require(chained(prior, accepted) == current, "acceptance commitment")
            blues, reds = view["mergeSetBluesHashes"], view["mergeSetRedsHashes"]
            boundary = check_merge_sources(key, parents, cursor, blues, reds, body)
            # A side block enters the selected past exactly once, regardless
            # of its color. Different siblings may still carry identical IDs.
            members = set(blues[1:] + reds)
            require(merged.isdisjoint(members), "previously merged block")
            merged.update(members)
            # An unlisted edge must terminate in the previously inspected past.
            # On resume a selected ancestor may precede this segment. An unknown
            # non-selected ancestor requires a wider scan, never a clear receipt.
            for ancestor in boundary.difference(bodies.keys(), earlier):
                require(len(earlier) < 512, "merge boundary budget exceeded")
                past = c.block(peer, ancestor)
                header, meta = past["header"], past["verboseData"]
                require(header["hash"] == meta["hash"] == ancestor and meta["isChainBlock"] is True
                        and (ancestor == start or (dispatch.gate.uint(meta.get("blueScore"))
                             and dispatch.gate.uint(origin.get("blueScore"))
                             and meta["blueScore"] < origin["blueScore"])), "unlisted merge ancestor")
                earlier.add(ancestor)
            # The chained root authenticates IDs, not the locations of
            # their bodies. Siblings can carry an identical transaction.
            missing = set(accepted)
            for source in blues + reds:
                missing.difference_update(source_ids[source])
            require(not missing, "accepted ID without a verified merge source")
            chain = sha256(canonical([chain, commitments[key], accepted,
                                      [commitments[h] for h in blues], [commitments[h] for h in reds]])).hexdigest()
            prior, cursor = current, key
            count += len(accepted)
    # Walk all local body tips down to the verified past. A side tip can have
    # several layers or share parents with another tip. Never drop a missing body.
    pending = set(cut["tips"] + cut["parents"])
    side, anchors = set(), set()
    while pending:
        key = pending.pop()
        if key in bodies:
            continue
        _, view, parents = body(key)
        # An old fork may attach to the selected path before the signing
        # point. Inspect the junction body too, then stop at that earlier
        # chain block. A low DAA or Blue score alone never truncates a fork.
        if view["isChainBlock"] is True:
            require(dispatch.gate.uint(view["blueScore"]) and dispatch.gate.uint(origin["blueScore"])
                    and view["blueScore"] < origin["blueScore"], "unexpected selected side junction")
            anchors.add(key)
            continue
        require(view["isChainBlock"] is False and isinstance(parents, list) and parents
                and all(map(digest64, parents)) and len(parents) == len(set(parents)) and key not in parents
                and view["selectedParentHash"] in parents, "unresolved side branch")
        if key in prior_inventory:
            known.add(key)
            continue
        side.add(key)
        pending.update(p for p in parents if p not in bodies)
    # Reject circular side ancestry even if every named body was returned.
    TopologicalSorter({key: bodies[key][2] for key in side}).prepare()
    require(frontier(peer, sink) == cut, "changed audit frontier")
    current = dict(cut, tips=sorted(set(cut["tips"]) - known))
    # Preserve the local inventory separately. Nodes can retain different
    # historical branches, but must agree on the whole post-issuance view.
    # Never accumulate side inventories across snapshots. Only a receipt with
    # a clean frontier can be reused. The anchor is read twice, counted once.
    return dict(origin=start, firstSelectedChild=successor, tip=sink, segmentStart=anchor, tipCommitment=checkpoint(sink),
                chainSha256=chain, mergedBlocks=sorted(merged), segmentEdges=len(seen)-1, segmentBodies=len(bodies)-len(known),
                edges=previous["edges"]+len(seen)-1,
                bodies=previous["bodies"]+len(bodies)-len(known)-int(prefix is not None),
                acceptedIdsChecked=previous["acceptedIdsChecked"]+count,
                priorTips=sorted(known),
                matchedTransactions=0, resendAuthorized=False, sideBodies=len(side), priorJunctions=len(anchors), bodyTips=len(current["tips"]),
                frontierSha256=sha256(canonical(current)).hexdigest(), sideSha256=sha256(canonical([sorted(side), sorted(anchors)])).hexdigest())


def check_peer(host, stage, req, hashes, expected, policy, models, before=None, prefix=None, *, review_candidate=False, custody=None):
    """Run locally on one pinned service. The IBM mailbox is examined twice under the issuer lock."""
    from contextlib import closing, nullcontext
    from palw_fleet_pin import identity, read_checkpoint
    from review_smol_committee_terms import read_manifest
    from testnet12_mad2_consent import read_owners
    from testnet12_mad2_service_reader import IntegratedReview
    from testnet12_mad2_tip import boundary
    import testnet12_mad2_follow as follow

    follow.gate.validate_model_ids(models)
    unit = dispatch.UNITS[host]
    service = IntegratedReview(unit, **policy)
    require(len(models) == 7 and same(service.first, expected), "unexpected scope or service generation")
    profile = dispatch.bundle.launch.NEW / f"mad2-{expected['profileSha256']}.json"
    dispatch.bundle.launch.check_file(profile, expected["profileSha256"])
    dispatch.bundle.launch.check_file(dispatch.MANIFEST, dispatch.c.SERVICE_MANIFEST)
    require(same(dispatch.check_profile(profile.read_bytes()), stage), "different first enrollment stage")
    origin = req["point"]["block"]

    def inspect(peer, cp, parent, rows):
        return follow.inspect_history(peer, cp, parent, rows, stage)

    original_service = expected
    withdrawal = None
    if custody is not None:
        require(host == "IBM" and review_candidate, "invalid custody reader")
        original_service, withdrawal = custody["issuer"], custody["withdrawal"]

    def read_seal():
        return installed(stage, original_service, req, withdrawal=withdrawal)

    with dispatch.issuer_lock() if host == "IBM" else nullcontext():
        seal = read_seal() if host == "IBM" else None
        if seal:
            require(seal["hashes"] == hashes, "different sealed pair")
        with closing(follow.WsRpc(port=dispatch.PORTS[unit], timeout=50)) as peer:
            edge = boundary(peer)
            node, cp = read_checkpoint(peer, edge["sink"], include_parent_daa=True)
            require(node["peer"] == expected["service"]["peer"]
                    and node["importEpoch"] == expected["service"]["importEpoch"]
                    and all(node[k] == expected[k] for k in follow.gate.IDENTITY)
                    and cp["parentStateRoot"] == cp["palwCommitment"], "unexpected checkpoint")
            tip = cp["block"]
            trail = history(peer, origin, tip, req["transactionIds"], hashes, before=before, prefix=prefix)
            prior = trail.pop("priorTips")
            original = follow.selected(peer, origin)
            require(all(original[k] == req["point"][k] for k in ("parent", "daa", "palwCommitment", "block"))
                    and follow.selected(peer, original["parent"])["daa"] == req["point"]["parentDaa"],
                    "different original point")
            status = follow.read_peer(peer, cp, edge["virtualDaa"], models, inspect, stage)
            require(status["history"]["phase"] == "boundary_only"
                    and status["history"]["stageId"] == req["stageId"] and status["currentAuthority"] is None
                    and not any(r["miningAuthorized"] for r in status["models"].values()), "changed admission state")
            manifest = read_manifest(stage["activation_daa"], dispatch.MANIFEST.read_bytes())
            _, owners, _ = read_owners(peer, cp, manifest)
            coins = dispatch.check_inputs(peer, cp, edge["virtualDaa"], dispatch.MATURITY_DAA)
            if review_candidate:
                import testnet12_enrollment_review
                review = testnet12_enrollment_review.observe(peer, host, stage, req, original_service, profile, cp, edge, owners, coins)
                review["finality"] = testnet12_enrollment_review.finality(peer, cp, origin, trail["firstSelectedChild"])
            require(len(owners) == 4 and len(coins) == 2 and same(identity(peer), node)
                    and same(boundary(peer), edge), "unstable enrollment evidence")
            result = dict(tip=tip, selectedDaa=cp["daa"], virtualDaa=edge["virtualDaa"], phase=status["history"]["phase"],
                          viewSha256=sha256(canonical(status)).hexdigest(), trail=trail, ownerCount=len(owners),
                          inputs=len(coins), inputSha256=sha256(canonical(coins)).hexdigest(), authorized=0)
        if host == "IBM":
            require(same(seal, read_seal()), "issuer records changed")
        require(same(service.verify(), expected), "service changed")
        row = dict(seal=seal, result=result, priorTips=prior)
        if review_candidate:
            row["review"] = review
        return row


def reconcile(rows, hashes, mailbox_sha256, *, before=None):
    """Require four identical successful observations and exactly one matching issuer seal."""
    from testnet12_mad2_issuer import HOSTS
    require(set(rows) == set(HOSTS) and all(rows.values()), "need all four services")
    prior = prior_tips(before)
    expected = dict(hashes=hashes, mailboxSha256=mailbox_sha256, nativeIntentObserved=False,
                    childPointerObserved=False, resendAuthorized=False)
    result = rows["IBM"]["result"]
    require(result.get("inputSha256") == FEE_INPUTS, "different reserved enrollment inputs")
    require(result["trail"]["resendAuthorized"] is False and result["trail"]["matchedTransactions"] == 0
            and result["inputs"] == 2 and result["ownerCount"] == 4 and result["authorized"] == 0
            and result["phase"] == "boundary_only", "unresolved enrollment")
    for host, row in rows.items():
        require(isinstance(row["priorTips"], list) and row["priorTips"] == sorted(set(row["priorTips"]))
                and set(row["priorTips"]) <= prior.keys(), "unrecognized historical tip")
        require(same(row["result"], result) and same(row["seal"], expected if host == "IBM" else None),
                "inconsistent fleet or issuer evidence")
    return dict(seal=expected, result=result, priorTipsByHost={host: row["priorTips"] for host, row in rows.items()})
