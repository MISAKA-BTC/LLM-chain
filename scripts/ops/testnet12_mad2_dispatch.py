"""One handoff from the controller's original MAD2 reservation to IBM's heartbeat.

Only publish() and its dedicated execute() endpoint can install the local
authorization. A mailbox entry is not proof of a sent or accepted block.
"""
from contextlib import closing, contextmanager
import fcntl
from hashlib import blake2b, sha256, sha3_512
import os
from pathlib import Path
import stat
import subprocess
from tempfile import NamedTemporaryFile

import smol_admission_carriers as c
from smol_fee_budget import LIMITS, check_funded_enrollment, fee_writer, lookup, lookup_packet
from review_smol_committee_terms import SERVICE_DURATION, consent_messages, read_manifest
from testnet12_mad2_ballots import roster
import testnet12_mad2_bundle as bundle
from testnet12_mad2_service_reader import inspect_service
from testnet12_mad2_consent import read_owners
from testnet12_mad2_follow import DOMAIN, SERVICE_SEATS, encoded, read_intent
from testnet12_mad2_handoff import same
from testnet12_mad2_fee_probe import MATURITY_DAA, check_inputs
from testnet12_selected_carrier import transaction_hash
from testnet12_mad2_issuer import MANIFEST, UNITS, PORTS
from testnet12_mad2_model_fees import read_record
from testnet12_mad2_owners import signing_point, verify_replies
from testnet12_mad2_payments import FIRST_DISPATCH as DISPATCH, FIRST_HOLD
from testnet12_mad2_payments import canonical, check_profile, document, gate, private_directory, require, retained, sync_directory
from testnet12_mad2_reservation import BINDING, BINDING_INPUT, ENROLLMENT_INPUT
from palw_fleet_pin import identity, selected
from testnet12_mad2_inputs import template

PACKET = bundle.PACKET
SUBMIT = "testnet12-mad2-first-submit.json"


def empty_inbox():
    private_directory(PACKET.parent.parent)
    require(not os.path.lexists(PACKET.parent.parent/FIRST_HOLD), "retained first enrollment hold")
    private_directory(PACKET.parent)
    require(not any(PACKET.parent.iterdir()), "nonempty heartbeat directory; reconcile the original attempt")


def prepare_empty():
    """Prepare a private empty directory before any signature. Never writes a packet."""
    base = PACKET.parent.parent
    private_directory(base.parent)
    private_directory(base)
    require(not any(os.path.lexists(base / name) for name in (
        DISPATCH, FIRST_HOLD, "first-signed-pair.json", "first-consent.json", "first-enrollment.json",
        "first-consent-transaction.json", "first-enrollment-transaction.json",
        ".testnet12-mad2-first-consent", ".testnet12-mad2-first-enrollment")),
        "existing enrollment records; preserve them")
    created = False
    if not os.path.lexists(PACKET.parent):
        PACKET.parent.mkdir(mode=0o700)
        sync_directory(base)
        created = True
    empty_inbox()
    return dict(created=created, empty=True, packetInstalled=False)


def packet_request(stage, cp, virtual, expected, envelope, ids):
    """Send only pins. The heartbeat host must recover the packet from its local signed original."""
    cut = stage["activation_daa"]
    end = cut + SERVICE_DURATION
    require(expected["unit"] == UNITS["IBM"] and expected["sourceCommit"] == bundle.SOURCE
            and expected["activationDaa"] == cut and stage["genesis"] == c.TESTNET12_GENESIS
            and all(gate.uint(x) for x in (cut, end, cp["parentDaa"], cp["daa"], virtual))
            and cut <= cp["parentDaa"] <= cp["daa"] <= virtual < end,
            "wrong first service or no eligible child")
    require(set(envelope) == {"source_parent", "pinned_block", "genesis", "transactions"}
            and envelope["genesis"] == stage["genesis"] and envelope["pinned_block"] == cp["block"]
            and envelope["source_parent"] == cp["parent"] and cp["block"] != cp["parent"]
            and all(gate.digest64(cp[k]) for k in ("block", "parent", "palwCommitment"))
            and len(ids) == len(set(ids)) == len(envelope["transactions"]) == 2
            and all(gate.digest64(t) for t in ids), "different original point or pair")
    fees = []
    for tx, source, value, cap in zip(envelope["transactions"], (ENROLLMENT_INPUT, c.CONSENT_FEE_INPUT),
                                     (c.ROOTS[ENROLLMENT_INPUT], c.CONSENT_INPUT_SOMPI),
                                     (LIMITS["enrollment"], c.CONSENT_FEE_CAP), strict=True):
        key, change = c.payment(tx)
        require(key == source and tx["inputs"][0]["signatureScript"] and 0 < value-change <= cap,
                "different original enrollment fees")
        fees.append(value-change)
    raw = canonical(envelope)
    require(0 < len(raw) <= 1 << 20, "oversize enrollment")
    return dict(stageId=sha3_512(DOMAIN+encoded(stage)).hexdigest(), deadlineExclusive=end, virtual=virtual,
                point={key: cp[key] for key in ("block", "parent", "daa", "parentDaa", "palwCommitment")},
                importEpoch=expected["service"]["importEpoch"], serviceSha256=sha256(canonical(expected)).hexdigest(),
                transactionIds=ids, fees=fees, packetBlake2b=blake2b(raw).hexdigest())


