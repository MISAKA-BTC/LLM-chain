"""Bind producer and selected G14 journals to an authenticated paid Final.

These are local corroborating records. They never substitute for the selected
approval, its signature or the four-node Final and Court checks in t12_paid_final.
"""
from hashlib import blake2b, sha256, sha3_512
import json
import os
from pathlib import Path
import stat
import struct

from protected_claim_observation import hash64, require, unsigned
from t12_paid_profiles import check_frame, isolated_fleet

CANDIDATE = Path(__file__).resolve().parents[2] / "docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json"
CANDIDATE_SHA = "651696893bd17042a94bfb61902b1c0a621cf3de18749203f588b10b51bb631a"


def _object(pairs):
    row = dict(pairs)
    require(len(row) == len(pairs), "duplicate worker field")
    return row


def _invalid(_):
    raise ValueError("invalid worker number")


def _read(path):
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW), "rb") as f:
        before = os.fstat(f.fileno())
        require(stat.S_ISREG(before.st_mode) and 0 < before.st_size <= 16 << 20, "invalid first Job journal")
        raw = f.read(before.st_size + 1)
        after = os.stat(path, follow_symlinks=False)
        require(os.path.samestat(before, after) and before.st_size == after.st_size == len(raw)
                and before.st_ctime_ns == after.st_ctime_ns,
                "worker journal changed or different digest")
    require(raw.endswith(b"\n") and 3 <= raw.count(b"\n") <= 4096, "partial or oversized journal")
    return raw


def journal_pin(path):
    return path, sha256(_read(path)).hexdigest()


def read_journal(path, expected):
    raw = _read(path)
    require(sha256(raw).hexdigest() == expected, "worker journal has different digest")
    return [json.loads(x.decode("utf8"), object_pairs_hook=_object, parse_constant=_invalid, parse_float=_invalid)
            for x in raw[:-1].split(b"\n")]


