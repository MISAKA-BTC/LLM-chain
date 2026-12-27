"""Read a stopped-ledger copy. The caller brackets the run with tip and import checks.

The header opens the selected parent's rows. Current user views and virtual
outpoints are separate observations. Missing current rows do not erase history.
"""
from hashlib import blake2b, sha256
import json
import re
import struct

from paid_devnet_resume import wire_bytes
from protected_claim_observation import hash64, read_claim_detail, require, unsigned


def parent_opening(rpc, tip, collection):
    """Return canonical bytes only after verifying the selected parent collection."""
    reply = rpc.call("getPalwStateProof", dict(blockHash=tip["block"], collection=collection))
    require(reply["available"] is True and reply["collection"] == collection and
            reply["header"]["hash"] == reply["blockHash"] == tip["block"], "wrong parent opening")
    pre = wire_bytes(reply["statePreimage"])
    require(blake2b(pre, key=b"misaka-palw/state-v2/state-root/v1").hexdigest()
            == reply["header"]["palwStateRoot"] == tip["palwCommitment"], "parent commitment mismatch")
    # palw_native_audit_proof_v32::verify_native_payouts_v32: version 22
    # has seven roots, an optional epoch budget, then four more roots.
    pos = 2 + 7 * 64
    require(pre[:2] == b"\x16\0" and len(pre) >= pos + 13 and pre[pos] in (0, 1), "unknown state layout")
    pos += 13 + 72 * struct.unpack_from("<I", pre, pos + 9)[0] if pre[pos] else 1
    offsets = {"bonds": 2, "classes": 2 + 2 * 64, "claims": pos + 128, "pending-payouts-v32": pos + 192}
    label = b"pending_payouts" if collection == "pending-payouts-v32" else collection.encode()
    root = blake2b(key=b"misaka-palw/state-v2/collection/v1")
    root.update(struct.pack("<Q", len(label)) + label + struct.pack("<Q", len(reply["rows"])))
    rows = {}
    for item in reply["rows"]:
        key, value = wire_bytes(item["key"]), wire_bytes(item["value"])
        require(len(key) == (68 if collection == "bonds" else 64) and key not in rows, "invalid or duplicate row")
        for raw in (key, value):
            root.update(struct.pack("<Q", len(raw)))
            root.update(raw)
        rows[key] = value
    start = offsets[collection]
    require(pre[start:start + 64] == root.digest(), "parent collection mismatch")
    return root.hexdigest(), rows


def _parent_rows(rpc, tip, collection):
    root, rows = parent_opening(rpc, tip, collection)
    return root, {key: sha256(value).hexdigest() for key, value in rows.items()}


def _view(reply, kind, now, missing, name):
    available, found = reply["available"], reply["found"]
    require(type(available) is type(found) is bool and (available or not found), "invalid view availability")
    if available:
        require(unsigned(reply["nowDaa"]) == now, "evaluation DAA changed")
    if not found:
        require(not reply["viewJson"], "unexpected data for missing view")
        missing[name] = "not-found-at-current-tip" if available else "view-unavailable"
        return None
    doc = json.loads(reply["viewJson"])
    require(doc["kind"] == kind and unsigned(doc["nowDaa"]) == now, "wrong view or evaluation DAA")
    return doc


def _claim(rpc, tip, cid, now, missing):
    reply = read_claim_detail(rpc, cid)
    detail = _view(reply, "palwClaimDetail", now, missing, cid + "/detail")
    court = _view(rpc.call("getPalwCourtState", dict(claimHex=cid, sessionHex="")),
                  "palwCourtState", now, missing, cid + "/court")
    life = _view(rpc.call("getPalwFenceSchedule", dict(view="claim-lifecycle", key=cid)),
                 "palwClaimLifecycle", now, missing, cid + "/lifecycle")
    if detail:
        row = detail["claim"]
        require(detail["tipBlock"] == tip["block"] and detail["tipDaa"] == tip["daa"]
                and row["claimId"] == cid, "claim detail moved")
    elif reply["available"]:
        require(not (court and court["claimHeld"]) and not (life and life["route"] == "chain"),
                "current claim absent but reported by court or chain lifecycle")
    if court:
        require(court["claimId"] == cid and type(court["claimHeld"]) is bool
                and court.get("selectedBlock", tip["block"]) == tip["block"], "court view moved")
        # claimHeld is existence only. A winner contract can survive its claim.
        if detail:
            require(court["claimHeld"] and court["phase"] == row["phase"], "court and claim disagree")
    if life:
        require(life["tipBlock"] == tip["block"] and life["claimId"] == cid
                and life["route"] in ("chain", "kernel"), "lifecycle moved")
        if detail:
            require(life["route"] == "chain" and life["phase"] == row["phase"]
                    and life["bond"] == row["executorBond"] and life["classId"] == row["classId"]
                    and life["certificationCode"] == row["securityCertification"], "inconsistent lifecycle")
    return dict(detail=detail, court=court, lifecycle=life)