def exclusive(path, value):
    """A partial record blocks all retries, including after loss of the remote reply."""
    with os.fdopen(os.open(path, os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_WRONLY, 0o600), "wb") as stream:
        stream.write(canonical(value))
        stream.flush()
        os.fsync(stream.fileno())
    sync_directory(path.parent)


def acknowledgement(req):
    return dict(packetBlake2b=req["packetBlake2b"], stageId=req["stageId"], inboxInstalled=True,
                submissionConfirmed=False, acceptanceConfirmed=False, resendAuthorized=False)


def publish(db, stage, replies, *, peer, observe, invoke):
    """Controller only. Lock the reserved pair and persist the request before authenticated transport."""
    db = Path(db).resolve(strict=True)
    private_directory(db.parent)
    with fee_writer(db, preparing=True):
        record = db.with_name(db.name+".first-dispatch.json")
        require(not os.path.lexists(record), "first dispatch attempted; reconcile the original request")
        packet = lookup_packet(db, "enrollment")
        envelope = check_funded_enrollment(packet)
        support = packet["committeeConsent"]
        ids = [packet["transactionId"], support["transactionId"]]
        live = observe()
        point = signing_point(stage, live)
        cp = live["before"]["checkpoint"]
        expected = point["services"][UNITS["IBM"]]
        req = packet_request(stage, cp, point["virtual"], expected, envelope, ids)
        require(lookup(db, "binding") == dict(txid=BINDING, outpoint=BINDING_INPUT, fee=LIMITS["binding"])
                and same(lookup(db, "enrollment", include_transaction=True),
                         dict(txid=ids[0], outpoint=ENROLLMENT_INPUT, fee=req["fees"][0], transaction=packet["transaction"]))
                and support["feeSompi"] == req["fees"][1] and support["inputSompi"] == c.CONSENT_INPUT_SOMPI,
                "different controller fee reservation")
        raw = SERVICE_SEATS.read_bytes()
        manifest = read_manifest(stage["activation_daa"], raw)
        authority, _, _ = roster(raw)
        require(peer.call("getInfo")["p2pId"] == expected["service"]["peer"]
                and same({k: packet[k] for k in authority}, authority) and manifest["planId"] == stage["admission_plan"],
                "different controller registration or issuer")
        _, keys, _ = read_owners(peer, cp, manifest)
        consent = verify_replies(keys, consent_messages(stage["activation_daa"], raw), manifest, replies)
        require(envelope["transactions"][0]["payload"] == manifest["mad2EnrollmentPayloadHex"]
                and envelope["transactions"][1]["payload"] == consent.hex(), "different signed owner consents")
        require(same(point, signing_point(stage, observe())), "changed before first dispatch")
        exclusive(record, req)
        result = document(invoke("IBM", expected, canonical(req)))
        require(same(result, acknowledgement(req)), "uncertain first dispatch; inspect both original records")
        return result


