"""Bind a saved earned-service Job spend to the holder's public V1 journals.

A historical consistency check. Does not grant authority, sign or submit.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import hashlib
import json
from pathlib import Path
import re
import struct
import sys

import t13_payment_reuse as reuse
import t13_income_authority as authority
from palw_fleet_pin import read_checkpoint
from t13_market_rewards import PaidPeerRpc, amount, hash64, local_fleet, pin, require, resident, selected

# Only the existing one-input resident Job reservation, never a booking/group.
RESERVATION = struct.Struct("<64s64sI64sIBQQQ64sQQ")
OBSERVATION = struct.Struct("<H64s64s64s64sI64sQ64sIQ64s64sQ")
EARNED_SERVICE_INCOME = 3


class AwaitingWorker(ValueError):
    """No matching publication yet. A malformed or ambiguous publication is terminal."""


def packet_offer(path, expected):
    """Derive only a lookup key. Native acceptance and the full signed bytes must still match."""
    info, wire = resident.read_file(path.absolute(), 12 + 16384 + 3 * 4627, expected["sha256"], True)
    require(info == expected, "Job packet changed")
    return offer_from_wire(wire)


def offer_from_wire(wire):
    """Use precisely JobOfferV1::message's V2 body in JobOfferV1::id's domain."""
    require(wire[:8] == b"FFJOB002" and wire[12:14] == b"\x02\x00", "non-Minimal Job packet")
    size = int.from_bytes(wire[8:12], "little")
    require(2 <= size <= 16384 and len(wire) == 12 + size + 3 * 4627, "wrong Minimal Job packet length")
    return hashlib.sha3_512(b"MISAKA/PALW/MinimalGC2/job-offer/id/v2" + wire[12:12+size]).hexdigest()


def raw(value):
    return bytes.fromhex(hash64(value))


def vector(data):
    return struct.pack("<I", len(data)) + data


def digest(domain, data):
    return hashlib.blake2b(vector(domain) + data).digest()


def identifiers(genesis, worker, template, ordinal, policy):
    trial = digest(b"resident-job-trial/v1", raw(template) + struct.pack("<Q", ordinal))
    action = digest(b"MISAKA/autonomous/funded-action/v1", raw(genesis) + raw(worker) + vector(b"job-" + trial.hex().encode()))
    observation = digest(b"MISAKA/reinvestment-observation/v1", raw(policy) + action)
    return action, observation


def reservation_sources(data, policy, slot):
    """Identify competing inputs, including the worker's variable and grouped records."""
    require(132 <= len(data) <= 16 << 10, "invalid reservation size")
    count = int.from_bytes(data[128:132], "little")
    if count:
        point = struct.Struct("<64sI")
        require(count <= 64 and len(data) == RESERVATION.size + (count - 1) * point.size,
                "bad reservation input count")
        end = 132 + count * point.size
        require(data[end] <= 5, "unknown reservation source")
        return [(data[:64], list(point.iter_unpack(data[132:end])), data[end])]
    # Native funding/autonomy_policy/group.rs reserves several slots in one file.
    require(len(data) >= 141 and data[:64] == policy and data[140] >= 2
            and len(data) == 141 + data[140] * RESERVATION.size
            and data[64:128] == hashlib.blake2b(policy + struct.pack("<Q", slot) + data[128:]).digest(),
            "wrong reservation group, slot or checksum")
    members = list(RESERVATION.iter_unpack(data[141:]))
    require(all(row[2] == 1 and row[5] <= 5 for row in members), "invalid grouped source")
    kinds = [row[5] for row in members]
    tag = data[132:140]
    if tag == b"TB1FEE04":
        require(len(members) == 2 and kinds[0] in (0, EARNED_SERVICE_INCOME) and kinds[1] == 0,
                "invalid enrollment hold")
        join, quote = members
        empty = hashlib.blake2b(b"").digest()
        # check_hold and check_enrollment_pair require disjoint actions and
        # inputs at the same selected tip, import epoch and admission DAA.
        require(join[0] != quote[0] and join[1] != empty and quote[1] == empty
                and join[3:5] != quote[3:5] and join[9:] == quote[9:],
                "invalid enrollment hold")
        # The second row is a contingent KEY quote. Its later payment can
        # legitimately have the same action. The quote is not a payment.
        members.pop()
    elif kinds[0] == 0 and all(k == 5 for k in kinds[1:]):
        require(tag == b"TB1FEE02" and len(members) <= 32, "invalid booking group")
    elif len(members) > 4:
        require(tag == b"TB1FEE03" and set(kinds) <= {0, EARNED_SERVICE_INCOME}, "invalid ordinary group")
    else:
        require(tag == b"TB1FEE01", "invalid reservation group")
    return [(row[0], [row[3:5]], row[5]) for row in members]


