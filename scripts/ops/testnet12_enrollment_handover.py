"""One controller-to-issuer handover of a reviewed T12 recovery candidate.

This journal is separate from the miner inbox. It cannot authorize block
submission, replace a sealed parent, recreate a signature, or release a fee.
"""
from hashlib import sha256
import os

import testnet12_enrollment_audit as audit
import testnet12_enrollment_reader as reader
from testnet12_mad2_handoff import same
from testnet12_mad2_payments import canonical, document, require, private_directory
from testnet12_mad2_room import checked_projection
from testnet12_mad2_tip import check_candidate

d = audit.dispatch
JOURNAL = "first-held-candidate.json"


def digest(value):
    return sha256(canonical(value)).hexdigest()


def candidate(raw, pin, req, custody, services, hashes, mailbox):
    """Recheck the pinned private post-restart receipt. No transaction bytes in the request."""
    held = custody["withdrawal"]
    _, scope = reader.restart_scope(services, custody, req, mailbox, raw, pin, held["scopeSha256"])
    record = document(raw)
    trail = reader.checkpoint_trail(raw, pin, scope, req["point"]["block"], hashes, mailbox)
    live, review = record["result"], record["candidateReview"]
    cp, body, anchors = review["point"], review["candidate"], review["finality"]
    require(record.get("withdrawalSha256") == digest(held) and record["originalDaa"] == req["point"]["daa"]
            and same(record["feesSompi"], req["fees"]) and record["deadlineExclusive"] == req["deadlineExclusive"]
            and held["stageId"] == req["stageId"] and held["origin"] == trail["origin"]
            and review["verifiedOwnerConsents"] == 4 and all(review[k] is False for k in
                ("resendAuthorized", "signedPairReissued", "originalParentMatches", "submissionConfirmed", "acceptanceConfirmed")),
            "different held enrollment terms")
    require(cp["block"] == anchors["point"] == trail["tip"] and cp["daa"] == live["selectedDaa"]
            and anchors["origin"] == trail["origin"] and anchors["originStable"] is True
            and anchors["firstSelectedChild"] == held["firstSelectedChild"] == trail["firstSelectedChild"]
            and anchors["firstChildStable"] is True and audit.digest64(anchors["parentFinalityPoint"])
            and anchors["parentFinalityPoint"] not in (trail["tip"], trail["origin"])
            and all(d.gate.uint(cp[k]) for k in ("daa","parentDaa","blue"))
            and audit.digest64(cp["parent"]) and cp["parent"] != cp["block"]
            and req["point"]["daa"] <= cp["parentDaa"] <= cp["daa"] <= live["virtualDaa"] < req["deadlineExclusive"],
            "unsettled or expired held candidate")
    check_candidate(body, cp, body["palwStateRoot"], live["virtualDaa"])
    checked_projection(review["issuerHeartbeat"])
    native = review["nativeReviewSha256"]
    require(isinstance(native,str) and len(native)==64 and bytes.fromhex(native).hex()==native and int(native,16),
            "missing native enrollment review")
    return dict(version=1, stageId=req["stageId"], deadlineExclusive=req["deadlineExclusive"],
                requestSha256=digest(req), withdrawalSha256=digest(held), issuanceSha256=held["issuanceSha256"],
                receiptSha256=pin, scopeSha256=scope, issuerSha256=digest(services[d.UNITS["IBM"]]),
                mailboxSha256=mailbox, originalParent=trail["origin"], point=cp, candidate=body,
                heartbeat=review["issuerHeartbeat"], nativeReviewSha256=native,
                submissionAuthorized=False, resendAuthorized=False), trail


def projection(request, original):
    """Digest only. Keep the signed origin, receipt and miner directory untouched."""
    point, body = request["point"], request["candidate"]
    require(set(original) == {"genesis", "source_parent", "pinned_block", "transactions"}
            and original["genesis"] == d.c.TESTNET12_GENESIS
            and original["pinned_block"] == request["originalParent"] != point["block"]
            and len(original["transactions"]) == 2 and digest(original) == request["mailboxSha256"]
            and request["submissionAuthorized"] is False and request["resendAuthorized"] is False,
            "different original projection input")
    require(point["block"] in body["parents"] and point["parent"] != point["block"]
            and point["daa"] <= body["daa"] < request["deadlineExclusive"],
            "invalid projected parent or deadline")
    # Only the two outer routing fields differ. Neither is part of a transaction.
    wire = canonical(dict(original, source_parent=point["parent"], pinned_block=point["block"]))
    require(0 < len(wire) <= 1 << 20, "oversize projected envelope")
    return dict(envelopeSha256=sha256(wire).hexdigest(), envelopeBytes=len(wire),
                signedPairSha256=digest(original["transactions"]))


def acknowledge(request):
    return dict(candidateSha256=digest(request), retained=True, mailboxInstalled=False,
                submissionConfirmed=False, acceptanceConfirmed=False, resendAuthorized=False)


