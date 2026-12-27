"""Offline diagnostic for a stopped, one-Job, 50% target private trial.

Match EXEC, certificate carrier, worker report and both single-use markers.
This does not rerun the model, issue a retry, classify a missing result as a
miss, or change the supervisor's stop status.
"""
import argparse
from hashlib import sha256, sha3_512
import json
import os
from pathlib import Path
import re

from testnet12_public_fence_preflight import require, digest64
from testnet12_tb1_carriage_audit import audit, unique
from testnet12_tb1_edge_worker.paired_candidate import COMMIT
from testnet12_tb1_edge_worker.paid_observer import DOMAIN, attempt_path, blob, same


def match(packet, miss, markers, genesis, receipt):
    target = f"{2**255:066x}"
    result = packet["result"]
    require(packet["ticketQualifiedPanel"] is True and type(packet["slot"]) is int and packet["slot"] == 0
            and result["outcome"] == "ticket_misses_target" and result["transactions"] == []
            and packet["targetHex"] == result["target"] == target
            and re.fullmatch("[0-9a-f]{64}", result["ticket"])
            and int(result["ticket"], 16) >= int(target, 16), "not a zero-submission miss at the private target")
    require(all(digest64(packet[k]) for k in ("close", "certificate", "registrationKey", "point"))
            and digest64(genesis) and digest64(receipt["signedHash"]) and packet["close"] == receipt["parent"],
            "different accepted EXEC")
    guard = blob(b"MISAKA/miner/certified-registration-key/v1" + bytes.fromhex(packet["registrationKey"]))
    witness = receipt["signedHash"]
    require(witness != guard and set(markers) == {witness, guard}, "incomplete attempt guards")
    for tx in (witness, guard):
        expected = dict(genesis=genesis, certificate=packet["certificate"], close=receipt["parent"],
                        registration_tx=tx, slot=0)
        require(same(markers[tx], expected), "different certified attempt")
    require(same(miss, dict(markers[witness], ticket=list(bytes.fromhex(result["ticket"])))),
            "miss journal does not match this attempt")


def check_journals(packet, miss, evidence, genesis, receipt, directory, source):
    """Current CLI also saves the result at the registration slot, keyed independently of the wrapper."""
    require(digest64(packet["registrationKey"]), "invalid registration key")
    guard = blob(b"MISAKA/miner/certified-registration-key/v1" + bytes.fromhex(packet["registrationKey"]))
    paths = {tx: attempt_path(directory, genesis, tx, 0) for tx in (guard, receipt["signedHash"])}
    outcome = paths[guard].with_suffix(".outcome.json")
    expected = set(paths.values())
    if source == COMMIT or outcome in evidence:
        require(outcome in evidence and same(evidence[outcome], miss), "missing or changed slot outcome")
        expected.add(outcome)
    require(set(evidence) == expected, "wrong guard path or extra outcome")
    match(packet, miss, {tx: evidence[path] for tx,path in paths.items()}, genesis, receipt)


def check_registration(packet, model, payload):
    size = int.from_bytes(payload[635:637], "big")
    context = payload[637:637+size]
    require(payload.startswith(b"TB1EXC01") and len(payload) == 637+size+9255
            and payload[561:563] == bytes([0, 1]) and payload[563:571] == bytes(8)
            and context.startswith(DOMAIN), "wrong private first-slot registration")
    body = context[len(DOMAIN):]
    require(sha3_512(b"MISAKA/private/FOW1/reg-key/v1"+context).hexdigest() == packet["registrationKey"]
            and body[64:128].hex() == packet["descriptor"] and body[9*64:10*64].hex() == model
            and body[13*64:14*64].hex() == packet["difficultySnapshot"]
            and body[3584:3617].hex() == packet["targetHex"], "worker did not use the selected registration")


