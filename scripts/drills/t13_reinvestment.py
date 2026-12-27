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
from palw_fleet_pin import read_checkpoint
from t13_market_rewards import PaidPeerRpc, amount, hash64, local_fleet, pin, require, resident, selected

# Only the existing one-input resident Job reservation, never a booking/group.
RESERVATION = struct.Struct("<64s64sI64sIBQQQ64sQQ")
OBSERVATION = struct.Struct("<H64s64s64s64sI64sQ64sIQ64s64sQ")
EARNED_SERVICE_INCOME = 3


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


def journals(directory, spent, worker, slot, epoch):
    row = spent["observation"]["receipt"]
    spend = row["directSpend"]
    packet, income = spent["journal"], spent["incomeJournal"]
    require(0 <= slot < 131072, "reservation index outside the policy limit")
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
    require(fee > 0 and change > 0 and fee + change == amount(row["serviceSompi"])
            and spend["changeIndex"] == 0, "inconsistent Job fee or change")
    *fields, at, generation, daa = RESERVATION.unpack(record)
    require(fields == [action, intent, 1, source, out, EARNED_SERVICE_INCOME, fee, fee + change, len(wire)]
            and generation == epoch, "reservation origin, binding, budget or generation differs")
    receipt = read(f"autonomous-reinvested-{observation.hex()}", OBSERVATION.size)
    require(len(receipt) == OBSERVATION.size, "truncated worker observation")
    *identity, block, state, observed_epoch = OBSERVATION.unpack(receipt)
    require(identity == [1, raw(policy), action, raw(row["incomeId"]), source, out, tx, fee, tx, 0, change]
            and observed_epoch == epoch, "worker observation names another spend or generation")
    return dict(policy=policy, worker=worker, action=action.hex(), files=files, reservedAt=hash64(at.hex()),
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
        for old in (event["payment"], event["carrier"], event["accepting"], spent["checkpoint"]):
            current = selected(peer, old["block"])
            require(all(old[k] == v for k, v in current.items()), "payment or Job checkpoint changed")
        require(event["payment"]["blue"] <= reserved["blue"] < event["carrier"]["blue"]
                and event["accepting"]["blue"] <= observed["blue"] < marker["blue"],
                "reservation or observation outside selected Job history")
        return dict(reserved=reserved, observed=observed, child=marker)

    with ThreadPoolExecutor(max_workers=len(peers)) as pool:
        histories = list(pool.map(check, zip(peers, ids, strict=True)))
    require(len(histories) == len(peers) and all(h == histories[0] for h in histories), "worker history disagreement")
    after = pin(peers, tip, manifest)
    require(after["checkpoint"] == cp and after["nodes"] == first["nodes"], "changed checkpoint while observing worker evidence")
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
    except (OSError, ValueError, RuntimeError, KeyError, TypeError, AttributeError, IndexError, struct.error) as exc:
        sys.exit(f"NOT VERIFIED: {exc}")
