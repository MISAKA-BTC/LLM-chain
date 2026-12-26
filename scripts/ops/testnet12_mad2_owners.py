"""Coordinate the four native Testnet12 consent commands after a live boundary.

The caller supplies authenticated, pinned VPS commands and a fresh running.collect
reader. A callback failure may follow a durable signature. Preserve that host's
original CLI journal. This module never reads seeds, spends or submits.
"""
from concurrent.futures import ThreadPoolExecutor
from copy import deepcopy
from hashlib import sha3_512
import re

from review_smol_committee_terms import SERVICE_DURATION, consent_messages, verify_review
from testnet12_mad2_consent import check_signatures, outpoint
from testnet12_mad2_follow import DOMAIN, SERVICE_SEATS, encoded, first, gate, read_manifest, require
from testnet12_mad2_handoff import same
from testnet12_mad2_seats import HOSTS, CUSTODY, compare


def signing_point(stage, live):
    cut = stage["activation_daa"]
    require(stage["genesis"] == gate.IDENTITY["genesis"] and stage["version"] == 1
            and stage["network"] == first.network_domain(stage["genesis"])
            and stage["prior_identity_id"] == first.PRIOR_IDENTITY
            and stage["prior_params_id"] == gate.IDENTITY["params"]
            and stage["prior_schedule_id"] == gate.IDENTITY["schedule"]
            and gate.ORIGINAL_SERVICE_END <= stage["adoption_anchor"]["daa_score"] < cut,
            "wrong first contract")
    report = live["history"]
    require(live["matchingPeers"] == live["matchedServices"] == 4
            and report["phase"] == "boundary_only" and live["currentAuthority"] is None
            and report["stageId"] == sha3_512(DOMAIN + encoded(stage)).hexdigest()
            and same(report["counts"], dict(gate.history_counts({}), boundary=1)),
            "missing unused first boundary")
    before, after = live["before"], live["after"]
    cp, nodes = before["checkpoint"], before["nodes"]
    require(same(cp, after["checkpoint"]) and same(nodes, after["nodes"])
            and len(nodes) == len({n["peer"] for n in nodes}) == 4, "changed or duplicate peer")
    services = live["serviceObservations"]
    require(len(services) == 4 and all(row["activationDaa"] == cut for row in services.values())
            and {row["service"]["peer"] for row in services.values()} == {n["peer"] for n in nodes},
            "services differ from observed peers")
    epochs = {n["peer"]: n.get("importEpoch") for n in nodes}
    require(all(gate.uint(n.get("selectedDaa")) and n["selectedDaa"] == cp["daa"]
                and gate.uint(n.get("importEpoch")) for n in nodes)
            and all(same(row["service"].get("importEpoch"), epochs[row["service"]["peer"]])
                    for row in services.values()), "different selected DAA or service import epoch")
    anchor, child, parent = stage["adoption_anchor"], live["crossing"], live["parent"]
    require(all(gate.digest64(v["block"]) and v["block"] != anchor["block"] for v in (child, parent, cp))
            and child["parent"] == anchor["block"] and child["palwCommitment"] == anchor["palw_state"]
            and child["blue"] > anchor["blue_score"] and anchor["daa_score"] < cut <= child["daa"]
            and cp["parent"] == parent["block"] and cp["parentDaa"] == parent["daa"]
            and child["daa"] <= parent["daa"] <= cp["daa"]
            and child["blue"] <= parent["blue"] < cp["blue"]
            and (same(child, parent) or (child["block"] != parent["block"] and child["blue"] < parent["blue"]))
            and cp["block"] not in (child["block"], parent["block"]),
            "need committed first child and following header")
    clock = nodes[0]["virtualDaa"]
    require(gate.uint(clock) and cp["daa"] <= clock < cut + SERVICE_DURATION
            and all(n["sink"] == cp["block"] and n["virtualDaa"] == clock for n in nodes),
            "expired or different candidate clock")
    return dict(tip=cp["block"], virtual=clock, stage=report["stageId"],
                peers=sorted((n["peer"], n["importEpoch"]) for n in nodes),
                checkpoint=deepcopy(cp), crossing=deepcopy(child), parent=deepcopy(parent),
                services=deepcopy(live["serviceObservations"]))


def collect(stage, owners, seats, *, observe, review, sign):
    """Call sign(host, pinned_tip, slot, digest) only following all four reviews.

    Supply owners from read_owners on the same selected branch, and seats from
    authenticated local checks. The returned list is CLI input, never a vote.
    """
    cut = stage["activation_daa"]
    manifest = SERVICE_SEATS.read_bytes()
    descriptor = read_manifest(cut, manifest)
    require(stage["admission_plan"] == descriptor["planId"], "plan changed")
    compare(cut, owners, seats)
    point = signing_point(stage, observe())
    tip = point["tip"]
    messages = consent_messages(cut, manifest)
    with ThreadPoolExecutor(4) as pool:
        for result in pool.map(lambda host: review(host, tip), HOSTS):
            verify_review(cut, manifest, result)
        require(same(point, signing_point(stage, observe())), "tip moved during owner review")

        def request(host_index):
            # The final two owners share a custody host but have separate keys and journals.
            return [sign(HOSTS[host_index], tip, i, msg["message"]) for i, msg in enumerate(messages)
                    if CUSTODY[i] == host_index]

        replies = [r for group in pool.map(request, sorted(set(CUSTODY))) for r in group]
    verify_replies(owners, messages, descriptor, replies)
    require(same(point, signing_point(stage, observe())), "tip moved after consent; retain original journals")
    return replies


def verify_replies(owners, messages, descriptor, replies):
    """Verify all original owners and return the ordered consent payload."""
    body = bytearray()
    for row, msg, seat in zip(replies, messages, descriptor["serviceSeats"], strict=True):
        require(set(row) == {"message", "slot", "signatureHex"} and type(row["slot"]) is int
                and row["slot"] == msg["slot"] and row["message"] == msg["message"]
                and re.fullmatch(r"[0-9a-f]{9254}", row["signatureHex"]), "wrong consent response")
        body.extend(outpoint(seat) + bytes.fromhex(seat["stopKeyHex"] + seat["resumeKeyHex"] + row["signatureHex"]))
    check_signatures(owners, messages, bytes(body))
    return b"MAD2BD01" + body