def locate(directory, previous, worker):
    """Find one historical single-input Job. Names only nominate records for verify()."""
    row = previous["observation"]["receipt"]
    require(previous["phase"] == "unspent" and previous["source"] == "earned_service"
            and row["sourceLive"] is True and row["directSpend"] is None and previous.get("coinbaseAge"),
            "expected a pinned unspent service output")
    network = previous["network"]
    reuse.service_output(row, network["genesis"])
    scope = authority.preflight(directory, worker, network, row)
    require(scope == previous.get("serviceAuthority"), "different prior income authority")
    policy = scope["payerPolicy"]
    source = raw(row["transactionId"]), row["index"]
    receipts, reservations, packets = [], [], []
    actions = set()
    income_prefix = f"autonomous-income-{policy}-"
    reservation_prefix = f"autonomous-reservation-{policy}-"
    remaining = 512 << 20

    def read(path, maximum):
        nonlocal remaining
        info, data = resident.read_file(path.absolute(), min(remaining, maximum), collect=True)
        remaining -= info["bytes"]
        return info, data

    for path in directory.iterdir():
        name = path.name
        packet = resident.JOB_NAME.fullmatch(name)
        if packet:
            require(len(packets) < authority.LIMIT, "too many Job packets")
            action, observation = identifiers(network["genesis"], worker, packet[1], resident.integer(packet[2]), policy)
            packets.append((action, observation, path))
            continue
        if not name.startswith((income_prefix, reservation_prefix)):
            continue
        suffix = name.rsplit("-", 1)[1]
        require(re.fullmatch(r"0|[1-9][0-9]{0,5}", suffix) and int(suffix) < authority.LIMIT,
                "noncanonical payment journal index")
        if name.startswith(income_prefix):
            info, _ = read(path, 64 << 10)
            if info["sha256"] == row["incomeJournalSha256"]:
                receipts.append((path, info))
            continue
        info, data = read(path, 16 << 10)
        for action, sources, kind in reservation_sources(data, raw(policy), int(suffix)):
            if source in sources:
                require(len(data) == RESERVATION.size and kind == EARNED_SERVICE_INCOME,
                        "service payment needs one single-input reservation")
                reservations.append((action, int(suffix), info))
            require(action not in actions and len(actions) < authority.LIMIT, "ambiguous or excess reserved actions")
            actions.add(action)
    require(len(receipts) <= 1 and len(reservations) <= 1, "ambiguous service receipt or reservation")
    if not reservations:
        raise AwaitingWorker("no reservation for the pinned service output yet")
    require(receipts, "missing receipt for an existing reservation")
    action, slot, reservation = reservations[0]
    matches = [(obs, path) for candidate, obs, path in packets if candidate == action]
    if not matches:
        raise AwaitingWorker("no unique resident Job packet for income reservation yet")
    require(len(matches) == 1, "ambiguous resident Job packet for income reservation")
    obs, packet = matches[0]
    packet_pin, _ = read(packet, 1 << 20)
    marker = directory / f"autonomous-reinvested-{obs.hex()}"
    try:
        info, data = read(marker, OBSERVATION.size)
    except FileNotFoundError as exc:
        if marker.is_symlink():
            raise
        raise AwaitingWorker("waiting for worker spend observation") from exc
    require(len(data) == OBSERVATION.size, "incomplete worker observation")
    observed = hash64(OBSERVATION.unpack(data)[-3].hex())
    return dict(packet=packet, packetPin=packet_pin, income=receipts[0][0], incomePin=receipts[0][1],
                slot=slot, observed=observed, reservation=reservation, observation=info)


def follow(peers, manifest, model, claim, activation, *, previous, digest, directory, worker, peer_id,
           recipient, offer=None, successor=None):
    """Resolve public journals and the observation child without any manual index input."""
    resident.hash32(digest)
    require(previous["manifest"] == manifest["manifestSha256"] and previous["claim"] == claim
            and previous["serviceRecipient"] == recipient and previous["model"] == model
            and any(node["peer"] == peer_id for node in previous["nodes"]), "wrong prior worker or payment")
    found = locate(directory, previous, worker)
    if offer is None and successor is None:
        offer = packet_offer(found["packet"], found["packetPin"])
    spent = reuse.collect(peers, manifest, model, claim, activation, previous=previous, offer=offer,
                          successor=successor, custody=directory, worker=worker, recipient=recipient,
                          packet=found["packet"], income_journal=found["income"])
    spent["previousSha256"] = digest
    page = peers[0].call("getVirtualChainFromBlock", dict(startHash=found["observed"],
                         includeAcceptedTransactionIds=False, minConfirmationCount=None))
    added = page["addedChainBlockHashes"]
    require(page["removedChainBlockHashes"] == [] and isinstance(added, list),
            "missing selected child of worker observation")
    if not added:
        raise AwaitingWorker("missing selected child of worker observation")
    result = verify(peers, manifest, spent, directory, worker, peer_id, found["slot"], hash64(added[0]))
    require(result["workerRecord"]["observedAt"] == found["observed"]
            and locate(directory, previous, worker) == found, "payment journals changed during discovery")
    return dict(spent, workerVerification=result)


