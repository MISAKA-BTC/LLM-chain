"""Read four T12 nodes before or after standalone FirstEnrollmentV1.

The old-profile diagnostic remains pinned. For a successor, supply the independently
pinned override and native dnsseeder --check-profile receipt. This reader cannot
approve deployment, sign, or infer service eligibility from a successful read.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
from hashlib import sha256, sha3_512
import json
import os
import stat
from pathlib import Path
import re
import struct

from review_smol_committee_terms import read_manifest, SEAT_PRINCIPAL
from smol_admission_carriers import SERVICE_MANIFEST, point
import testnet12_mad2_first_preflight as first
import testnet12_selected_carrier as carrier
from testnet12_public_fence_observe import WsRpc, observe, selected, read_committed_court_rows
import testnet12_public_fence_preflight as gate
from testnet12_public_fence_preflight import require, uint

SERVICE_SEATS = Path(__file__).resolve().parents[2] / "docs/evidence/palw/testnet12-mad2-service-seats-public.json"
DOMAIN = b"MISAKA/testnet-12/MAD2/first-enrollment/v1"


def check_inputs(old_bytes, native_bytes, native_digest, successor=None, successor_digest=None):
    require(sha256(old_bytes).hexdigest() == gate.PROFILE_SHA256, "wrong_original_profile")
    require(sha256(native_bytes).hexdigest() == native_digest, "wrong_native_receipt")
    report = first.document(native_bytes)
    require(report["network"] == "testnet-12" and report["identity"] == first.PRIOR_IDENTITY
            and report["genesis"] == gate.IDENTITY["genesis"], "unexpected_chain")
    identity = {k: report[k] for k in gate.IDENTITY}
    if successor is None:
        require(successor_digest is None and identity == gate.IDENTITY, "unexpected_original_ids")
        return identity, None
    require(sha256(successor).hexdigest() == successor_digest, "wrong_successor_profile")
    for k in ("params", "schedule"):
        require(re.fullmatch("[0-9a-f]{64}", identity[k]) and int(identity[k], 16)
                and identity[k] != gate.IDENTITY[k], "missing_successor_ids")
    candidate = first.document(successor)
    stage = candidate[first.STAGE]
    # Only validate the standalone descriptor. Actual parent selection is
    # checked against the active chain, not inferred from the override.
    first.validate_overlay(first.document(old_bytes), candidate)
    return identity, stage


def encoded(stage):
    """Borsh FirstEnrollmentV1, including the four fields of CapacityAnchorV1."""
    a = stage["adoption_anchor"]
    return b"".join([struct.pack("<H", stage["version"]), bytes.fromhex(stage["network"]),
                     bytes.fromhex(stage["genesis"]), struct.pack("<Q", stage["activation_daa"]),
                     bytes.fromhex(a["block"]), struct.pack("<QQ", a["daa_score"], a["blue_score"]),
                     bytes.fromhex(a["palw_state"]), bytes.fromhex(stage["prior_params_id"]),
                     bytes.fromhex(stage["prior_schedule_id"]), bytes.fromhex(stage["prior_identity_id"]),
                     bytes.fromhex(stage["admission_plan"])])


def pending_anchor(cp, block, daa, blue):
    if cp["block"] == block:
        require((cp["daa"], cp["blue"]) == (daa, blue), "wrong_anchor_scores")
        return True
    require(cp["blue"] < blue and cp["daa"] <= daa, "missed_or_detached_anchor")
    return False


def check_first_opening(opening, generation, authority, network, block):
    # fund_terms stores assignment and bond consents without carrier tags.
    # Check public commitments only. The node validates signatures and UTXOs.
    key, seats = 2592, 4
    stride = 68 + 2 * key + 4627
    body = opening[4:]
    require(len(body) == 84 + seats * (key + stride), "wrong_first_opening_size")
    epoch, safety, resume, _ = struct.unpack("<Q64s64sQ", generation)
    current, marker, policy, version = struct.unpack("<64s64s64sQ", authority)
    require(body[:84] == policy + struct.pack(">QQI", version, epoch, 1), "wrong_first_terms")
    keys = [body[i:i+key] for i in range(84, 84 + seats * key, key)]
    consents = range(84 + seats * key, len(body), stride)
    require(len({body[i:i+68] for i in consents}) == seats, "duplicate_first_bond")
    if current == block:
        prefix = b"MISAKA/private/MAD2/MODEL_ADMISSION/authority/v1" + bytes.fromhex(network)
        require(sha3_512(prefix + body[72:84] + b"".join(keys)).digest() == marker, "wrong_first_marker")
    for offset, expected in ((68, safety), (68 + key, resume)):
        group = [body[i+offset:i+offset+key] for i in consents]
        prefix = b"MISAKA/private/MODEL_SAFETY/assignment/v1"
        require(sha3_512(prefix + body[72:84] + b"".join(group)).digest() == expected, "wrong_first_assignment")
        keys.extend(group)
    require(len(set(keys)) == 3 * seats, "reused_first_role_key")


def history(rows, stage, parent_daa):
    counts = gate.history_counts(rows)
    if stage is None:
        require(not counts["boundary"] and not counts["registration"], "unexpected_first_history")
        return dict(counts=counts, phase="original")
    start = stage["activation_daa"]
    if parent_daa < start:
        require(not any(counts.values()), "prior_committee_history")
        return dict(counts=counts, phase="before_boundary")
    raw = encoded(stage)
    require(rows.get(gate.MAD2_EXACT["boundary"]) == raw, "wrong_committed_boundary")
    stage_id = sha3_512(DOMAIN + raw).digest()
    result = dict(counts=counts, stageId=stage_id.hex(), phase="boundary_only")
    if not counts["registration"]:
        require(sum(counts.values()) == 1, "incomplete_registration_history")
        return result
    record = rows[gate.MAD2_EXACT["registration"]]
    require(len(record) == 136 and record[:64] == stage_id, "wrong_registration_stage")
    block, daa = record[64:128], int.from_bytes(record[128:], "little")
    generation = rows.get(gate.MAD2_PREFIX["generation"] + block, b"")
    opening = rows.get(gate.MAD2_PREFIX["opening"] + block, b"")
    end = start + first.SERVICE_DURATION
    authority = rows.get(gate.MAD2_EXACT["authority"], b"")
    require(len(authority) == 200 and all(any(authority[i:i+64]) for i in (0,64,128)),
            "malformed_committed_authority")
    require(any(block) and start <= daa < end and daa <= parent_daa
            and len(generation) == 144 and int.from_bytes(generation[-8:], "little") == end
            and len(opening) > 4 and int.from_bytes(opening[:4], "little") == len(opening)-4,
            "inconsistent_first_generation")
    check_first_opening(opening, generation, authority, stage["network"], block)
    result.update(phase="registered", registrationBlock=block.hex(), registrationDaa=daa, serviceEnd=end)
    return result


def crossing(peer, stage):
    a = stage["adoption_anchor"]
    parent = selected(peer, a["block"])
    require((parent["daa"], parent["blue"]) == (a["daa_score"], a["blue_score"]), "anchor_scores")
    page = peer.call("getVirtualChainFromBlock", dict(startHash=a["block"], includeAcceptedTransactionIds=False,
                                                     minConfirmationCount=None))
    require(not page["removedChainBlockHashes"] and page["addedChainBlockHashes"], "anchor_not_selected")
    child = selected(peer, page["addedChainBlockHashes"][0])
    start = stage["activation_daa"]
    require(child["parent"] == a["block"] and child["palwCommitment"] == a["palw_state"]
            and child["blue"] > parent["blue"] and start <= child["daa"] < start + first.SERVICE_DURATION,
            "wrong_first_crossing")
    before = read_committed_court_rows(peer, dict(child, parentStateRoot=child["palwCommitment"]))
    require(not any(gate.history_counts(before).values()), "anchor_already_used")
    return child


def model_digest(data):
    # Keep the public summary compact while comparing the entire opening,
    # authority, decision, competing quorums and allocation across services.
    return sha256(json.dumps(data, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()).hexdigest()


def model_status(peer, model, cp, virtual):
    reply = peer.call("getPalwFenceSchedule", dict(view="mad2-admission", key=model))
    require(reply["available"] is True and reply["found"] is True, "unavailable_model")
    row = first.document(reply["viewJson"].encode())
    gate.check_authority_receipt(row)
    now = max(virtual, min(cp["daa"] + 1, first.MAX))
    require(row["kind"] == "palwMad2Admission" and row["selectedBlock"] == cp["block"]
            and uint(row["selectedDaa"]) and row["selectedDaa"] == cp["daa"]
            and uint(row["nowDaa"]) and uint(reply["nowDaa"]) and row["nowDaa"] == now == reply["nowDaa"],
            "model_clock_changed")
    data = row["model"]
    flags = ("authorized", "miningAuthorized", "marketExists", "marketMigrationPending", "stopped", "burnPaused")
    require(data["model"] == model and all(type(data[k]) is bool for k in flags)
            and (data["effectiveAdmissionYes"] is None or type(data["effectiveAdmissionYes"]) is bool)
            and (data["marketMigrationWaitingClaim"] is None or gate.digest64(data["marketMigrationWaitingClaim"])),
            "invalid_model_status")
    require((not data["miningAuthorized"] or data["authorized"])
            and (not data["authorized"] or not data["stopped"])
            and (not data["burnPaused"] or data["stopped"]), "contradictory_model_authorization")
    # A pending migration may still be scanning holders, with no waiting claim.
    # The transition installing the live MOE3 market removes the pending row.
    require(not (data["marketExists"] and data["marketMigrationPending"])
            and (data["marketMigrationWaitingClaim"] is None or data["marketMigrationPending"]),
            "contradictory_market_migration")
    alloc = data["selectedEpochAllocation"]
    epoch = data["selectedAllocationEpoch"]
    boundary = data["nextAllocationBoundaryDaa"]
    require((epoch is None or uint(epoch)) and (boundary is None or uint(boundary) and boundary > cp["daa"]),
            "invalid_allocation_clock")
    if alloc is not None:
        require(all(uint(alloc[k]) for k in ("epoch", "epochStartDaa", "availableSompi"))
                and (alloc["availableBlockUnits"] is None or uint(alloc["availableBlockUnits"]))
                and alloc["epoch"] == epoch and alloc["epochStartDaa"] <= cp["daa"], "wrong_allocation_epoch")
    # The original 2b67d21d6 RPC omitted this field. Preserve unknown explicitly.
    active = row.get("commonAdmissionActive")
    require(type(active) is bool or ("commonAdmissionActive" not in row
            and all(cp.get(k) == v for k, v in gate.IDENTITY.items())), "missing_common_admission_clock")
    status = {k: data[k] for k in (*flags, "marketMigrationWaitingClaim", "effectiveAdmissionYes",
                                                  "selectedEpochAllocation", "selectedAllocationEpoch",
                                                  "nextAllocationBoundaryDaa")}
    return row["authority"], dict(status, nowDaa=now, commonAdmissionActive=active, modelViewSha256=model_digest(data))


def authority_transition(rows, current, cp, stage=None):
    prior = rows.get(gate.MAD2_EXACT["authority"])
    if prior is None:
        if current is not None:
            require(current["block"] == cp["block"], "wrong_new_authority")
            if stage:
                start = stage["activation_daa"]
                require(start <= cp["daa"] < start + first.SERVICE_DURATION, "outside_first_term")
        return
    require(current is not None, "lost_authority")
    require(len(prior) == 200, "malformed_parent_authority")
    block, marker, policy, version = struct.unpack("<64s64s64sQ", prior)
    require(current["policy"] == policy.hex() and current["version"] == version, "changed_authority_policy")
    if current["block"] == block.hex():
        require(current["rosterMarker"] == marker.hex(), "changed_authority_marker")
    else:
        require(current["block"] == cp["block"], "wrong_rotation_block")


def accepted_child(peer, receipt):
    """Check acceptance at the first selected child, including same-DAA edges."""
    block = receipt["block"]
    path = peer.call("getVirtualChainFromBlock", dict(startHash=block, includeAcceptedTransactionIds=True,
                                                      minConfirmationCount=None))
    added, groups = path["addedChainBlockHashes"], path["acceptedTransactionIds"]
    require(path["removedChainBlockHashes"] == [] and added and groups
            and len(added) == len(groups) and groups[0]["acceptingBlockHash"] == added[0], "missing_first_acceptance_group")
    child = selected(peer, added[0], with_acceptance=True)
    require(child["parent"] == block and child["blue"] > receipt["blue"] and child["daa"] >= receipt["daa"],
            "wrong_first_acceptance_child")
    accepted = groups[0]["acceptedTransactionIds"]
    require(isinstance(accepted, list) and all(gate.digest64(txid) for txid in accepted)
            and len(set(accepted)) == len(accepted), "invalid_accepted_ids")
    return child, set(accepted)


def check_service_rows(committed, latest, receipt, release, seats):
    # model_service::bind encodes ordered keys in big endian and Borsh values in little endian.
    # The due queue is swept and activity changes later. Compare these at enrollment only.
    block = bytes.fromhex(receipt["block"])
    operators = []
    for slot, seat in enumerate(seats):
        suffix = block + struct.pack(">I", slot)
        key = gate.MAD2_PREFIX["seat"] + suffix
        value = committed.get(key, b"")
        bond = seat["bond"]
        expected = bytes.fromhex(bond["transactionId"]) + struct.pack("<IQQ", bond["index"], SEAT_PRINCIPAL, release)
        require(value[64:] == expected and any(value[:64]) and value == latest.get(key), "wrong_service_reservation")
        operators.append(value[:64].hex())
        due = gate.MAD2_PREFIX["due"] + struct.pack(">Q", release) + suffix
        require(committed.get(due) == block + struct.pack("<I", slot), "wrong_service_release")
        require(committed.get(gate.MAD2_PREFIX["activity"] + suffix) == struct.pack("<Q", receipt["daa"]),
                "wrong_service_activity")
    require(len(set(operators)) == 4, "reused_service_operator")
    return operators


def verify_first_commitments(body, block, accepted, child_root):
    """Recompute the two roots from an ordered body and the whole first acceptance group."""
    header, txs = body["header"], body["transactions"]
    ids = [tx["verboseData"]["transactionId"] for tx in txs]
    require(ids and ids == body["verboseData"]["transactionIds"] and len(ids) == len(set(ids)) and all(gate.digest64(t) for t in ids),
            "first_block_transaction_ids")
    # The registration block commits its own body, but its first selected
    # child commits all accepted IDs, including unrelated merge transactions.
    # Neither the verbose hashes nor membership of the two IDs binds both.
    require(carrier.chained(header["acceptedIdMerkleRoot"], accepted) == child_root,
            "wrong_first_acceptance_root")
    hashes = {}
    for txid, tx in zip(ids, txs, strict=True):
        try:
            digest = carrier.transaction_hash(tx)
            identity = carrier.transaction_hash(tx, identifier=True)
        except (KeyError, TypeError, OverflowError) as exc:
            raise ValueError("incomplete first submission transaction") from exc
        require(identity == txid
                and tx["verboseData"].get("hash") == digest
                and tx["verboseData"]["blockHash"] == block, "different signed first submission body")
        hashes[txid] = digest
    require(carrier.root((bytes.fromhex(hashes[t]) for t in ids), carrier.BODY).hex() == header["hashMerkleRoot"],
            "wrong_first_body_root")
    return hashes


def registration_pair(peer, receipt, accepted, stage, opening, manifest, *, child_root):
    """Check this deployment's ordered roster and two carriers. Not a general consensus rule."""
    terms = bytes.fromhex(manifest["mad2TermsHex"])
    require(stage["admission_plan"] == manifest["planId"] and opening[4:].startswith(terms),
            "unexpected_first_ballot_roster")
    consent = opening[4+len(terms):]
    bonds = set()
    stride = 68 + 2 * 2592 + 4627
    require(len(consent) == 4 * stride, "wrong_first_consent_length")
    for slot, seat in enumerate(manifest["serviceSeats"]):
        bond = seat["bond"]
        bonds.add(point(bond))
        role = (bytes.fromhex(bond["transactionId"]) + struct.pack("<I", bond["index"])
                + bytes.fromhex(seat["stopKeyHex"]) + bytes.fromhex(seat["resumeKeyHex"]))
        require(consent[slot*stride:].startswith(role), "unexpected_first_service_seat")
    body = peer.call("getBlock", dict(hash=receipt["block"], includeTransactions=True))["block"]
    header, view, txs = body["header"], body["verboseData"], body["transactions"]
    require(header["hash"] == view["hash"] == receipt["block"] and view["isChainBlock"] is True
            and view["isHeaderOnly"] is False and view["selectedParentHash"] == receipt["parent"]
            and header["daaScore"] == receipt["daa"] and header["blueScore"] == receipt["blue"],
            "wrong_first_block_body")
    hashes = verify_first_commitments(body, receipt["block"], accepted, child_root)
    expected = [bytes.fromhex(manifest["mad2EnrollmentPayloadHex"]), b"MAD2BD01" + consent]
    found = {}
    for txid, tx in zip(hashes, txs, strict=True):
        if tx["subnetworkId"] != "4b" + "00"*19:
            continue
        data = bytes.fromhex(tx["payload"])
        if not data.startswith((b"MAD2AU01", b"MAD2BD01")):
            continue
        require(data in expected and data not in found and tx["verboseData"]["blockHash"] == receipt["block"],
                "unexpected_first_carrier")
        require(txid in accepted, "first_carrier_not_accepted")
        require(len(tx["inputs"]) == 1, "wrong_first_fee_inputs")
        found[data] = (txid, point(tx["inputs"][0]["previousOutpoint"]))
    require(len(found) == 2, "incomplete_first_pair")
    pair, inputs = zip(*(found[data] for data in expected))
    require(len(set(inputs)) == 2 and bonds.isdisjoint(inputs), "reused_first_fee_or_service_bond")
    return dict(transactionHashes=[hashes[t] for t in pair], enrollmentId=pair[0], consentId=pair[1], feeInputSha256=[sha256(i.encode()).hexdigest() for i in inputs],
                openingSha256=sha256(opening).hexdigest(), manifestSha256=SERVICE_MANIFEST,
                matchedSeats=len(bonds), ownerSignaturesIndependentlyVerified=False)


