"""First SmolLM2 capital assignment on the integrated T12 issuer. Only submit() and prepare_and_submit() request broadcast.

The registrant and fee key stay on IBM. A single durable directory covers both
native CLI calls. An incomplete attempt must be reconciled, never restarted.
"""
from hashlib import blake2b, sha256
import os
from pathlib import Path
import stat
import subprocess

import smol_admission_carriers as c
import testnet12_mad2_capital as capital
from testnet12_mad2_first_preflight import network_domain
from testnet12_mad2_handoff import same
from testnet12_mad2_model_fees import read_record
from testnet12_mad2_payments import (BASE, PAYER, canonical, check_cli, document, gate, private_directory,
                                    require, retained, sync_directory)

NAME = "first-capital-1"
CONTEXT = b"misaka-palw/capital-assignment/object/v1"


def prefix_and_message(term):
    txid, index = term["registrantBond"].split(":")
    point = bytes.fromhex(txid) + int(index).to_bytes(4, "little")
    vector = (1).to_bytes(4, "little") + bytes.fromhex(c.CLASS) + term["assignmentSompi"].to_bytes(8, "little")
    sequence = (1).to_bytes(8, "little")
    digest = blake2b(key=b"misaka-palw/capital-assignment/message/v1")
    for part in (bytes.fromhex(network_domain(c.TESTNET12_GENESIS)), point, vector, sequence):
        digest.update(len(part).to_bytes(8, "little"))
        digest.update(part)
    return bytes([140])+point+vector+sequence+(4627).to_bytes(4, "little"), digest.digest()


def verify_owner(term, public, obj):
    # Independent verification on the controller, in addition to the native funding CLI.
    from cryptography.exceptions import InvalidSignature
    from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA87PublicKey
    prefix, message = prefix_and_message(term)
    require(len(obj) == len(prefix)+4627 and obj.startswith(prefix), "wrong assignment object")
    try:
        MLDSA87PublicKey.from_public_bytes(bytes.fromhex(public)).verify(obj[len(prefix):], message, CONTEXT)
    except InvalidSignature as exc:
        raise ValueError("invalid assignment signature") from exc


def verify(req, result, *, controller=False):
    term = capital.terms(req["terms"].encode())
    fee = capital.check_quote(req["quote"], req["profile"], raw=req["terms"].encode())
    envelope, receipt = result["packet"], result["receipt"]
    require(set(result) == {"packet", "receipt"} and set(envelope) == {
        "genesis", "pinned_block", "source_parent", "transactions"}
        and envelope["genesis"] == c.TESTNET12_GENESIS and envelope["pinned_block"] == req["tip"]
        and envelope["source_parent"] == req["parent"] and len(envelope["transactions"]) == 1,
        "wrong first assignment envelope")
    tx, = envelope["transactions"]
    source, change = c.payment(tx)
    payload = bytes.fromhex(tx["payload"])
    prefix, _ = prefix_and_message(term)
    require(source == term["input"] and change == term["inputSompi"]-fee
            and tx["inputs"][0]["signatureScript"] and tx["payload"] == payload.hex()
            and len(payload) == term["payloadBytes"] and payload.startswith(b"\x01\x00"+prefix),
            "wrong assignment amount, owner, sequence, payment or payload")
    require(gate.digest64(receipt["transactionId"]) and same(receipt, dict(
        transactionId=receipt["transactionId"], pinnedBlock=req["tip"], model=c.CLASS,
        descriptor=req["descriptor"], sequence=1, assignedSompi=term["assignmentSompi"],
        feeSompi=fee, seasoningEpochs=1, packet=str(BASE/NAME/"packet.json"))), "wrong capital fee receipt")
    if controller:
        verify_owner(term, req["ownerPublic"], payload[2:])
    return payload[2:]


def read_object(path):
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as f:
        meta = os.fstat(f.fileno())
        require(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid() and meta.st_nlink == 1
                and not meta.st_mode & 0o077 and meta.st_size == 4784, "unsafe signed assignment")
        data = f.read(4785)
        require(len(data) == 4784, "changed signed assignment")
        return data