def journals(directory, spent, worker, slot, epoch):
    row = spent["observation"]["receipt"]
    spend = row["directSpend"]
    packet, income = spent["journal"], spent["incomeJournal"]
    require(type(slot) is int and 0 <= slot < 131072, "reservation index outside the policy limit")
    packet_id = re.fullmatch(r"resident-job-([a-f0-9]{128})-(0|[1-9][0-9]{0,19})\.signed", packet["file"])
    income_id = re.fullmatch(r"autonomous-income-([a-f0-9]{128})-(0|[1-9][0-9]{0,9})", income["file"])
    require(packet_id and income_id, "expected one public Job and income journal")
    policy = income_id[1]
    action, observation = identifiers(spent["network"]["genesis"], worker, packet_id[1],
                                      resident.integer(packet_id[2]), policy)
    job = directory / packet["file"]
    require(reuse.journal_match(job, spend["acceptedOffer"], spend) == packet
            and reuse.match_income_journal(job, directory / income["file"], row) == income,
            "Job or income file differs from direct-spend evidence")
    files = []

    def read(name, bound):
        info, body = resident.read_file((directory / name).absolute(), bound, collect=True)
        files.append(dict(file=name, sha256=info["sha256"], bytes=info["bytes"]))
        return body

    intent = read(f"funded-action-{action.hex()}.intent", 64)
    signed = read(f"funded-action-{action.hex()}.signed", 16 << 20)
    wire = signed[64:]
    require(len(intent) == 64 and any(intent) and wire and signed[:64] == hashlib.blake2b(wire).digest()
            and hashlib.sha256(wire).hexdigest() == spend["signedTransactionSha256"],
            "funded action does not match the complete selected transaction")
    record = read(f"autonomous-reservation-{policy}-{slot}", RESERVATION.size)
    require(len(record) == RESERVATION.size, "not a single V1 reservation")
    source, out = raw(row["transactionId"]), row["index"]
    fee, change, tx = amount(spend["feeSompi"]), amount(spend["changeSompi"]), raw(spend["transactionId"])
    total = reuse.service_output(row, spent["network"]["genesis"], legacy="contributions" not in row)
    require(row["claim"] == spent["claim"] and row["class"] == spent["model"]
            and row["recipient"] == spent["serviceRecipient"], "different service subject")
    require(fee > 0 and change > 0 and fee + change == total
            and spend["changeIndex"] == 0, "inconsistent Job fee or change")
    *fields, at, generation, daa = RESERVATION.unpack(record)
    require(fields == [action, intent, 1, source, out, EARNED_SERVICE_INCOME, fee, fee + change, len(wire)]
            and generation == epoch, "reservation origin, binding, budget or generation differs")
    receipt = read(f"autonomous-reinvested-{observation.hex()}", OBSERVATION.size)
    require(len(receipt) == OBSERVATION.size, "truncated worker observation")
    *identity, block, state, observed_epoch = OBSERVATION.unpack(receipt)
    require(identity == [1, raw(policy), action, raw(row["incomeId"]), source, out, tx, fee, tx, 0, change]
            and observed_epoch == epoch, "worker observation names another spend or generation")
    scope = None
    if "contributions" in row:
        if spent.get("serviceAuthority") is not None:
            require(spent["serviceAuthority"] == authority.preflight(directory, worker, spent["network"], row),
                    "signed scope differs from direct payment observation")
        scope = authority.check_spend(directory, read, spent, worker, policy, slot, record, daa, len(wire),
                                      int(income_id[2]), packet_id[1], int(packet_id[2]))
        scope["pinnedAtBothCheckpoints"] = spent.get("serviceAuthority") is not None
    return dict(policy=policy, worker=worker, action=action.hex(), files=files, signedScope=scope, reservedAt=hash64(at.hex()),
                reservationDaa=daa, observedAt=hash64(block.hex()), nativeRoot=hash64(state.hex()), importEpoch=epoch)