def diagnose(root, checkpoint, pin, through_blue):
    root = root.resolve(strict=True)
    pins = {}

    def raw(file):
        resolved = file.resolve(strict=True)
        require(resolved == file and file.is_relative_to(root) and file.is_file(), "nonlocal evidence")
        data = file.read_bytes()
        name = str(file.relative_to(root))
        value = sha256(data).hexdigest()
        require(pins.setdefault(name, value) == value, "evidence changed")
        return data

    def read(file):
        return json.loads(raw(file), object_pairs_hook=unique)

    saved = checkpoint.read_bytes()
    require(sha256(saved).hexdigest() == pin, "wrong EXEC checkpoint")
    cp = json.loads(saved, object_pairs_hook=unique)
    accepted = cp["accepted"]
    receipt = accepted["accepted"]["EXEC"]
    require(cp["stage"] == "EXEC" and cp["jobCount"] == 1 and accepted["blue"] < through_blue
            and cp["selected"] == receipt["acceptingBlock"], "wrong first EXEC")
    for name, expected in cp["inputs"].items():
        require(sha256(raw(root/name)).hexdigest() == expected, "changed EXEC input")
    runtime = root/"runtime"
    drive = runtime/"drive"
    worker = root/"paid-worker-runtime"
    require(max(int(f.stem.split("-")[1]) for f in drive.glob("view-*.json")) == through_blue,
            "later retained view exists")
    require(read(runtime/"stopped.json") == dict(exits=[0]*8, issues=[]), "unclean node shutdown")
    stop = read(worker/"stopped.json")
    require(stop["bound"] is True and not stop["issues"] and stop["exits"]["0"] == 0,
            "unconfirmed miner exit")
    packets = [json.loads(line, object_pairs_hook=unique)
               for line in raw(worker/"worker-0.log").splitlines() if line.startswith(b"{")]
    packet, = [x for x in packets if "result" in x]
    require(packet is packets[-1], "extra worker result")
    outbox = root/"miner-worker-preparation/outbox"
    file, = outbox.rglob("original.json.miss.json")
    require(not list(outbox.rglob("original.json")) and
            not any(os.path.lexists(drive/name) for name in ("first-job-Original.json", "first-final-receipt.json")),
            "conflicting Original or Final")
    genesis = accepted["genesis"]
    evidence = {path: read(path) for path in file.parent.glob(".palw-attempt-*.json")}
    check_journals(packet, read(file), evidence, genesis, receipt, file.parent, cp["source"])
    report = audit(root, through_blue)
    require(report["source"] == cp["source"] and report["genesis"] == genesis and
            report["pendingAtTip"] == 0 and not report["tags"].get("TB1ORG01"), "unconfirmed selected suffix")
    exec_blue = report["acceptedTxBlue"][receipt["transactionId"]]
    exec_body = read(drive/f"body-{exec_blue}.json")
    require(exec_body["selected"]["sink"] == receipt["parent"] and
            any(row["signedHash"] == receipt["signedHash"] and row["tag"] == "TB1EXC01"
                and row["transactionId"] == receipt["transactionId"] for row in exec_body["details"]),
            "different EXEC registration")
    transaction, = [tx for tx in exec_body["block"]["transactions"][1:]
                    if tx["verboseData"]["transactionId"] == receipt["transactionId"]]
    check_registration(packet, cp["model"], bytes.fromhex(transaction["payload"]))
    bodies = [read(drive/f'body-{c["included"]}.json') for c in report["carriers"] if c["included"] > exec_blue]
    certificate, = [tx for body in bodies if body["selected"]["sink"] == packet["point"]
                    for tx in body["block"]["transactions"][1:]
                    if bytes.fromhex(tx["payload"]).startswith(b"TB1CRT01" + bytes.fromhex(receipt["parent"]))]
    require(certificate["verboseData"]["transactionId"] in report["acceptedTxBlue"], "unaccepted certificate")
    require(all(pins.get(key, value) == value for key, value in report["inputs"].items()), "history changed")
    return dict(genesis=genesis, source=cp["source"], checkpoint=pin, through=report["last"]["sink"],
                outcome="ticket_misses_target", workerResultTransactions=0, selectedOriginals=0,
                otherSubmissionAttempts="not_checked", allBranchAbsence="not_checked", supervisorAbnormal=stop["abnormal"],
                inputs={**report["inputs"], **pins}, firstFinal=False, award=False, signingAuthorized=False,
                resubmitAuthorized=False, modelReplay="not_checked")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("checkpoint", type=Path)
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--through-blue", required=True, type=int)
    args = parser.parse_args()
    print(json.dumps(diagnose(args.root, args.checkpoint, args.sha256, args.through_blue), sort_keys=True))