def check_records(receipt, producer, replay, *, network, registration, reservation, slot, fleet=None):
    # Imported from the existing DecoderWork checker via t12_paid_final.
    from check_decoder_work import same_json, trace_records, tree, u32s, work_ticket
    win, g14 = receipt["winner"], receipt["g14Approval"]
    if fleet is None:
        model_raw = CANDIDATE.read_bytes()
        require(sha256(model_raw).hexdigest() == CANDIDATE_SHA, "different model profile")
        model = json.loads(model_raw)
    else:
        from paid_model_admission_fleet import BASE
        from tb1_recovery_request import GENESIS
        from paid_genesis_models import _sources
        sources = {row.get("sourceModel") for row in fleet.values()}
        valid = (len(fleet) == 6 and sources == {None}) or (len(fleet) == 5 and sources == set(_sources()))
        require(network == b"devnet-1" and hash64(receipt["genesis"]) != GENESIS
                and BASE not in fleet and valid and hash64(win["model"]) in fleet,
                "wrong paid fleet or network")
        model = fleet[win["model"]]
        require(model["genesis"] == receipt["genesis"] and model["accepted"] == hash64(win["accepted"])
                and unsigned(slot) in model["slots"], "different adopted decision or paid slot")
    require(win["registration"] == hash64(registration) and receipt["reservation"] == hash64(reservation)
            and unsigned(receipt["slot"]) == unsigned(slot), "different paid registration, reservation or slot")
    require(all(win[key] == model[field] for key, field in (
        ("model", "classId"), ("inventoryRoot", "inventoryRoot"), ("descriptor", "descriptor"),
        ("tokenizerId", "tokenizerId"))), "different registered decoder profile")
    require(g14["block"] == receipt["approvalBlock"] and g14["duty"] == receipt["duty"]
            and g14["actor"] == receipt["actor"] and g14["actor"] not in (g14["producerActor"], g14["executorActor"]),
            "different selected G14 approval")
    domain = blake2b(len(network).to_bytes(8, "little") + network + bytes.fromhex(hash64(receipt["genesis"])),
                     key=b"misaka-palw/attempt-v2/network-domain/v1").hexdigest()
    require(len(producer) == len(replay) >= 3 and same_json(producer[1:], replay[1:]), "different worker traces")
    h = producer[0]
    common = dict(version=1, chain=domain, attempt=receipt["attempt"], close=receipt["close"],
                  inventory=win["inventoryRoot"], descriptor=win["descriptor"], inputTokens=h["inputTokens"],
                  decodeLimit=h["decodeLimit"], eos=h["eos"], gc2=h["gc2"])
    require(same_json(h, dict(common, slot=slot)) and same_json(replay[0], dict(common,
            actor=g14["actor"], claim=receipt["claim"], original=receipt["originalBlock"],
            duty=g14["duty"], deadline=receipt["deadline"])), "different worker assignment")
    ids, answer = common["inputTokens"], producer[-1]["answer"]
    eos, limit = common["eos"], unsigned(common["decodeLimit"], 32)
    require(isinstance(ids, list) and ids and isinstance(answer, list) and 0 < len(answer) <= limit
            and len(producer) == len(ids) + len(answer) + 1 and eos not in answer[:-1]
            and (len(answer) == limit or answer[-1] == eos), "different position count or stopping condition")
    for token in ids + answer + ([] if eos is None else [eos]):
        unsigned(token, 32)
    spec, attempt = bytes.fromhex(win["descriptor"]), bytes.fromhex(receipt["attempt"])
    rows, positions = [], []
    for i, (entry, token) in enumerate(zip(producer[1:-1], ids + answer[:-1], strict=True)):
        require(unsigned(entry["position"]) == i and unsigned(entry["token"], 32) == token,
                "skipped position or wrong input token")
        pos = {k: entry[k] for k in ("position", "tiles", "root")}
        if i < len(ids)-1:
            require(entry["readoutFirstTile"] is None and entry["readoutHex"] is None, "early readout")
        else:
            pos["readout_first_tile"] = entry["readoutFirstTile"]
            raw = bytes.fromhex(entry["readoutHex"])
            require(raw and len(raw) % 4 == 0 and (not rows or len(raw) == len(rows[0])), "invalid readout")
            rows.append(raw)
        positions.append(pos)
    width = len(rows[0]) // 4
    if fleet is not None:
        check_frame(model, h, attempt, ids, width)
    fragments = (struct.pack("<II", j, lane) + raw[4*lane:4*(lane+64)]
                 for j, raw in enumerate(rows) for lane in range(0, width, 64))
    roots = [tree(1, (u32s([v]) for v in ids), spec, attempt),
             tree(2, (u32s([v]) for v in answer), spec, attempt), tree(3, fragments, spec, attempt)]
    roots.append(tree(4, trace_records(positions, ids, answer, limit, width, answer[-1] == eos, roots), spec, attempt))
    ticket = work_ticket(spec, attempt, roots)
    body = dict(counts=[n for n, _ in roots], roots=[r.hex() for _, r in roots], ticket=list(ticket))
    require(same_json(producer[-1], dict(answer=answer, claim=receipt["claim"], body=body))
            and same_json(body["counts"], win["counts"]) and body["roots"] == win["roots"]
            and ticket.hex() == win["ticket"], "worker records differ from accepted Original")
    # qf1_original_carrier::signing_id interleaves little-endian counts and
    # roots, unlike the counts-first carrier wire. The slot itself is big-endian.
    message = (b"MISAKA/private/QF1/local-original/v1" + bytes.fromhex(domain + registration)
               + slot.to_bytes(8, "big") + attempt
               + b"".join(n.to_bytes(8, "little") + root for n, root in roots) + ticket)
    require(sha3_512(message).hexdigest() == receipt["claim"], "different Original signing ID")
    result = dict(matchingPositions=len(positions), actor=g14["actor"], duty=g14["duty"],
                  claim=receipt["claim"], approvalBlock=g14["block"], matchingRoots=4)
    if fleet is not None:
        result["admission"] = {k:model[k] for k in ("classId", "inventoryRoot", "descriptor", "tokenizerId",
                                                    "accepted", "admissionTip", "registrationRef", "containerRoot")}
    return result


def check_public(receipt, evidence):
    from tb1_recovery_request import GENESIS
    require(receipt["genesis"] == GENESIS, "not public Testnet12")
    return _check_files(receipt, evidence, b"testnet-12")


def check_isolated(receipt, evidence, genesis, *, fleet=None):
    from tb1_recovery_request import GENESIS
    require(receipt["genesis"] == hash64(genesis) != GENESIS, "wrong isolated genesis")
    return _check_files(receipt, evidence, b"devnet-1", fleet=fleet)


def _check_files(receipt, evidence, network, *, fleet=None):
    left, right = evidence["producer"], evidence["replay"]
    result = check_records(receipt, read_journal(*left), read_journal(*right), network=network,
                           fleet=fleet, registration=evidence["registration"], reservation=evidence["reservation"], slot=evidence["slot"])
    return dict(result, producerJournalSha256=left[1], replayJournalSha256=right[1])