def native(cli, action, tip, options):
    check_cli(cli.binary, cli.release)
    require(sha256(cli.profile.read_bytes()).digest() == cli.digest, "changed capital profile")
    command = [*cli.prefix, "--output", "json", "bond", action, "--pinned-block", tip, *options]
    return document(subprocess.check_output(command, stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                             env={"PATH": "/usr/bin:/bin", "HOME": str(cli.profile.parent)}, timeout=90))


def run_once(req, cli, check, *, reopen=False):
    raw = req["terms"].encode()
    term = capital.terms(raw)
    txid, index = term["input"].split(":")
    grant = dict(point=dict(transactionId=txid, index=int(index)), output=dict(value=term["inputSompi"],
                 scriptPublicKey=c.SCRIPT), accepting_daa=term["confirmedDaa"], payer_seed=PAYER,
                 fee_cap=term["maxFeeSompi"])
    private_directory(BASE)
    root = BASE/NAME
    obj, packet = root/"owner.borsh", root/"packet.json"
    intent = canonical(req)
    if reopen or os.path.lexists(root):
        private_directory(root)
        # A second caller can only read a completed, identical intent.
        done = read_record(root/"completed.json")
        require(same(read_record(root/"intent.json"), req), "different assignment intent")
    else:
        check()
        root.mkdir(mode=0o700)
        sync_directory(BASE)
        private_directory(root)
        retained(root/"intent.json", intent)
        retained(root/"terms.json", raw)
        retained(root/"funding.json", canonical(grant))
        check()
        owner = native(cli, "assign-capital", req["tip"], [
            "--key-file", PAYER, "--bond", c.REGISTRANT_BOND, "--class-id", c.CLASS,
            "--amount-sompi", str(term["assignmentSompi"]), "--out", str(obj)])
        require(same(owner, dict(bond=c.REGISTRANT_BOND, **{"class":c.CLASS}, amountSompi=term["assignmentSompi"],
                                 sequence=1, reviewedTip=req["tip"], object=str(obj), submitted=False)),
                "wrong assignment owner receipt")
        retained(root/"owner.json", canonical(owner))
        require(read_object(obj).startswith(prefix_and_message(term)[0]), "different native assignment")
        check()
        require(same(read_record(root/"terms.json"), term) and same(read_record(root/"funding.json"), grant),
                "changed funding grant")
        receipt = native(cli, "fund-capital-assignment", req["tip"], [
            "--terms", str(root/"terms.json"), "--descriptor", req["descriptor"], "--object", str(obj),
            "--funding", str(root/"funding.json"), "--output-packet", str(packet)])
        retained(root/"receipt.json", canonical(receipt))
        done = None
    result = dict(packet=read_record(packet), receipt=read_record(root/"receipt.json"))
    require(verify(req, result) == read_object(obj), "assignment differs from signed original")
    expected = dict(intent=sha256(intent).hexdigest(), result=sha256(canonical(result)).hexdigest())
    if done is None:
        retained(root/"completed.json", canonical(expected))
    else:
        require(same(done, expected), "different completed capital packet")
    check()
    return result


