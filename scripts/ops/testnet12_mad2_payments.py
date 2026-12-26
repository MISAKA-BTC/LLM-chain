"""IBM-side fee preparation for FirstEnrollmentV1. No relay or heartbeat publication.

The native CLI retains signatures and the single-use handoff beside --funding.
Keep both grants outside per-attempt scratch and strictly separate from the
heartbeat inbox. The central fee writer still owns the final reservation.
"""
import fcntl
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import stat
import subprocess

from review_smol_committee_terms import SERVICE_DURATION, verify_review, consent_messages
import smol_admission_carriers as carriers
from smol_fee_budget import LIMITS
from testnet12_mad2_bundle import PACKET, ROOT, check_release, launch
from testnet12_mad2_first_preflight import STAGE, document, gate, validate_overlay

require = gate.require
FIRST_DISPATCH = "first-dispatch.json"
FIRST_HOLD = "first-unsubmitted-hold"
PAYER = "/etc/misaka/t12/t12-bond-1.key"
BASE = PACKET.parent.parent


def check_cli(binary, pins):
    require(binary == ROOT / "misaka", "unexpected journal CLI path")
    check_release(pins)


def check_profile(raw):
    old = (launch.OLD / "profile.json").read_bytes()
    require(sha256(old).hexdigest() == gate.PROFILE_SHA256, "wrong previous node profile")
    candidate = document(raw)
    validate_overlay(document(old), candidate)
    return candidate[STAGE]


def private_directory(path):
    meta = path.lstat()
    require(path.resolve(strict=True) == path and stat.S_ISDIR(meta.st_mode)
            and meta.st_uid == os.geteuid() and not meta.st_mode & 0o077, "unsafe MAD2 custody directory")


