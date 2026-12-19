"""Bind a single recovery delivery to its reviewed pair and native receipt.

One controller intent and one issuer intent. The four-peer reader independently checks the
accepted child, bond owners, signed hashes and consumption of both inputs.
"""
import os
from hashlib import blake2b, sha256

import testnet12_enrollment_handover as h
from tempfile import NamedTemporaryFile
from testnet12_mad2_handoff import same
from testnet12_mad2_payments import canonical, require, private_directory

d = h.d
INTENT = "first-held-delivery.json"


def binding(request, packet, services):
    return _project(request, d.check_funded_enrollment(packet), packet["rosterMarker"], services)[0]


def _project(request, origin, marker, services):
    issuer = services[d.UNITS["IBM"]]
    require(h.digest(issuer) == request["issuerSha256"], "changed delivery issuer")
    view = h.projection(request, origin)
    cp = request["point"]
    wire = canonical(dict(origin, pinned_block=cp["block"], source_parent=cp["parent"]))
    require(sha256(wire).hexdigest() == view["envelopeSha256"], "changed projected envelope")
    txs = origin["transactions"]
    terms = dict(stageId=request["stageId"], parent=cp["block"], reviewedParent=cp["parent"],
                 deadlineExclusive=request["deadlineExclusive"], marker=marker,
                 transactionIds=[d.transaction_hash(tx, identifier=True) for tx in txs],
                 transactionHashes=[d.transaction_hash(tx) for tx in txs],
                 feeInputs=[tx["inputs"][0]["previousOutpoint"] for tx in txs])
    return dict(version=1, candidateSha256=h.digest(request), projection=view, enrollment=terms,
                importEpoch=issuer["service"]["importEpoch"], packetBlake2b=blake2b(wire).hexdigest(),
                resendAuthorized=False), wire


def native(intent, raw, pin):
    record = d.read_intent(raw, pin, intent["packetBlake2b"], intent["importEpoch"])
    require(same(record["enrollment"], intent["enrollment"]), "different recovery submission")
    return record


def _read(db, stage, services, packet, point, custody, raw, pin):
    request = h._reserved(db, stage, services, packet, point, custody, raw, pin)
    require(same(d.read_record(db.with_name(db.name+"."+h.JOURNAL)), request), "changed retained request")
    return request, binding(request, packet, services)


def deliver(db, stage, services, packet, point, custody, *, raw, pin, verify, install):
    """One attempt, including if the connection fails after writing the intent."""
    private_directory(db.parent)
    path = db.with_name(db.name+"."+INTENT)
    with d.fee_writer(db, preparing=True):
        require(not os.path.lexists(path), "delivery already attempted")
        def read():
            return _read(db, stage, services, packet, point, custody, raw, pin)
        request, intent = read()
        result = verify(canonical(request))
        expected = dict(h.acknowledge(request), templateRechecked=True, submissionAuthorized=False,
                        projection=intent["projection"])
        require(same(result, expected) and same(read(), (request, intent)), "changed delivery review")
        d.exclusive(path, intent)
        require(same(d.read_record(path), intent), "uncertain delivery reservation")
        reply = install(canonical(intent))
        require(same(reply, dict(intentSha256=h.digest(intent), inboxInstalled=True, submissionConfirmed=False,
                                 acceptanceConfirmed=False, resendAuthorized=False))
                and same(d.read_record(path), intent) and same(read(), (request, intent)), "uncertain installation")
        return reply


def accepted(db, stage, services, packet, point, custody, *, raw, pin, receipt, receipt_pin,
             channels, identity, models):
    """Read only, including after an interrupted delivery. Never calls install."""
    import testnet12_mad2_recheck as fleet
    private_directory(db.parent)
    path = db.with_name(db.name+"."+INTENT)
    with d.fee_writer(db, preparing=True):
        def read():
            _, intent = _read(db, stage, services, packet, point, custody, raw, pin)
            require(same(d.read_record(path), intent), "different delivery journal")
            return native(intent, receipt, receipt_pin)
        record = read()
        report = fleet.collect(channels, identity, stage, models, services, submission=record)
        history = report["history"]
        proof = history["pair"]["submission"]
        require(report["matchingPeers"] == 4 and history["phase"] == "registered"
                and history["registrationBlock"] == record["child"]
                and proof["intentSha256"] == receipt_pin and proof["feeInputsAbsent"] is True
                and proof["virtualDaa"] == report["before"]["nodes"][0]["virtualDaa"]
                and same(read(), record), "uncertain recovery acceptance")
        return report

def install_once(message, stage, services, policies, models, custody, before, *, raw, pin):
    """IBM only. Use the same signed pair and a new, independently checked outer envelope."""
    base = d.PACKET.parent.parent
    request = d.read_record(base / h.JOURNAL)
    checked = h.receive("IBM", canonical(request), stage, services, policies, models, custody,
                        before, raw=raw, pin=pin, recheck=True)
    with d.issuer_lock() as locked:
        require(locked == base and not os.path.lexists(base / INTENT), "existing delivery evidence")
        req = d.read_record(base / d.DISPATCH)["request"]
        seal = h.audit.installed(stage, custody["issuer"], req, withdrawal=custody["withdrawal"])
        original, hashes = d.original(stage, custody["issuer"], req)
        marker = d.roster(d.MANIFEST.read_bytes())[0]["rosterMarker"]
        intent, wire = _project(request, d.document(original), marker, services)
        require(message == canonical(intent) and hashes == intent["enrollment"]["transactionHashes"]
                and checked == canonical(dict(h.acknowledge(request), templateRechecked=True,
                                              submissionAuthorized=False, projection=intent["projection"])),
                "unmatched delivery intent")
        with NamedTemporaryFile(dir=base) as pending:
            pending.write(wire)
            pending.flush()
            os.fsync(pending.fileno())
            require(same(d.read_record(base / h.JOURNAL), request)
                    and same(h.audit.installed(stage, custody["issuer"], req,
                                               withdrawal=custody["withdrawal"]), seal),
                    "changed custody before delivery")
            d.exclusive(base / INTENT, intent)
            require(same(d.read_record(base / INTENT), intent), "changed delivery evidence")
            d.PACKET.parent.mkdir(mode=0o700)
            d.sync_directory(base)
            private_directory(d.PACKET.parent)
            require(not any(d.PACKET.parent.iterdir()), "unexpected delivery inbox")
            os.link(pending.name, d.PACKET, follow_symlinks=False)
            d.sync_directory(d.PACKET.parent)
        d.sync_directory(base)
        require(h.audit.mailbox_bytes(d.PACKET) == wire, "uncertain delivered bytes")
        return canonical(dict(intentSha256=h.digest(intent), inboxInstalled=True,
                              submissionConfirmed=False, acceptanceConfirmed=False, resendAuthorized=False))