def verify(peers, manifest, spent, directory, worker, peer_id, slot, child):
    require(spent["schema"] == reuse.SCHEMA and spent["phase"] == "direct_job_fee"
            and spent["source"] == "earned_service" and spent["manifest"] == manifest["manifestSha256"],
            "expected a direct earned-service spend on this Devnet")
    resident.hash32(spent["previousSha256"])
    tip = hash64(peers[0].call("getBlockDagInfo")["sink"])
    first = pin(peers, tip, manifest)
    cp = first["checkpoint"]
    ids = [dict(peer=node["peer"], importEpoch=node["importEpoch"]) for node in first["nodes"]]
    require(len(ids) == len(peers) and ids == spent["nodes"] and all(cp[k] == spent["network"][k] for k in ("genesis", "params", "schedule")),
            "different ledger or import generation")
    owner = [n for n in ids if n["peer"] == peer_id]
    require(len(owner) == 1, "worker must identify one of the observed peers")
    record = journals(directory, spent, worker, slot, owner[0]["importEpoch"])
    event = spent["observation"]

    def check(pair):
        peer, expected = pair
        node, marker = read_checkpoint(peer, child, include_parent_daa=False)
        require(all(node[k] == v for k, v in expected.items()) and marker["parent"] == record["observedAt"]
                and marker["parentStateRoot"] == record["nativeRoot"] and marker["blue"] <= cp["blue"],
                "observation root differs from selected child")
        reserved = selected(peer, record["reservedAt"])
        observed = selected(peer, record["observedAt"])
        row = event["receipt"]
        allocation = selected(peer, row["allocationBlock"])
        anchor = None
        if record["signedScope"] is not None:
            anchor = authority.selected_anchor(peer, record["signedScope"]["fromBlock"], cp["genesis"], allocation)
        credit = event["paymentAcceptance"]
        require(allocation["daa"] == amount(row["allocationDaa"]) and allocation["blue"] < event["payment"]["blue"]
                and allocation == event.get("allocation", allocation)
                and credit["block"] == row["paymentAcceptingBlock"] and credit["daa"] == amount(row["paymentUtxoDaa"])
                and credit["parent"] == event["payment"]["block"] == row["paymentBlock"],
                "payment acceptance or allocation changed")
        for old in (event["payment"], credit, event["carrier"], event["accepting"], spent["checkpoint"]):
            current = selected(peer, old["block"])
            require(all(old[k] == v for k, v in current.items()), "payment or Job checkpoint changed")
        require(credit["blue"] <= reserved["blue"] < event["carrier"]["blue"]
                and record["reservationDaa"] >= credit["daa"]
                and event["accepting"]["blue"] <= observed["blue"] < marker["blue"],
                "reservation or observation outside selected Job history")
        return dict(reserved=reserved, observed=observed, child=marker, incomeAnchor=anchor)

    with ThreadPoolExecutor(max_workers=len(peers)) as pool:
        histories = list(pool.map(check, zip(peers, ids, strict=True)))
    require(len(histories) == len(peers) and all(h == histories[0] for h in histories), "worker history disagreement")
    age = None
    if record["signedScope"] is not None:
        pinned = record["signedScope"]["pinnedAtBothCheckpoints"]
        age = reuse.income_age(peers, first, event["paymentAcceptance"], previous=spent if pinned else None,
                               reservation=record["reservationDaa"])
    require(journals(directory, spent, worker, slot, owner[0]["importEpoch"]) == record,
            "worker journals changed while inspecting selected history")
    after = pin(peers, tip, manifest)
    require(after["checkpoint"] == cp and after["nodes"] == first["nodes"], "changed checkpoint while observing worker evidence")
    if age is not None:
        record["coinbaseAge"] = dict(age, pinnedAtBothCheckpoints=pinned)
    return dict(schema="t13-worker-reinvestment-v1", checkpoint=cp, peer=peer_id, nodes=ids, workerRecord=record,
                history=histories[0], claim=spent["claim"], model=spent["model"], offer=event["receipt"]["directSpend"]["offer"],
                unattended="not_checked", signingAuthority="not_checked", profitReinvestment="not_checked")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--eight", action="store_true", help="require all eight isolated archival peers")
    parser.add_argument("spent", type=Path)
    parser.add_argument("sha256")
    parser.add_argument("custody", type=Path)
    parser.add_argument("worker_policy")
    parser.add_argument("worker_peer")
    parser.add_argument("reservation", type=int)
    parser.add_argument("child", help="selected child of the worker observation block")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    _, body = resident.read_file(args.spent.absolute(), 4 << 20, args.sha256, True)
    spent = resident.strict_json(body)
    manifest, _, ports = local_fleet(args.directory, eight=args.eight)
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(PaidPeerRpc("127.0.0.1", port, timeout=10))) for port in ports]
        result = verify(peers, manifest, spent, args.custody, args.worker_policy, args.worker_peer,
                        args.reservation, args.child)
    encoded = resident.canonical(dict(result, spentSha256=args.sha256)) + b"\n"
    with args.output.open("xb") as stream:
        stream.write(encoded)
    print(json.dumps(dict(sha256=hashlib.sha256(encoded).hexdigest(), unattended="not_checked")))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ImportError, ValueError, RuntimeError, KeyError, TypeError, AttributeError, IndexError, struct.error) as exc:
        sys.exit(f"NOT VERIFIED: {exc}")