def load_intent(path, pinned_sha256, packet_blake2b, epoch):
    def open_record(name, flags):
        return os.open(name, flags | os.O_NOFOLLOW | os.O_NONBLOCK)

    with open(path, "rb", opener=open_record) as stream:
        require(stat.S_ISREG(os.fstat(stream.fileno()).st_mode), "invalid first submission file")
        return read_intent(stream.read(8193), pinned_sha256, packet_blake2b, epoch)


def read_intent(raw, pinned_sha256, packet_blake2b, epoch):
    """Decode the local heartbeat reservation, never an authorization to retry."""
    require(0 < len(raw) <= 8192 and sha256(raw).hexdigest() == pinned_sha256, "wrong first submission digest")
    record = json.loads(raw.decode("utf8"), object_pairs_hook=gate.unique_object)
    require(type(record) is dict and set(record) == {"version", "enrollment", "child", "importEpoch", "packetBlake2b"}
            and uint(record["version"]) and record["version"] == 1 and gate.digest64(record["child"])
            and uint(epoch) and uint(record["importEpoch"]) and record["importEpoch"] == epoch
            and gate.digest64(packet_blake2b) and record["packetBlake2b"] == packet_blake2b, "wrong first submission")
    item = record["enrollment"]
    require(type(item) is dict and set(item) == {"stageId", "parent", "reviewedParent", "marker", "deadlineExclusive",
            "transactionIds", "transactionHashes", "feeInputs"} and uint(item["deadlineExclusive"])
            and all(gate.digest64(item[k]) for k in ("stageId", "parent", "reviewedParent", "marker"))
            and len({item["parent"], item["reviewedParent"], record["child"]}) == 3, "invalid enrollment record")
    for field in ("transactionIds", "transactionHashes"):
        values = item[field]
        require(type(values) is list and len(values) == 2 and all(map(gate.digest64, values))
                and values[0] != values[1], "invalid first transaction pair")
    fees = item["feeInputs"]
    require(type(fees) is list and len(fees) == 2 and all(type(row) is dict
            and set(row) == {"transactionId", "index"} and gate.digest64(row["transactionId"]) for row in fees)
            and point(fees[0]) != point(fees[1]), "invalid first submission inputs")
    return dict(record, sha256=pinned_sha256)


