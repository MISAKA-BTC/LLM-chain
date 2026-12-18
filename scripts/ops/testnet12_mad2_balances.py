"""Recheck the T12 DAA 30663 reward outputs and reserve balances during CLI comparison.

The eight observations are canaries for continuity, not a complete balance sheet.
Only canonical JSON hashes and public checkpoint metadata leave the reader.
"""
from hashlib import sha256
import re

from palw_fleet_pin import identity
from testnet12_mad2_payments import canonical, gate, require

# Projection of the retained getPalwAcceptanceReads response from all four peers.
REFERENCE = "3508d9aa3c6900a817eec5113f6f2c9b17aaa2d987818207cb1412284a4899d5"
QUERY = "c79fc19c2070c352c9da7d3a8d0b0d97c58d3ce81ac7adefedd5dfe4479e3feb"
BALANCES = "1f9a3ec0f9d4aa93ce7ed4bd6b14984b1db47d3dc964491da8c87d7328bd9c6d"


class Rejected(ValueError):
    """Only fixed diagnostic codes may be returned to a remote caller."""


def digest(value):
    return sha256(canonical(value)).hexdigest()


def query(reference):
    require(digest(reference) == REFERENCE, "different retained reward sample")
    data = dict(reserveBlocks=[r["blockHash"] for r in reference["reserveBalances"]],
                outpoints=[r["outpoint"] for r in reference["outpoints"]])
    require(digest(data) == QUERY, "wrong tracked rewards")
    return data


def _clock(peer):
    dag = peer.call("getBlockDagInfo")
    hashes = dag.get("virtualParentHashes")
    if (dag.get("network") != "testnet-12" or not gate.digest64(dag.get("sink"))
            or not gate.uint(dag.get("virtualDaaScore")) or not isinstance(hashes, list) or not hashes
            or not all(gate.digest64(h) for h in hashes) or len(hashes) != len(set(hashes))):
        raise Rejected("invalid_dag")
    return dag["sink"], dag["virtualDaaScore"], sorted(hashes)


def read(peer, request, cp, virtual, service):
    require(digest(request) == QUERY, "unreviewed reward request")
    who = identity(peer)
    if (any(who[k] != expected for k, expected in gate.IDENTITY.items()) or who["peer"] != service["peer"]
            or not gate.uint(who["importEpoch"]) or who["importEpoch"] != service["importEpoch"]):
        raise Rejected("different_service")
    before = _clock(peer)
    reply = peer.call("getPalwAcceptanceReads", request)
    after = _clock(peer)
    if identity(peer) != who:
        raise Rejected("identity_changed")
    if before[0] != after[0] or before[0] != cp["block"]:
        raise Rejected("selected_tip_moved")
    if before[1] != after[1] or before[1] != virtual or not gate.uint(virtual):
        raise Rejected("virtual_daa_moved")
    if before[2] != after[2]:
        raise Rejected("virtual_parents_moved")
    if not isinstance(reply, dict) or reply.get("available") is not True:
        raise Rejected("balances_unavailable")
    if reply.get("sink") != before[0] or not gate.uint(reply.get("virtualDaa")) or reply["virtualDaa"] != virtual:
        raise Rejected("acceptance_clock_mismatch")
    for field, keys, name in (("outpoints", "outpoints", "outpoint"), ("reserveBalances", "reserveBlocks", "blockHash")):
        rows = reply.get(field)
        if not isinstance(rows, list) or any(not isinstance(x, dict) for x in rows) or [
                row.get(name) for row in rows] != request[keys]:
            raise Rejected("different_reward_set")
    actual = digest({key: reply[key] for key in ("outpoints", "reserveBalances")})
    if actual != BALANCES:
        raise Rejected("tracked_balance_changed")
    return dict(balancesSha256=actual, parentsSha256=digest(before[2]))


def verify_four(rows, units):
    require(set(rows) == set(units) and len(rows) == 4, "need four CLI readings")
    seen = set()
    for unit, row in rows.items():
        result = row.get("result")
        require(row["unit"] == unit and result and result["unit"] == unit and row["signingAllowed"] is False
                and result["signingAuthorized"] is False and result["activationAllowed"] is False,
                "four running ordinary services required")
        tracked = result.get("tracked", {})
        require(tracked.get("balancesSha256") == BALANCES and re.fullmatch("[0-9a-f]{64}", tracked.get("parentsSha256", ""))
                and int(tracked["parentsSha256"], 16), "unverified rewards")
        proof = row["reader"]
        require(gate.uint(proof["importEpoch"]) and re.fullmatch("[0-9a-f]{64}", proof["peerSha256"])
                and int(proof["peerSha256"], 16),
                "invalid reader")
        seen.add(proof["peerSha256"])
    require(len(seen) == 4, "duplicate reader")
    common = {canonical({k: v for k, v in row["result"].items() if k != "unit"}) for row in rows.values()}
    require(len(common) == 1, "ordinary views disagree")