def issue(args, rpc, req, directory, expected, verify_service, *, submission=None):
    """IBM only, after issuer.execute has authenticated this process and release."""
    from testnet12_mad2_bundle import SOURCE, launch
    req = dict(req)
    reopen = req.pop("reopenOnly", None)
    require(type(reopen) is bool and (submission is None or reopen is True) and expected["unit"] == launch.IBM and expected["sourceCommit"] == SOURCE
            and set(req) == {"tip", "parent", "virtual", "daa", "profile", "quote", "terms", "descriptor",
                             "decisionBlock", "decisionMarker", "modelViewSha256", "ownerPublic"}
            and same(req["profile"], {k:expected[k] for k in gate.IDENTITY})
            and all(gate.digest64(req[k]) for k in ("tip", "parent", "decisionBlock", "decisionMarker", "descriptor"))
            and args.parent == req["parent"] and args.db is None and args.mad2_release
            and gate.uint(req["daa"]) and gate.uint(req["virtual"]), "wrong assignment host, profile or request")
    raw = req["terms"].encode()
    capital.check_quote(req["quote"], req["profile"], raw=raw)
    cli = c.EnrollmentCli(args, directory)
    require(cli.first and cli.first["activation_daa"] == expected["activationDaa"]
            and cli.digest.hex() == expected["profileSha256"]
            and c.pinned_candidate(args.candidate)["descriptor"] == req["descriptor"], "wrong assignment candidate")

    def check():
        verify_service()
        who, data = capital.sample(rpc, req["profile"], raw=raw)
        cp, r = data["cp"], data["admission"]
        model = r["model"]
        require(who["peer"] == expected["service"]["peer"] and who["importEpoch"] == expected["service"]["importEpoch"]
                and (cp["block"], cp["parent"], cp["daa"], cp["virtualDaa"])
                == (req["tip"], req["parent"], req["daa"], req["virtual"])
                and data["ownerPublic"] == req["ownerPublic"] and capital.model_digest(model) == req["modelViewSha256"]
                and r["authorityEnrolled"] is model["effectiveAdmissionYes"] is True and capital.market_ready(model)
                and model["miningAuthorized"] is True and model["stopped"] is model["burnPaused"] is False
                and model["effectiveAdmissionOpening"]["descriptor"] == req["descriptor"]
                and model["effectiveAdmissionMarker"] == req["decisionMarker"]
                and model["effectiveAdmissionBlock"] == req["decisionBlock"], "changed local assignment view")

    from testnet12_mad2_dispatch import issuer_lock
    with issuer_lock() as base:
        require(base == BASE, "wrong assignment issuer directory")
        for stage in ("proposal", "vote"):
            private_directory(base/("first-model-"+stage))
        proposal = read_record(base/"first-model-proposal"/"verified.json")
        vote = read_record(base/"first-model-vote"/"verified.json")
        tip, report = c.selected_admission(rpc)
        require(tip == req["tip"] and vote["yes"] is True and vote["decisionMarker"] == req["decisionMarker"],
                "wrong original assignment vote")
        receipt = c.verify_vote_packets(args, rpc, proposal, vote, tip, report)
        require(receipt["decisionBlock"] == req["decisionBlock"] and receipt["descriptor"] == req["descriptor"]
                and receipt["miningAuthorized"] is True and capital.market_ready(receipt),
                "assignment decision not accepted locally")
        if submission is not None and "delivery" in submission:
            require(reopen, "delivery cannot sign")
            original = read_record(BASE/NAME/"intent.json")
            signed = run_once(original, cli, check, reopen=True)
            require(same(submission["delivery"], req), "different delivery review")
            check_descendant(rpc, original, req, signed)
            return canonical(send_original(cli, directory, original, signed, submission, check))
        signed = run_once(req, cli, check, reopen=reopen)
        if submission is not None:
            return canonical(send_original(cli, directory, req, signed, submission, check))
        return canonical(signed)


def prepare(args, peers, quote, *, observe, invoke):
    """Controller. Reserve only the separate first-assignment input. Never relay."""
    return _operate(args, peers, quote, observe=observe, invoke=invoke, send=False)


def submit(args, peers, quote, *, observe, invoke):
    """Only the already signed, pinned packet. Never repeat an interrupted submission."""
    return _operate(args, peers, quote, observe=observe, invoke=invoke, send=True)


def prepare_and_submit(args, peers, quote, *, observe, invoke):
    """One fresh assignment only. Never recover a prior attempt in this path."""
    return _operate(args, peers, quote, observe=observe, invoke=invoke, send=True, fresh=True)