def reconcile(peer, cp, receipt, original, authority, pair, submission):
    item = submission["enrollment"]
    require(receipt["block"] == submission["child"] and receipt["parent"] == item["parent"]
            and selected(peer, item["parent"])["parent"] == item["reviewedParent"]
            and original["stageId"] == item["stageId"] and original["serviceEnd"] == item["deadlineExclusive"]
            and authority[64:128].hex() == item["marker"], "different first submission lineage")
    inputs = [point(row) for row in item["feeInputs"]]
    require([pair["enrollmentId"], pair["consentId"]] == item["transactionIds"]
            and pair["transactionHashes"] == item["transactionHashes"]
            and pair["feeInputSha256"] == [sha256(i.encode()).hexdigest() for i in inputs],
            "different signed first submission")
    reply = peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=inputs))
    coins = reply["outpoints"]
    require(reply["available"] is True and reply["sink"] == cp["block"] and uint(reply["virtualDaa"])
            and reply["reserveBalances"] == [] and [c["outpoint"] for c in coins] == inputs
            and all(c["present"] is False for c in coins), "unresolved first submission inputs")
    return dict(intentSha256=submission["sha256"], virtualDaa=reply["virtualDaa"],
                feeInputsAbsent=True, resendAuthorized=False)


def registration_evidence(peer, receipt, rows, stage, cp, *, owner_stage_id=None, submission=None):
    child, accepted = accepted_child(peer, receipt)
    require(child["blue"] < cp["blue"] or child["block"] == cp["block"], "acceptance_beyond_observation")
    committed = read_committed_court_rows(peer, dict(child, parentStateRoot=child["palwCommitment"]))
    block = bytes.fromhex(receipt["block"])
    opening = gate.MAD2_PREFIX["opening"] + block
    first_view = history(committed, stage, receipt["daa"])
    require(first_view["phase"] == "registered" and first_view["registrationBlock"] == receipt["block"]
            and committed[gate.MAD2_EXACT["authority"]][:64] == block, "missing_original_authority")
    # A later rotation may replace the current authority, never the first opening.
    for key in (gate.MAD2_EXACT["registration"], gate.MAD2_PREFIX["generation"] + block, opening):
        require(committed[key] == rows[key], "changed_first_registration_history")
    manifest_bytes = SERVICE_SEATS.read_bytes()
    manifest = read_manifest(stage["activation_daa"], manifest_bytes)
    pair = registration_pair(peer, receipt, accepted, stage, committed[opening], manifest,
                             child_root=child["acceptedIdMerkleRoot"])
    release = first_view["serviceEnd"] + first.EVIDENCE_WINDOW
    operators = check_service_rows(committed, rows, receipt, release, manifest["serviceSeats"])
    if owner_stage_id is not None:
        from testnet12_mad2_consent import audit
        require(owner_stage_id == first_view["stageId"], "different original boundary")
        pair.update(audit(peer, receipt, stage, manifest_bytes, manifest, committed[opening], operators, committed))
    if submission is not None:
        require(owner_stage_id is not None and pair["ownerSignaturesIndependentlyVerified"] is True,
                "first submission requires original owner checks")
        pair["submission"] = reconcile(peer, cp, receipt, first_view, committed[gate.MAD2_EXACT["authority"]],
                                       pair, submission)
    else:
        pair.pop("transactionHashes")
    return dict(serviceOperators=operators, releaseDaa=release, acceptedAt=child["block"],
                registrationRoot=child["palwCommitment"], **pair)


