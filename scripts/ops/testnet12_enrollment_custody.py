"""Withdraw a never-submitted local enrollment from a stopped IBM producer.

No service control, new envelope, signature, broadcast or release of funds.
The original dispatch, grant journals and fee reservations stay in force.
"""
from hashlib import sha256
import os

import testnet12_enrollment_audit as audit
from testnet12_enrollment_reader import checkpoint_trail
import testnet12_stopped_db_backup as cold
from testnet12_mad2_handoff import same
from testnet12_mad2_payments import canonical, document, private_directory, require, sync_directory

d = audit.dispatch
HOLD = audit.HOLD


def evidence(raw, digest, scope, req, seal):
    """Use the controller-pinned private receipt, never a redacted public summary."""
    origin = req["point"]["block"]
    trail = checkpoint_trail(raw, digest, scope, origin, seal["hashes"], seal["mailboxSha256"])
    record = document(raw)
    live, review = record["result"], record["candidateReview"]
    flags = ("resendAuthorized", "signedPairReissued", "submissionConfirmed",
             "acceptanceConfirmed", "originalParentMatches")
    require(same(record["seal"], seal) and same(record["feesSompi"], req["fees"])
            and record["originalDaa"] == req["point"]["daa"]
            and record["deadlineExclusive"] == req["deadlineExclusive"]
            and review["point"]["block"] == trail["tip"] and review["point"]["daa"] == live["selectedDaa"]
            and req["point"]["daa"] <= live["selectedDaa"] <= live["virtualDaa"] < req["deadlineExclusive"]
            and review["verifiedOwnerConsents"] == 4 and all(review[k] is False for k in flags),
            "not an unsent first enrollment review")
    anchors = review["finality"]
    require(anchors["point"] == trail["tip"] and anchors["origin"] == origin
            and anchors["firstSelectedChild"] == trail["firstSelectedChild"]
            and anchors["originStable"] is True and anchors["firstChildStable"] is True
            and audit.digest64(anchors["parentFinalityPoint"])
            and anchors["parentFinalityPoint"] not in (origin, trail["tip"]),
            "original enrollment branch not settled")
    issuance = record.get("issuanceSha256")
    require(isinstance(issuance, str) and len(issuance) == 64 and bytes.fromhex(issuance).hex() == issuance
            and int(issuance, 16) and "withdrawalSha256" not in record, "missing original issuance review")
    return dict(version=1, issuanceSha256=issuance, stageId=req["stageId"], requestSha256=sha256(canonical(req)).hexdigest(),
                receiptSha256=digest, scopeSha256=scope, mailboxSha256=seal["mailboxSha256"],
                origin=origin, firstSelectedChild=trail["firstSelectedChild"], reviewedTip=trail["tip"],
                resendAuthorized=False, releaseFees=False)


def withdraw(stage, expected, req, raw, *, digest, scope, stop, execute=False):
    """Keep intent on every interruption. Never restore, retry or overwrite an archive."""
    unit = d.UNITS["IBM"]
    require(expected["unit"] == unit and type(execute) is bool, "wrong custody operation")
    with d.issuer_lock() as base:
        folder = d.PACKET.parent
        hold = base / HOLD
        require(not os.path.lexists(hold), "existing hold, reconcile offline")
        def check():
            require(same(cold.stopped(unit, cold.DB), stop), "different stopped producer")
            return audit.installed(stage, expected, req)
        seal = check()
        plan = evidence(raw, digest, scope, req, seal)
        plan["stopSha256"] = sha256(canonical(stop)).hexdigest()
        if not execute:
            return dict(plan, withdrawn=False)
        hold.mkdir(mode=0o700)
        sync_directory(base)
        private_directory(hold)
        d.exclusive(hold/"intent.json", plan)
        # The hold now exists. Recheck the original directly, with exactly our
        # own intent present, without treating a partial hold as an active inbox.
        require(set(hold.iterdir()) == {hold/"intent.json"} and same(d.read_record(hold/"intent.json"), plan)
                and same(cold.stopped(unit, cold.DB), stop)
                and same(seal, audit._mailbox(stage, expected, req, d.PACKET)), "changed mailbox before withdrawal")
        # Move the entire inbox so even an unexpected late pointer remains
        # with the packet. Keep the original name inside the private hold.
        saved = hold / folder.name
        require(not os.path.lexists(saved), "archive collision")
        os.rename(folder, saved)
        sync_directory(hold)
        sync_directory(base)
        private_directory(saved)
        packet = saved / d.PACKET.name
        require(not os.path.lexists(folder) and set(saved.iterdir()) == {packet}
                and sha256(audit.mailbox_bytes(packet)).hexdigest() == seal["mailboxSha256"]
                and same(cold.stopped(unit, cold.DB), stop), "uncertain withdrawal, inspect original")
        result = dict(plan, withdrawn=True)
        d.exclusive(hold/"withdrawn.json", result)
        return result