def original(stage, expected, req):
    """Reconstruct the pair and validate the CLI's durable parent seal, without any signing command."""
    base = PACKET.parent.parent
    pair = read_record(base/"first-signed-pair.json")
    receipt, envelope = pair["receipt"], pair["envelope"]
    ids = [receipt["transactionId"], receipt["committeeConsentTransactionId"]]
    cp = req["point"]
    require(same(req, packet_request(stage, cp, req["virtual"], expected, envelope, ids))
            and receipt["pinnedBlock"] == cp["block"] and receipt["payer"] == c.ADDRESS
            and receipt["class"] == c.CLASS and receipt["containerRoot"] == c.CONTAINER
            and gate.uint(receipt["feeSompi"]) and receipt["feeSompi"] == req["fees"][0], "changed first payment receipt")
    for tx, role in zip(envelope["transactions"], ("enrollment", "consent"), strict=True):
        directory = base/(".testnet12-mad2-first-"+role)
        private_directory(directory)
        saved = read_record(directory/"signature.completed.json")
        require(gate.uint(saved["version"]) and saved["version"] == 1 and same(saved["payload"], tx)
                and same(read_record(base/f"first-{role}-transaction.json"), tx), "changed native signature")
    seal = read_record(base/".testnet12-mad2-first-enrollment"/"handoff.json")
    companion = seal["companion"]
    require(seal["stage"] == req["stageId"] and seal["id"] == ids[0] and companion["consentId"] == ids[1]
            and companion["class"] == c.CLASS and companion["container"] == c.CONTAINER
            and same(seal["origin"], dict(block=cp["block"], parent=cp["parent"], daa=cp["daa"]))
            and gate.digest64(seal["hash"]) and gate.digest64(companion["consentHash"])
            and seal["hash"] != companion["consentHash"], "different native handoff")
    manifest = document(MANIFEST.read_bytes())
    txs = envelope["transactions"]
    require(manifest["planId"] == stage["admission_plan"] and txs[0]["payload"] == manifest["mad2EnrollmentPayloadHex"]
            and txs[1]["payload"].startswith(b"MAD2BD01".hex()), "different issuer committee")
    hashes = [seal["hash"], companion["consentHash"]]
    require([transaction_hash(tx, identifier=True) for tx in txs] == ids
            and [transaction_hash(tx) for tx in txs] == hashes, "different sealed transaction ID or hash")
    return canonical(envelope), hashes


def _install(req, packet, hashes, recheck, final_check):
    """Run under the issuer lock. No overwrite or replay after the transition to a durable intent."""
    empty_inbox()
    base = PACKET.parent.parent
    require(blake2b(packet).hexdigest() == req["packetBlake2b"], "wrong mailbox digest")
    with NamedTemporaryFile(dir=base, prefix=".enrollment-") as pending:
        pending.write(packet)
        pending.flush()
        os.fsync(pending.fileno())
        recheck()
        empty_inbox()
        exclusive(base/DISPATCH, dict(request=req, transactionHashes=hashes))
        final_check()
        empty_inbox()
        # The heartbeat loader can see either no packet or the complete, fsynced file.
        # A failure beyond this point is uncertain even if no reply reached the controller.
        os.link(pending.name, PACKET, follow_symlinks=False)
        sync_directory(PACKET.parent)
    sync_directory(base)
    return canonical(acknowledgement(req))


@contextmanager
def issuer_lock():
    base = PACKET.parent.parent
    private_directory(base)
    with os.fdopen(os.open(base/".first-fee.lock", os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK), "r+b") as lock:
        meta = os.fstat(lock.fileno())
        require(stat.S_ISREG(meta.st_mode) and meta.st_nlink == 1 and meta.st_uid == os.geteuid()
                and not meta.st_mode & 0o077, "unsafe first fee lock")
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield base