def deliver_saved(args, peers, quote, *, observe, invoke, packet_sha256):
    """First delivery of an already signed, never submitted assignment."""
    require(isinstance(packet_sha256, str) and len(packet_sha256) == 64, "missing packet pin")
    return _operate(args, peers, quote, observe=observe, invoke=invoke, send=True, saved=packet_sha256)


def _operate(args, peers, quote, *, observe, invoke, send, fresh=False, saved=None):
    from smol_fee_budget import check_unreserved, fee_writer
    from testnet12_mad2_dispatch import exclusive
    from testnet12_mad2_bundle import SOURCE, launch
    db = Path(args.db).resolve(strict=True)
    private_directory(db.parent)
    point = observe()
    pinned = capital.observation_point(point)

    def checked():
        live = observe()
        require(same(pinned, capital.observation_point(live)), "different capital observation")
        return live

    if fresh or saved is not None:
        initial = [point]

        def boundary():
            return initial.pop() if initial else checked()

        result = capital.collect(peers, quote, args=args, observe=boundary, bracket=True)
    else:
        result = capital.collect(peers, quote, args=args, observe=checked)
    issuer = point["serviceObservations"][launch.IBM]
    require(result["decisionVerified"] is True and result["matchingPeers"] == 4 and issuer["sourceCommit"] == SOURCE
            and result["descriptor"] == c.pinned_candidate(args.candidate)["descriptor"], "unverified assignment decision")
    raw = capital.TERMS.read_bytes()
    term = capital.terms(raw)
    req = dict(tip=result["selectedBlock"], parent=result["selectedParent"], virtual=result["virtualDaa"],
               daa=result["selectedDaa"], profile={k:issuer[k] for k in gate.IDENTITY}, quote=quote,
               terms=raw.decode(), **{k: result[k] for k in ("descriptor", "decisionBlock", "decisionMarker",
                                                            "modelViewSha256", "ownerPublic")})
    root = db.with_name(db.name+"."+NAME)
    with fee_writer(db, preparing=True):
        check_unreserved(db, set(), {term["input"]})
        if not fresh and saved is None:
            checked()
        reopen = os.path.lexists(root)
        require(not fresh or not reopen, "existing assignment requires reconciliation")
        require(fresh or not send or reopen, "prepare the first assignment separately")
        delivery = None
        if saved is not None:
            require(reopen and send and not fresh, "missing signed assignment")
            private_directory(root)
            delivery, req = req, read_record(root/"intent.json")
        if reopen:
            private_directory(root)
            require(same(read_record(root/"intent.json"), req), "previous capital intent requires reconciliation")
        else:
            root.mkdir(mode=0o700)
            sync_directory(root.parent)
            retained(root/"intent.json", canonical(req))
        require(not any(os.path.lexists(root/name) for name in ("submit.json", "response.json")),
                "assignment submission already attempted; reconcile original")
        path = root/"signed.json"
        marker = root/"completed.json"
        if (send and not fresh) or os.path.lexists(path) or os.path.lexists(marker):
            signed = read_record(path)
            require(same(read_record(marker), dict(sha256=sha256(canonical(signed)).hexdigest())),
                    "changed capital receipt")
        else:
            signed = document(invoke("IBM", issuer, "assignment", canonical(dict(req, reopenOnly=reopen))))
            verify(req, signed, controller=True)
            retained(path, canonical(signed))
            retained(marker, canonical(dict(sha256=sha256(canonical(signed)).hexdigest())))
        verify(req, signed, controller=True)
        if delivery is not None:
            from concurrent.futures import ThreadPoolExecutor
            require(send_record(req, signed)["packetSha256"] == saved, "wrong saved assignment")
            with ThreadPoolExecutor(4) as pool:
                list(pool.map(lambda peer: check_descendant(peer, req, delivery, signed), peers))
        checked()
        if send:
            record = send_record(req, signed, delivery)
            if delivery is not None:
                req = delivery
            exclusive(root/"submit.json", record)
            payload = dict(tip=req["tip"], original=dict(req, reopenOnly=True), submission=record)
            response = document(invoke("IBM", issuer, "assignment-submit", canonical(payload)))
            require(same(response, acknowledged(record)), "wrong assignment submission response")
            exclusive(root/"response.json", response)
            return response
        return dict(transactionId=signed["receipt"]["transactionId"], selectedBlock=req["tip"],
                    packetSha256=sha256(canonical(signed["packet"])).hexdigest(),
                    assignmentSompi=term["assignmentSompi"], feeSompi=result["feeSompi"], submitted=False)