def snapshot(rpc, tip, claim_ids):
    """Return comparable JSON. Missing current views are recorded, contradictions fail."""
    ids = sorted(hash64(i) for i in claim_ids)
    require(ids and len(set(ids)) == len(ids), "empty or repeated Original")
    block = hash64(tip["block"])
    dag = rpc.call("getBlockDagInfo")
    require(dag["sink"] == block, "wrong selected sink")
    virtual = unsigned(dag["virtualDaaScore"])
    now = max(virtual, unsigned(tip["daa"]) + 1)
    parent, missing, claims = {}, {}, {}
    for name in ("claims", "pending-payouts-v32", "bonds"):
        root, rows = _parent_rows(rpc, tip, name)
        parent[name] = dict(root=root, count=len(rows))
        if name == "bonds":
            registry = {k[:64].hex() + ":" + str(int.from_bytes(k[64:], "little")): v for k, v in rows.items()}
        else:
            parent[name]["originalRowSha256"] = {cid: rows.get(bytes.fromhex(cid)) for cid in ids}
            if name == "claims":
                parent[name]["rowSha256"] = {k.hex(): v for k, v in rows.items()}
            if name == "pending-payouts-v32":
                # palw_vesting_payout_key_v1 queues the R-core+ Final producer
                # leg separately. Neither lookup determines settlement.
                vesting = {}
                for cid in ids:
                    raw = blake2b(bytes.fromhex(cid), key=b"misaka-palw/state-v2/vesting-payout/v1").digest()
                    key = b"\0" + raw[1:]
                    vesting[cid] = dict(key=key.hex(), rowSha256=rows.get(key))
                parent[name]["vestingProducer"] = vesting
    bonds = set(registry)
    for cid in ids:
        claim = claims[cid] = _claim(rpc, tip, cid, now, missing)
        if claim["detail"]:
            row = claim["detail"]["claim"]
            bonds.update([row["executorBond"], *row["seats"]])
        if claim["lifecycle"] and claim["lifecycle"]["route"] == "chain":
            bonds.add(claim["lifecycle"]["bond"])
    details = {}
    for bond in sorted(bonds):
        require(re.fullmatch(r"[0-9a-f]{128}:(0|[1-9][0-9]{0,9})", bond) and int(bond[129:]) < 2**32,
                "invalid bond outpoint")
        view = _view(rpc.call("getPalwBondDetail", dict(bond=bond)), "palwBondDetail", now, missing, bond)
        if view:
            require(view["bond"] == bond, "wrong bond")
            if any(view[k]["truncated"] for k in ("locks", "claimsAsExecutor", "claimsAsSeat")):
                missing[bond] = "bond-view-truncated"
        details[bond] = dict(parentRowSha256=registry.get(bond), detail=view)
    # Keep known zero, absent outpoints, and unknown reserves distinct.
    blocks = [block, hash64(tip["parent"])]
    reserve = {}
    keys = sorted(bonds)
    for start in range(0, max(1, len(keys)), 64):
        batch = keys[start:start+64]
        page = rpc.call("getPalwAcceptanceReads", dict(reserveBlocks=blocks, outpoints=batch))
        require(page["available"] is True and page["sink"] == block and unsigned(page["virtualDaa"]) == virtual
                and [r["blockHash"] for r in page["reserveBalances"]] == blocks
                and [r["outpoint"] for r in page["outpoints"]] == batch, "wrong acceptance reads")
        for r in page["reserveBalances"]:
            key = r["blockHash"]
            require(type(r["known"]) is bool and reserve.setdefault(key, r) == r, "reserve changed")
            if not r["known"]:
                missing[key] = "reserve-unknown"
        for entry in page["outpoints"]:
            require(type(entry["present"]) is bool, "unknown outpoint presence")
            details[entry["outpoint"]]["utxo"] = entry
    return dict(block=block, parentBlock=tip["parent"], virtualDaa=virtual, nowDaa=now,
                parentCollections=parent, claims=claims, bonds=details, reserveBalances=reserve,
                complete=not missing, missing=missing)


def compare_current(rpc, tip, report):
    """Compare both sides of the selected block without assuming they have the same IDs."""
    current, vesting = {}, {}
    for bond in sorted(report["bonds"]):
        listing = rpc.call("getPalwClaims", dict(bond=bond, role="executor", includeTerminal=True, limit=0))
        require(listing["available"] is True and listing["role"] == "executor" and listing["bond"] == bond
                and unsigned(listing["tipDaa"]) == tip["daa"] and listing["truncated"] is False
                and listing["vestingOnlyTruncated"] is False, "incomplete or moved executor inventory")
        for field, target in (("claims", current), ("vestingOnlyRows", vesting)):
            for row in listing[field]:
                cid = hash64(row["claimId"])
                require(row["executorBond"] == bond and cid not in current and cid not in vesting, "ambiguous executor claim")
                target[cid] = row
    parent_ids = set(report["parentCollections"]["claims"]["rowSha256"])
    details, missing = {}, {}
    for cid in sorted(parent_ids | current.keys()):
        view = _claim(rpc, tip, cid, report["nowDaa"], missing)
        details[cid] = view
        if view["detail"] is None:
            require(cid not in current, "executor inventory contains missing claim")
            continue
        row = view["detail"]["claim"]
        require(cid in current and all(current[cid][field] == row[field] for field in
                ("classId", "executorBond", "phase", "phaseDaa", "acceptedBlock", "acceptedDaa", "seats", "reservedSompi")),
                "claim detail differs from executor inventory")
        if view["court"]:
            require(row["openCourts"] == view["court"]["openCourts"] and all(
                view["detail"][field] == view["court"][field] for field in
                ("accusationPending", "courtSessions", "daSessions", "dispute")), "different claim and Court obligations")
    return dict(executors=current, vestingOnly=vesting, details=details, missing=missing,
                entered=sorted(current.keys() - parent_ids), left=sorted(parent_ids - current.keys()),
                originalInCurrent=sorted(report["claims"].keys() & current.keys()))