def collect(peers, identity, stage, models, *, owner_stage_id=None, submission=None):
    if owner_stage_id is not None:
        require(stage is not None and sha3_512(DOMAIN + encoded(stage)).hexdigest() == owner_stage_id,
                "wrong owner review boundary")

    if submission is not None:
        require(owner_stage_id is not None and submission["enrollment"]["stageId"] == owner_stage_id,
                "missing or changed first submission boundary")

    def inspect(peer, cp, parent, rows):
        return inspect_history(peer, cp, parent, rows, stage, owner_stage_id=owner_stage_id, submission=submission)

    report = collect_four(peers, identity, models, inspect, stage)
    if submission is not None:
        require(report["history"]["pair"]["submission"]["virtualDaa"] == report["before"]["nodes"][0]["virtualDaa"],
                "first submission input clock changed")
    return report


def inspect_history(peer, cp, parent, rows, stage, *, owner_stage_id=None, submission=None):
    view = history(rows, stage, parent["daa"])
    edge = crossing(peer, stage) if stage and cp["daa"] >= stage["activation_daa"] else None
    if stage and edge is None:
        a = stage["adoption_anchor"]
        if pending_anchor(cp, a["block"], a["daa_score"], a["blue_score"]):
            view["phase"] = "awaiting_child_of_anchor"
    if edge and parent["daa"] < stage["activation_daa"]:
        require(edge["block"] == cp["block"] and cp["parent"] == stage["adoption_anchor"]["block"],
                "unexpected_crossing_tip")
        view["phase"] = "awaiting_child_of_crossing"
    if submission is not None:
        require(view["phase"] == "registered", "first submission unresolved; preserve inputs and do not retry")
    if view["phase"] == "registered":
        receipt = selected(peer, view["registrationBlock"])
        require(receipt["daa"] == view["registrationDaa"] and receipt["blue"] <= parent["blue"],
                "wrong_registration_block")
        view["pair"] = registration_evidence(peer, receipt, rows, stage, cp, owner_stage_id=owner_stage_id,
                                              submission=submission)
    return dict(history=view, crossing=edge)