def read_signed(host, pins, expected, raw):
    """Read an already sealed, undispatched pair. No seed, signing command or heartbeat write."""
    unit = UNITS["IBM"]
    require(host == "IBM" and expected["unit"] == unit, "wrong recovery host")
    request = document(raw)
    require(raw == canonical(request) and set(request) == {"stage", "point", "virtual"}, "bad recovery request")
    cp, virtual = request["point"], request["virtual"]
    profile = bundle.launch.NEW / f"mad2-{expected['profileSha256']}.json"

    def verify():
        current = bundle.inspect(unit, pins["prior"], pins["release"], pins["preview"], pins["launcher"])
        require(same(current, expected), "changed recovery service")
        bundle.launch.check_file(profile, expected["profileSha256"])
        bundle.launch.check_file(MANIFEST, c.SERVICE_MANIFEST)
        empty_inbox()

    with issuer_lock() as base:
        verify()
        require(not os.path.lexists(base / DISPATCH), "use the first submission recovery path")
        stage = check_profile(profile.read_bytes())
        require(same(stage, request["stage"]), "wrong first enrollment profile")
        saved = read_record(base / "first-signed-pair.json")
        receipt, envelope = saved["receipt"], saved["envelope"]
        ids = [receipt["transactionId"], receipt["committeeConsentTransactionId"]]
        req = packet_request(stage, cp, virtual, expected, envelope, ids)
        pair, hashes = original(stage, expected, req)
        require(pair == canonical(envelope), "pair changed during recovery")
        authority, _, _ = roster(MANIFEST.read_bytes())
        with closing(c.WsRpc(port=PORTS[unit], timeout=45)) as rpc:
            node = identity(rpc)
            require(node["peer"] == expected["service"]["peer"] and node["importEpoch"] == req["importEpoch"]
                    and all(node[k] == expected[k] for k in gate.IDENTITY), "different recovery peer")
            point = selected(rpc, cp["block"])
            require(all(point[k] == cp[k] for k in ("parent", "daa", "palwCommitment")), "different recovery tip")
            check_inputs(rpc, cp, virtual, MATURITY_DAA)
        require(original(stage, expected, req) == (pair, hashes), "first journal changed during recovery")
        verify()
        packet = dict(**authority, transactionId=ids[0], transaction=envelope["transactions"][0],
                      selectedParent=cp["parent"], templateParent=cp["block"], signedStage=envelope,
                      committeeConsent=dict(transactionId=ids[1], feeInput=c.CONSENT_FEE_INPUT,
                                            inputSompi=c.CONSENT_INPUT_SOMPI, feeSompi=req["fees"][1]))
        return canonical(dict(packet=packet, transactionHashes=hashes))


def execute(host, pins, expected, raw, *, prepared=None):
    """Dedicated IBM action. Use authenticated local pins from running.collect, never from the request."""
    require(host == "IBM" and expected["unit"] == UNITS["IBM"], "first dispatch requires the IBM service")
    req = document(raw)
    require(raw == canonical(req), "noncanonical dispatch request")
    cp, epoch = req["point"], req["importEpoch"]
    require(gate.uint(epoch), "missing import epoch")
    with issuer_lock() as base:
        empty_inbox()
        require(not os.path.lexists(base/DISPATCH), "original dispatch exists; reconcile")
        profile = bundle.launch.NEW / f"mad2-{expected['profileSha256']}.json"
        bundle.launch.check_file(profile, expected["profileSha256"])
        bundle.launch.check_file(MANIFEST, c.SERVICE_MANIFEST)
        stage = check_profile(profile.read_bytes())
        packet, hashes = original(stage, expected, req)
        unit = UNITS["IBM"]
        with closing(c.WsRpc(port=PORTS[unit], timeout=45)) as rpc:
            def check_service():
                current = inspect_service(unit, pins, expected, prepared)
                require(same(current, expected), "different installed committee service")
                node = identity(rpc)
                require(node["peer"] == expected["service"]["peer"] and node["importEpoch"] == epoch
                        and all(node[k] == expected[k] for k in gate.IDENTITY), "changed first issuer")
                point = selected(rpc, cp["block"])
                require(all(point[k] == cp[k] for k in ("parent", "daa", "palwCommitment")), "changed first tip")
                return dict(point, **{k: node[k] for k in gate.IDENTITY})

            point = check_service()
            # The Rust enrollment review reopens the selected carriage and the actual bond companion.
            manifest = document(MANIFEST.read_bytes())
            signed = document(packet)["transactions"]
            manifest["bondConsentTransaction"] = signed[1]
            with NamedTemporaryFile(dir=base) as temp:
                temp.write(canonical(manifest))
                temp.flush()
                cmd = [str(bundle.ROOT/"misaka"), "--network", "testnet-12", "--rpc", f"127.0.0.1:{PORTS[unit]-1}",
                       "--override-params-file", str(profile), "mining", "review-mad2-enrollment",
                       "--pinned-block", cp["block"], "--manifest", temp.name, "--class", c.CLASS]
                review = document(subprocess.check_output(cmd, stdin=subprocess.DEVNULL, timeout=60))
            c.check_live_profile(review, rpc)
            c.check_enrollment_window(review, cp["daa"])
            c.check_binding(review, "enrollment")
            require(review["selectedParent"] == cp["parent"] and review["daa"] == cp["parentDaa"]
                    and review["serviceUntilExclusive"] == req["deadlineExclusive"]
                    and review["marketAndAuthorityPreflightPassed"] is True
                    and review["committeeConsentTransactionPresent"] is True
                    and review["bindingReview"]["registeredHex64MarketEligible"] is True
                    and review["bindingReview"]["activeRegistrant"] == dict(outpoint=c.REGISTRANT_BOND, address=c.ADDRESS)
                    and all(review[k] == v for k, v in roster(MANIFEST.read_bytes())[0].items()),
                    "first enrollment is no longer eligible")
            coins = check_inputs(rpc, cp, req["virtual"], review["coinbaseSpendMaturityDaa"])
            candidate = template(rpc, point, req["virtual"], epoch, signed=signed)

            def recheck():
                require(same(point, check_service()) and original(stage, expected, req) == (packet, hashes)
                        and same(coins, check_inputs(rpc, cp, req["virtual"], review["coinbaseSpendMaturityDaa"]))
                        and same(candidate, template(rpc, point, req["virtual"], epoch, signed=signed)),
                        "first enrollment changed before installation")

            def final_check():
                require(same(point, check_service()) and same(candidate, template(rpc, point, req["virtual"], epoch, signed=signed)),
                        "first tip changed after durable intent")

            return _install(req, packet, hashes, recheck, final_check)