def sync_directory(path):
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def retained(path, data):
    """Never repair or replace even a partially written approval."""
    flags = os.O_NOFOLLOW | os.O_NONBLOCK
    try:
        fd = os.open(path, flags | os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    except FileExistsError:
        with os.fdopen(os.open(path, flags | os.O_RDONLY), "rb") as f:
            meta = os.fstat(f.fileno())
            require(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid() and not meta.st_mode & 0o077
                    and meta.st_nlink == 1 and f.read(len(data)+1) == data, "changed MAD2 payment record")
    else:
        with os.fdopen(fd, "wb") as f:
            f.write(data)
            f.flush()
            os.fsync(f.fileno())
    sync_directory(path.parent)


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()


def virtual_parents(dag):
    parents = dag.get("virtualParentHashes")
    require(isinstance(parents, list) and dag["sink"] in parents and all(map(gate.digest64, parents))
            and len(set(parents)) == len(parents), "invalid virtual parent set")
    return tuple(sorted(parents))


def fund(role, grant, command, output, option, *, rpc, tip, clock, parents):
    """Use the native journal on retry, never a new role directory or a second payer."""
    require(role in ("consent", "enrollment") and grant["payer_seed"] == PAYER, "wrong MAD2 fee role or payer")
    cap = carriers.CONSENT_FEE_CAP if role == "consent" else LIMITS["enrollment"]
    source, value = ((carriers.CONSENT_FEE_INPUT, carriers.CONSENT_INPUT_SOMPI) if role == "consent"
                     else (carriers.ENROLLMENT_INPUT, carriers.ROOTS[carriers.ENROLLMENT_INPUT]))
    require(set(grant) == {"point", "output", "payer_seed", "fee_cap", "accepting_daa"}
            and set(grant["point"]) == {"transactionId", "index"}
            and set(grant["output"]) == {"value", "scriptPublicKey"}
            and gate.uint(grant["accepting_daa"]) and gate.uint(grant["output"]["value"])
            and grant["output"]["value"] == value and carriers.point(grant["point"]) == source
            and type(grant["fee_cap"]) is int and grant["fee_cap"] == cap and grant["output"]["scriptPublicKey"] == carriers.SCRIPT,
            "wrong MAD2 funding limit, source or script")
    require(command.count("fund-mad2-" + ("service-bonds" if role == "consent" else "enrollment")) == 1
            and "--funding" not in command and option not in command, "unexpected fee command")
    require(option == ("--output-transaction" if role == "consent" else "--output-packet"), "wrong fee export")
    private_directory(BASE)
    private_directory(output.parent)
    require(not os.path.lexists(output) and output.resolve() != PACKET, "fee output must be fresh and private")
    path = BASE / f"first-{role}.json"
    journal = BASE / f".testnet12-mad2-first-{role}"
    lock = BASE / ".first-fee.lock"
    flags = os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK
    with os.fdopen(os.open(lock, flags, 0o600), "r+b") as stream:
        meta = os.fstat(stream.fileno())
        require(stat.S_ISREG(meta.st_mode) and meta.st_nlink == 1 and meta.st_uid == os.geteuid()
                and not meta.st_mode & 0o077, "unsafe MAD2 payment lock")
        fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
        require(not any(os.path.lexists(p) for p in (BASE / FIRST_DISPATCH, BASE / FIRST_HOLD, PACKET,
                                                       PACKET.parent / "testnet12-mad2-first-submit.json")),
                "packet already staged or submitted; reconcile original attempt")
        existing = os.path.lexists(path)
        if existing:
            private_directory(journal)
        else:
            require(not any(os.path.lexists(p) for p in (journal, BASE / f"first-{role}-transaction.json",
                                                          BASE / "first-signed-pair.json")),
                    "retained journal lost its funding grant")
        # Review and manifest preparation can span a new heartbeat. Check each
        # fee independently under the writer lock, before persisting its grant.
        dag = carriers.synced_dag_info(rpc)
        require(dag["network"] == "testnet-12" and dag["sink"] == tip and gate.digest64(tip)
                and gate.uint(clock) and gate.uint(dag["virtualDaaScore"]) and dag["virtualDaaScore"] == clock
                and virtual_parents(dag) == parents,
                "tip moved before MAD2 fee signing")
        retained(path, canonical(grant))
        cmd = [*command, "--funding", str(path), option, str(output)]
        result = subprocess.run(cmd, check=True, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE)
        private_directory(journal)
        receipt = document(result.stdout)
        native = document(output.read_bytes())
        saved = document((journal / "signature.completed.json").read_bytes())
        tx = native if role == "consent" else native["transactions"][0]
        require(saved["version"] == 1 and tx["inputs"][0]["signatureScript"]
                and gate.digest64(receipt["transactionId"]) and canonical(saved["payload"]) == canonical(tx), "returned transaction differs from native journal")
        if role == "enrollment":
            companion = document((BASE / "first-consent-transaction.json").read_bytes())
            require(len(native["transactions"]) == 2 and canonical(native["transactions"][1]) == canonical(companion),
                    "native handoff differs from retained consent")
            seal = document((journal / "handoff.json").read_bytes())
            require(seal["id"] == receipt["transactionId"] and seal["origin"]["block"] == native["pinned_block"]
                    and seal["origin"]["parent"] == native["source_parent"]
                    and seal["companion"]["consentId"] == receipt["committeeConsentTransactionId"],
                    "wrong native handoff receipt")
        source, change = carriers.payment(tx)
        fee = grant["output"]["value"] - change
        require(source == carriers.point(grant["point"]) and type(receipt["feeSompi"]) is int
                and 0 < fee == receipt["feeSompi"] <= grant["fee_cap"], "unexpected native payment")
        # The native CLI owns the signatures. This extra record is for recovery if
        # the controller loses its response before recording the fee reservation.
        retained(BASE / f"first-{role}-transaction.json", canonical(tx))
        if role == "enrollment":
            stable = {k: v for k, v in receipt.items() if k != "packet"}
            retained(BASE / "first-signed-pair.json", canonical(dict(receipt=stable, envelope=native)))
        return receipt


def consent(cli, tip, manifest, owners, coin, reviewed, clock, directory, *, rpc, parents):
    stage = cli.first
    cut = stage["activation_daa"]
    require(cut <= reviewed["daa"] <= reviewed["reviewDaa"] <= clock < cut+SERVICE_DURATION
            and reviewed["serviceUntilExclusive"] == cut+SERVICE_DURATION
            and reviewed["bindingReview"]["activeRegistrant"] == dict(outpoint=carriers.REGISTRANT_BOND,
                                                                        address=carriers.ADDRESS),
            "incorrect enrollment term or registrant")
    raw = manifest.read_bytes()
    command = cli.pinned_command("review-mad2-service-bonds", tip) + ["--manifest", str(manifest)]
    verify_review(cut, raw, document(subprocess.check_output(command)))
    signatures = directory / "reviewed-owners.json"
    data = canonical(owners)
    rows = owners
    require(isinstance(rows, list) and len(rows) == 4 and all(
        type(v["slot"]) is int and v["slot"] == i for i, v in enumerate(rows)), "wrong owner order")
    for row, expected in zip(rows, consent_messages(cut, raw), strict=True):
        require(set(row) == {"message", "slot", "signatureHex"} and row["message"] == expected["message"]
                and re.fullmatch(r"[0-9a-f]{9254}", row["signatureHex"]),
                "unexpected consent message or signature length")
    with signatures.open("xb") as stream:
        stream.write(data)
    require(coin["amount"] == carriers.CONSENT_INPUT_SOMPI and coin["scriptPublicKey"] == carriers.SCRIPT,
            "wrong committee fee coin")
    txid, index = carriers.CONSENT_FEE_INPUT.split(":")
    grant = dict(point=dict(transactionId=txid, index=int(index)), accepting_daa=coin["blockDaaScore"],
                 output=dict(value=coin["amount"], scriptPublicKey=carriers.SCRIPT),
                 payer_seed=PAYER, fee_cap=carriers.CONSENT_FEE_CAP)
    command = cli.pinned_command("fund-mad2-service-bonds", tip) + [
        "--manifest", str(manifest), "--signatures", str(signatures)]
    output = directory / "signed-consent.json"
    receipt = fund("consent", grant, command, output, "--output-transaction", rpc=rpc, tip=tip, clock=clock, parents=parents)
    return output, receipt["transactionId"]