def read_peer(peer, cp, virtual, models, inspect, stage):
    parent = selected(peer, cp["parent"])
    require(parent["daa"] == cp["parentDaa"], "parent_daa_changed")
    rows = read_committed_court_rows(peer, cp)
    evidence = inspect(peer, cp, parent, rows)
    readings = [model_status(peer, key, cp, virtual) for key in models]
    authority = readings[0][0]
    require(all(same == authority for same, _ in readings), "model_authorities_differ")
    authority_transition(rows, authority, cp, stage)
    return dict(parent=parent, **evidence, currentAuthority=authority,
                models=dict(zip(models, (v for _, v in readings), strict=True)))


def collect_four(peers, identity, models, inspect, stage=None):
    """Read one committed parent per peer inside the same pair of stable snapshots."""
    gate.validate_model_ids(models)
    require(len(peers) == 4, "four_peers_required")
    block = peers[0].call("getBlockDagInfo")["sink"]

    def read(peer, cp, virtual):
        return read_peer(peer, cp, virtual, models, inspect, stage)

    return collect_phases(peers, identity, block, observe, read)


def collect_phases(peers, identity, block, read_fleet, read):
    """Two complete, matched fleet snapshots enclosing every per-peer read."""
    require(len(peers) == 4, "four_peers_required")

    def snapshot(pool):
        report = read_fleet(peers, block, map_peers=pool.map, include_selected_daa=True, include_parent_daa=True)
        cp = report["checkpoint"]
        for item in [cp, *report["nodes"]]:
            require(all(item[k] == identity[k] for k in gate.IDENTITY), "wrong_live_profile")
        require(cp["palwCommitment"] == cp["parentStateRoot"] and cp["parentDaa"] <= cp["daa"],
                "wrong_live_parent")
        nodes = report["nodes"]
        require(all(n["sink"] == block and uint(n["importEpoch"]) and uint(n["selectedDaa"])
                    and n["selectedDaa"] == cp["daa"] and uint(n["virtualDaa"])
                    and n["virtualDaa"] >= cp["daa"] for n in nodes)
                and len({n["virtualDaa"] for n in nodes}) == 1, "tip_changed")
        return report

    with ThreadPoolExecutor(4) as pool:
        before = snapshot(pool)
        cp, virtual = before["checkpoint"], before["nodes"][0]["virtualDaa"]
        results = list(pool.map(lambda peer: read(peer, cp, virtual), peers))
        after = snapshot(pool)
    require(before["nodes"] == after["nodes"] and before["checkpoint"] == after["checkpoint"], "import_or_tip_changed")
    require(len({json.dumps(v, sort_keys=True, allow_nan=False) for v in results}) == 1, "peer_views_differ")
    return dict(diagnosticOnly=True, activationAllowed=False, signingAuthorized=False,
                nativeInvocationProven=False, before=before, after=after,
                matchingPeers=4, miningAuthorized=sum(v["miningAuthorized"] for v in results[0]["models"].values()),
                **results[0])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--original", required=True, type=Path)
    parser.add_argument("--native", type=Path, required=True)
    parser.add_argument("--native-sha256", required=True)
    parser.add_argument("--successor", type=Path)
    parser.add_argument("--successor-sha256")
    parser.add_argument("--owner-stage-id", help="independent FirstEnrollmentV1 ID for signature and lot checks")
    parser.add_argument("--first-submit", type=Path)
    parser.add_argument("--first-submit-sha256")
    parser.add_argument("--packet-blake2b")
    parser.add_argument("--submit-epoch", type=int)
    parser.add_argument("--model-id", action="append", required=True)
    parser.add_argument("--ports", type=int, nargs=4, required=True)
    args = parser.parse_args()
    require(len(set(args.ports)) == 4 and all(0 < port < 65536 for port in args.ports), "invalid_ports")
    identity, stage = check_inputs(args.original.read_bytes(), args.native.read_bytes(), args.native_sha256,
                                   args.successor.read_bytes() if args.successor else None, args.successor_sha256)
    submission = None
    pins = args.first_submit, args.first_submit_sha256, args.packet_blake2b, args.submit_epoch
    if any(pin is not None for pin in pins):
        require(all(pin is not None for pin in pins) and args.owner_stage_id, "incomplete submission pins")
        submission = load_intent(*pins)
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=p, timeout=120))) for p in args.ports]
        report = collect(peers, identity, stage, args.model_id, owner_stage_id=args.owner_stage_id,
                         submission=submission)
    if submission is not None:
        require(load_intent(*pins) == submission, "changed first submission record")
    print(json.dumps(dict(report, nativeSha256=args.native_sha256, successorSha256=args.successor_sha256),
                     sort_keys=True, allow_nan=False))


if __name__ == "__main__":
    main()