def read_native(host, request):
    """IBM recovery after an uncertain transport. Read only, including on missing/partial writes."""
    require(host == "IBM", "wrong submission host")
    base = PACKET.parent.parent
    private_directory(base)
    private_directory(PACKET.parent)
    dispatch = read_record(base/DISPATCH)
    req = document(request)
    require(same(dispatch["request"], req), "different controller dispatch")
    with os.fdopen(os.open(PACKET.parent/SUBMIT, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        meta = os.fstat(stream.fileno())
        require(stat.S_ISREG(meta.st_mode) and meta.st_nlink == 1 and meta.st_uid == os.geteuid()
                and not meta.st_mode & 0o077, "unsafe submission record")
        raw = stream.read(8193)
    submission = read_intent(raw, sha256(raw).hexdigest(), req["packetBlake2b"], req["importEpoch"])
    require(same(submission["enrollment"]["transactionHashes"], dispatch["transactionHashes"]),
            "signed transactions differ from the native handoff")
    return raw


def check_signed_pair(submission, envelope, packet):
    """Verify the controller's original bytes even when both issuer journals agree.

    Transaction IDs alone omit ordinary witnesses and mass. The native record
    must name the same two signed transactions, in order, as the reservation.
    """
    item = submission["enrollment"]
    txs = envelope["transactions"]
    ids = [transaction_hash(tx, identifier=True) for tx in txs]
    require(same(envelope, check_funded_enrollment(packet))
            and submission["packetBlake2b"] == blake2b(canonical(envelope)).hexdigest()
            and item["parent"] == envelope["pinned_block"] and item["reviewedParent"] == envelope["source_parent"]
            and item["marker"] == packet["rosterMarker"]
            and item["transactionIds"] == ids == [packet["transactionId"], packet["committeeConsent"]["transactionId"]]
            and item["transactionHashes"] == [transaction_hash(tx) for tx in txs]
            and same(item["feeInputs"], [tx["inputs"][0]["previousOutpoint"] for tx in txs]),
            "first submission does not match the signed pair")


def recover(db, *, fetch):
    """Return a native intent for running.collect. A missing intent must never trigger another publish."""
    db = Path(db).resolve(strict=True)
    with fee_writer(db, preparing=True):
        req = read_record(db.with_name(db.name+".first-dispatch.json"))
        packet = lookup_packet(db, "enrollment")
        envelope = check_funded_enrollment(packet)
        ids = [packet["transactionId"], packet["committeeConsent"]["transactionId"]]
        require(req["packetBlake2b"] == blake2b(canonical(envelope)).hexdigest() and req["transactionIds"] == ids,
                "changed controller packet")
        raw = fetch("IBM", canonical(req))
        digest = sha256(raw).hexdigest()
        submission = read_intent(raw, digest, req["packetBlake2b"], req["importEpoch"])
        check_signed_pair(submission, envelope, packet)
        item = submission["enrollment"]
        require(item["stageId"] == req["stageId"] and item["deadlineExclusive"] == req["deadlineExclusive"],
                "first submission does not match the signed pair term")
        retained(db.with_name(db.name+".first-native.json"), raw)
        return submission