def check_descendant(peer, original, current, signed):
    from testnet12_selected_carrier import selected_group
    record = send_record(original, signed, current)
    block = c.block(peer, original["tip"])
    require(block["verboseData"]["selectedParentHash"] == original["parent"]
            and block["header"]["daaScore"] == original["daa"]
            and selected_group(peer, original["tip"], current["tip"], record["transactionId"]) is None
            and peer.call("getBlockDagInfo")["sink"] == current["tip"], "changed or accepted assignment")


def send_record(req, signed, delivery=None):
    from testnet12_selected_carrier import transaction_hash
    verify(req, signed)
    tx, = signed["packet"]["transactions"]
    txid = transaction_hash(tx, identifier=True)
    require(txid == signed["receipt"]["transactionId"], "assignment ID differs from signed bytes")
    record = dict(tip=req["tip"], parent=req["parent"], transactionId=txid, feeSompi=signed["receipt"]["feeSompi"],
                intentSha256=sha256(canonical(req)).hexdigest(),
                packetSha256=sha256(canonical(signed["packet"])).hexdigest(),
                signedHash=transaction_hash(tx), resendAuthorized=False)
    if delivery is not None:
        from testnet12_mad2_producer import epoch
        point = {k: delivery[k] for k in ("tip", "parent", "daa", "virtual")}
        require(same(delivery, dict(req, **point)) and gate.digest64(point["tip"]) and gate.digest64(point["parent"])
                and point["tip"] not in (req["tip"], point["parent"])
                and gate.uint(point["daa"]) and gate.uint(point["virtual"])
                and req["daa"] <= point["daa"] <= point["virtual"]
                and epoch(req["daa"]) == epoch(max(point["daa"]+1, point["virtual"])),
                "changed assignment terms or epoch")
        record["delivery"] = delivery
        record["deliveryPacketSha256"] = sha256(canonical(delivery_packet(signed, delivery))).hexdigest()
    return record


def delivery_packet(signed, delivery):
    return dict(signed["packet"], pinned_block=delivery["tip"], source_parent=delivery["parent"])


def acknowledged(record):
    return dict(record, cliAcknowledged=True, acceptanceVerified=False)


def send_original(cli, directory, req, signed, record, check):
    """Under IBM's common issuer lock. A failed invocation still consumes the send intent."""
    from testnet12_mad2_dispatch import exclusive
    delivery = record.get("delivery")
    require(same(send_record(req, signed, delivery), record), "different first assignment submission")
    root = BASE/NAME
    private_directory(root)
    require(not any(os.path.lexists(root/name) for name in ("submit.json", "response.json")),
            "issuer already attempted assignment submission")
    packet = directory/"capital-submit.json"
    exclusive(packet, signed["packet"] if delivery is None else delivery_packet(signed, delivery))
    check_cli(cli.binary, cli.release)
    check()
    require(sha256(cli.profile.read_bytes()).digest() == cli.digest
            and sha256(packet.read_bytes()).hexdigest() == record.get("deliveryPacketSha256", record["packetSha256"]), "changed capital profile or packet")
    exclusive(root/"submit.json", record)
    command = [*cli.prefix, "--output", "json", "mining", "submit-paid-hex64", "--packet", str(packet)]
    response = document(subprocess.check_output(command, stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                                env={"PATH": "/usr/bin:/bin", "HOME": str(directory)}, timeout=90))
    require(same(response, dict(transactionIds=[record["transactionId"]])), "different assignment transaction ID")
    answer = acknowledged(record)
    exclusive(root/"response.json", answer)
    return answer