def _reserved(db, stage, services, packet, point, custody, raw, pin):
    """Caller holds the controller fee writer."""
    req, hashes, mailbox = reader.reservation(db, stage, custody["issuer"], point["checkpoint"], packet)
    intent = reader.issuance(db, stage, point["services"], point["checkpoint"], packet, req, point)
    require(intent == custody["withdrawal"]["issuanceSha256"], "different retained owner request")
    return candidate(raw, pin, req, custody, services, hashes, mailbox)[0]


def transfer(db, stage, services, packet, point, custody, *, raw, pin, preview, invoke):
    """Call only with a freshly collected four-peer review and authenticated issuer transport."""
    private_directory(db.parent)
    path = db.with_name(db.name+"."+JOURNAL)
    with d.fee_writer(db, preparing=True):
        require(not os.path.lexists(path), "candidate handover already attempted")
        def read():
            return _reserved(db, stage, services, packet, point, custody, raw, pin)
        request = read()
        checked = document(preview("IBM", canonical(request)))
        require(same(checked, dict(acknowledge(request), retained=False)) and same(read(), request),
                "changed candidate before durable handover")
        d.exclusive(path, request)
        reply = document(invoke("IBM", canonical(request)))
        require(same(reply, acknowledge(request)) and same(d.read_record(path), request) and same(read(), request),
                "uncertain held candidate handover")
        return reply


def receive(host, message, stage, services, policies, models, custody, before, *, raw, pin, retain=False, recheck=False):
    """IBM only. Verify against independent local records and a fresh read of the reviewed tip."""
    require(host == "IBM" and type(retain) is bool and type(recheck) is bool and not (retain and recheck), "wrong enrollment issuer")
    unit = d.UNITS[host]
    path = d.PACKET.parent.parent/JOURNAL
    def inspect():
        if not recheck:
            require(not os.path.lexists(path), "existing candidate handover")
        req = d.read_record(path.parent/d.DISPATCH)["request"]
        seal = audit.installed(stage, custody["issuer"], req, withdrawal=custody["withdrawal"])
        request, prefix = candidate(raw, pin, req, custody, services, seal["hashes"], seal["mailboxSha256"])
        require(message == canonical(request), "different controller candidate")
        if recheck:
            require(same(d.read_record(path), request), "different retained candidate")
        return req, seal, request, prefix
    with d.issuer_lock():
        req, seal, request, prefix = inspect()
    # check_peer takes the same issuer lock internally. Never hold it recursively.
    local = audit.check_peer(host, stage, req, seal["hashes"], services[unit], policies[unit], models,
                             before, prefix, review_candidate=True, custody=custody)
    record = document(raw)
    live = record["result"]
    current = local["result"]
    expected = dict(live["trail"], segmentStart=live["tip"], segmentEdges=0, segmentBodies=1)
    require(same(current, dict(live, trail=expected)) and same(local["seal"],seal),
            "issuer chain changed after review")
    review = local["review"]
    require(same(review["point"],request["point"]) and same(review["finality"],record["candidateReview"]["finality"])
            and same(review["candidate"],dict(request["candidate"],heartbeat=request["heartbeat"]))
            and review["report"] == request["nativeReviewSha256"], "issuer template changed after review")
    with d.issuer_lock():
        require(same(inspect(),(req, seal, request, prefix)), "held records changed during review")
        if recheck:
            original, hashes = d.original(stage, custody["issuer"], req)
            require(same(hashes, seal["hashes"]), "changed issuer transaction hashes")
            return canonical(dict(acknowledge(request), templateRechecked=True, submissionAuthorized=False,
                                  projection=projection(request, document(original))))
        if not retain:
            return canonical(dict(acknowledge(request), retained=False))
        d.exclusive(path, request)
        require(same(d.read_record(path), request), "candidate receipt not retained")
    return canonical(acknowledge(request))


def inspect_receipt(host, stage, custody, expected_digest):
    """Read the durable IBM copy only. Never call receive() on a lost response."""
    require(host == "IBM", "wrong receipt host")
    with d.issuer_lock() as base:
        path = base/JOURNAL
        request = d.read_record(path)
        require(digest(request) == expected_digest and request["submissionAuthorized"] is False
                and request["resendAuthorized"] is False, "different issuer candidate")
        req = d.read_record(base/d.DISPATCH)["request"]
        held = custody["withdrawal"]
        seal = audit.installed(stage, custody["issuer"], req, withdrawal=held)
        require(request["requestSha256"] == digest(req) and request["withdrawalSha256"] == digest(held)
                and request["mailboxSha256"] == seal["mailboxSha256"]
                and same(d.read_record(path), request), "changed issuer custody")
        return canonical(acknowledge(request))


def recover(db, stage, services, packet, point, custody, *, raw, pin, fetch):
    """Reconcile historical retention only, without inferring current template validity."""
    private_directory(db.parent)
    path = db.with_name(db.name+"."+JOURNAL)
    with d.fee_writer(db, preparing=True):
        def read():
            request = _reserved(db, stage, services, packet, point, custody, raw, pin)
            require(same(d.read_record(path), request), "different controller journal")
            return request
        request = read()
        reply = document(fetch("IBM",digest(request)))
        require(same(reply,acknowledge(request)) and same(read(),request), "uncertain issuer retention")
        return reply
