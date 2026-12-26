"""Read-only controller for reconciling the original T12 enrollment.

Supply the independently verified launch records, SSH sessions, source pins
and prior DAG inventory. Never uses a signer, installer or submission endpoint.
"""
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from hashlib import sha256
from io import BytesIO
import os
from pathlib import Path
import sqlite3
import subprocess
import zipfile

import testnet12_enrollment_audit as audit
import testnet12_mad2_dispatch as d
from testnet12_mad2_issuer import HOSTS, UNITS
from testnet12_mad2_payments import canonical, document, require
from testnet12_mad2_handoff import same
import testnet12_mad2_transport as transport

ENTRY = b"""import sys
from testnet12_enrollment_audit import check_peer
from testnet12_mad2_payments import canonical, document
data = document(sys.stdin.buffer.read())
print(canonical(check_peer(*data['policy'], before=bytes.fromhex(data['before']), prefix=data['prefix'], review_candidate=%s, custody=data['custody'])).decode())
"""


def reservation(db, stage, expected, checkpoint, packet):
    """Check all controller rows under the original fee lock, including the separate consent reservation."""
    req = d.read_record(db.with_name(db.name + ".first-dispatch.json"))
    require(not os.path.lexists(db.with_name(db.name + ".first-native.json")), "native record requires reconciliation")
    envelope = d.check_funded_enrollment(packet)
    txs = envelope["transactions"]
    ids = [d.transaction_hash(tx, identifier=True) for tx in txs]
    hashes = [d.transaction_hash(tx) for tx in txs]
    support = packet["committeeConsent"]
    require(same(req, d.packet_request(stage, checkpoint, req["virtual"], expected, envelope, ids))
            and ids == [packet["transactionId"], support["transactionId"]]
            and support["feeSompi"] == req["fees"][1] and support["inputSompi"] == d.c.CONSENT_INPUT_SOMPI,
            "different original pair")
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
        conn.execute("BEGIN")
        require(conn.execute("SELECT stage, txid, outpoint, fee FROM reservations ORDER BY stage").fetchall() == [
                    ("binding", d.BINDING, d.BINDING_INPUT, d.LIMITS["binding"]),
                    ("enrollment", ids[0], d.ENROLLMENT_INPUT, req["fees"][0])], "different fee reservations")
        require(conn.execute("SELECT stage, txid, outpoint FROM committee_companion").fetchall() == [
                    ("enrollment", ids[1], d.c.CONSENT_FEE_INPUT)], "different companion reservation")
        require(conn.execute("SELECT transaction_json FROM signed_carriers WHERE txid=?", (ids[0],)).fetchall()
                == [(canonical(txs[0]).decode(),)], "different signed transaction")
        require(conn.execute("SELECT stage, packet_json FROM admission_packets").fetchall()
                == [("enrollment", canonical(packet).decode())], "different signed packet")
    return req, hashes, sha256(canonical(envelope)).hexdigest()


def reconstruct_issuance(stage, launch_observation, checkpoint, req, parents):
    """Rebuild the lost in-memory point from the original startup and four selected parent reads.

    Only issuance() can match it against the retained digest. It is not a live service observation.
    """
    from testnet12_mad2_owners import signing_point
    original = signing_point(stage, launch_observation)
    require(set(parents) == set(HOSTS) and all(same(row, parents["IBM"]) for row in parents.values()),
            "inconsistent original parent")
    parent = parents["IBM"]
    require(parent["block"] == checkpoint["parent"] and parent["daa"] == checkpoint["parentDaa"]
            and parent["blue"] < checkpoint["blue"] and original["stage"] == req["stageId"]
            and all(same(checkpoint[k], v) for k, v in req["point"].items())
            and checkpoint["daa"] <= req["virtual"] < req["deadlineExclusive"], "wrong issuance checkpoint")
    return dict(original, tip=checkpoint["block"], checkpoint=checkpoint, virtual=req["virtual"], parent=parent)


def issuance(db, stage, services, checkpoint, packet, req, point):
    """Match the one retained owner request to the exact companion checked by review.verify_owners."""
    from review_smol_committee_terms import consent_messages
    from testnet12_mad2_consent import outpoint

    tip, clock = req["point"]["block"], req["virtual"]
    path = db.with_name(f"{db.name}.first-issue-{tip}-{clock}.json")
    require([p for p in db.parent.iterdir() if p.name.startswith(db.name+".first-issue-")] == [path],
            "missing or ambiguous first issuance")
    saved = d.read_record(path)
    require(same(point["services"], services) and same(point["checkpoint"], checkpoint)
            and point["stage"] == req["stageId"] and point["tip"] == tip and point["virtual"] == clock
            and point["parent"]["block"] == checkpoint["parent"]
            and point["parent"]["daa"] == checkpoint["parentDaa"]
            and saved["pointSha256"] == sha256(canonical(point)).hexdigest(), "different original signing point")
    raw = d.SERVICE_SEATS.read_bytes()
    manifest = document(raw)
    primary, companion = d.check_funded_enrollment(packet)["transactions"]
    require(primary["payload"] == manifest["mad2EnrollmentPayloadHex"]
            and manifest["planId"] == stage["admission_plan"], "different enrollment manifest")
    owners = saved["request"]["owners"]
    request = dict(stage=stage, owners=owners, tip=tip, virtual=clock, parent=checkpoint["parent"],
                   commitment=checkpoint["palwCommitment"])
    require(same(saved["request"], request) and isinstance(owners, list) and len(owners) == 4,
            "different first owner request")
    body = bytearray(b"MAD2BD01")
    for reply, msg, seat in zip(owners, consent_messages(stage["activation_daa"], raw),
                                manifest["serviceSeats"], strict=True):
        signature = reply["signatureHex"]
        require(same(reply, dict(slot=msg["slot"], message=msg["message"], signatureHex=signature))
                and type(signature) is str and len(signature) == 9254 and bytes.fromhex(signature).hex() == signature,
                "different original owner message")
        body.extend(outpoint(seat) + bytes.fromhex(seat["stopKeyHex"] + seat["resumeKeyHex"] + signature))
    require(body.hex() == companion["payload"], "different original owner signatures")
    return sha256(canonical(saved)).hexdigest()


def archive(operations, auditor, *, review_candidate=False):
    """Keep deployed operations dependencies separate from the newer reader."""
    files = transport.sources(operations, once=True)
    require(len(auditor) == 40 and all(c in "0123456789abcdef" for c in auditor), "invalid audit commit")
    name = "testnet12_enrollment_audit"
    path = Path(audit.__file__).resolve()
    source = subprocess.check_output(["git", "show", f"{auditor}:scripts/ops/{name}.py"], cwd=transport.ROOT)
    require(path == transport.ROOT / "scripts/ops" / (name + ".py") and source == path.read_bytes()
            and name not in files, "unpinned audit reader")
    require(type(review_candidate) is bool, "invalid candidate review mode")
    entry = ENTRY % (b"True" if review_candidate else b"False")
    if review_candidate:
        import testnet12_enrollment_review as review
        extra = "testnet12_enrollment_review"
        current = subprocess.check_output(["git", "show", f"{auditor}:scripts/ops/{extra}.py"], cwd=transport.ROOT)
        review_path = Path(review.__file__).resolve()
        require(review_path == path.with_name(extra + ".py") and current == review_path.read_bytes()
                and extra not in files, "unpinned candidate reader")
        files[extra] = current
    buf = BytesIO()
    with zipfile.ZipFile(buf, "w") as out:
        for key, data in sorted(dict(files, **{name: source, "__main__": entry}).items()):
            out.writestr(zipfile.ZipInfo(key + ".py"), data, compress_type=zipfile.ZIP_DEFLATED)
    return buf.getvalue()


def checkpoint_trail(raw, trusted_sha256, scope, origin, hashes, mailbox):
    """Accept only an independently pinned output from a prior full fleet read."""
    require(type(raw) is bytes and 0 < len(raw) <= 65536 and sha256(raw).hexdigest() == trusted_sha256,
            "wrong receipt digest")
    prior = document(raw)
    result = prior["result"]
    trail = result["trail"]
    merged = trail.get("mergedBlocks")
    seal = dict(hashes=hashes, mailboxSha256=mailbox, nativeIntentObserved=False,
                childPointerObserved=False, resendAuthorized=False)
    require(prior["scopeSha256"] == scope and prior["services"] == 4 and prior["resendAuthorized"] is False
            and set(prior["priorTipsByHost"]) == set(HOSTS) and same(prior["seal"], seal)
            and result["phase"] == "boundary_only" and result["ownerCount"] == 4
            and result["authorized"] == 0 and result["inputs"] == 2 and result.get("inputSha256") == audit.FEE_INPUTS
            and trail["resendAuthorized"] is False and trail["matchedTransactions"] == 0
            and trail["sideBodies"] == trail["priorJunctions"] == 0 and trail["bodyTips"] == 1
            and trail["origin"] == origin and trail["tip"] == result["tip"] != origin
            and audit.digest64(trail["tip"]) and trail["edges"] > 0 and trail["bodies"] > trail["edges"]
            and all(d.gate.uint(trail[k]) for k in ("edges", "bodies", "acceptedIdsChecked"))
            and audit.digest64(trail.get("firstSelectedChild")) and trail["firstSelectedChild"] != origin
            and (trail["firstSelectedChild"] == trail["tip"]) == (trail["edges"] == 1)
            and isinstance(merged, list) and all(map(audit.digest64, merged))
            and merged == sorted(set(merged)) and len(merged) == trail["bodies"] - trail["edges"] - 1
            and all(type(trail[k]) is str and len(trail[k]) == 64 and all(c in "0123456789abcdef" for c in trail[k])
                    for k in ("chainSha256", "tipCommitment")), "ineligible history checkpoint")
    return {k: trail[k] for k in ("origin", "tip", "tipCommitment", "chainSha256", "edges", "bodies", "acceptedIdsChecked", "mergedBlocks", "firstSelectedChild")}


# Untrusted diagnostics are hints only. Never copy remote text or signed
# inputs into the exception, or use a hint to accept a partial observation.
_FAILURE_HINTS = {
    b"ValueError: competing specialized transaction in heartbeat template": "occupied heartbeat",
    b"ValueError: enrollment candidate changed during review": "candidate changed",
    b"ValueError: changed parents or import during template read": "template changed",
    b"ValueError: changed audit tip": "tip changed",
    b"ValueError: changed audit frontier": "frontier changed",
    b"ValueError: unstable enrollment evidence": "enrollment observation changed",
    b"ValueError: changed history checkpoint": "history checkpoint changed",
    b"ValueError: unresolved side branch": "unresolved side branch",
    b"ValueError: body budget exceeded": "body limit reached",
    b"ValueError: conflicting fee input": "fee input conflict",
    b"ValueError: changed admission state": "admission state changed",
    b"ValueError: submission evidence present, inspect original": "submission record present",
}


def peer_response(host, result):
    if result.returncode:
        last = (result.stderr or b"")[-256:].rstrip(b"\r\n").rpartition(b"\n")[2]
        hint = "SSH failed" if result.returncode == 255 else _FAILURE_HINTS.get(last, "remote check failed")
        raise ValueError(f"{host} audit incomplete ({hint})")
    require(0 < len(result.stdout) <= 65536, f"{host} audit incomplete (response size)")
    return document(result.stdout)


def history_scope(stage, services, models, req, hashes, mailbox, before, operations, data):
    return sha256(canonical(["T12/enrollment/audit/v1", stage, services, models, req, hashes, mailbox,
                             sha256(before).hexdigest(), operations, sha256(data).hexdigest()])).hexdigest()


def restart_scope(services, custody, req, mailbox, prior, trusted, scope):
    """Permit a single transition from the independently pinned pre-stop receipt."""
    old, held = custody["issuer"], custody["withdrawal"]
    unit = UNITS["IBM"]
    current = services[unit]
    proc = current["service"]
    generation = proc["generationSha256"]
    require(old["unit"] == unit and old["service"]["generationSha256"] != generation
            and isinstance(generation, str) and len(generation) == 64 and bytes.fromhex(generation).hex() == generation
            and isinstance(proc["peer"], str) and proc["peer"]
            and len({services[u]["service"]["peer"] for u in UNITS.values()}) == 4
            and same(current, dict(old, service=dict(old["service"], generationSha256=generation, peer=proc["peer"]))),
            "unverified issuer restart")
    require(held["withdrawn"] is True and held["resendAuthorized"] is False and held["releaseFees"] is False
            and held["requestSha256"] == sha256(canonical(req)).hexdigest() and held["mailboxSha256"] == mailbox
            and held["scopeSha256"] == scope and prior is not None and sha256(prior).hexdigest() == trusted,
            "different custody receipt")
    after = sha256(canonical(["T12/enrollment/held/v1", scope, current, held])).hexdigest()
    record = document(prior)
    require(record.get("issuanceSha256") == held["issuanceSha256"], "different pre-stop owner request")
    if trusted == held["receiptSha256"]:
        require("withdrawalSha256" not in record, "expected pre-stop receipt")
        anchors = record["candidateReview"]["finality"]
        require(anchors["originStable"] is True and anchors["firstChildStable"] is True
                and anchors["origin"] == held["origin"] == req["point"]["block"]
                and anchors["firstSelectedChild"] == held["firstSelectedChild"] == record["result"]["trail"]["firstSelectedChild"]
                and anchors["point"] == held["reviewedTip"] == record["result"]["tip"],
                "different pre-stop anchors")
        return scope, after
    require(record.get("withdrawalSha256") == sha256(canonical(held)).hexdigest(), "different previous withdrawal")
    return after, after


def collect(db, stage, services, policies, models, checkpoint, packet, *, sessions, before, operations, auditor,
            prior_receipt=None, trusted_sha256=None, review_candidate=False, custody=None, from_history=False, issuance_point=None):
    """Run one read per authenticated host. Do not accept an incomplete or changing observation."""
    require(set(sessions) == set(HOSTS) and all(sessions.values()) and len({s[-1] for s in sessions.values()}) == 4,
            "need four independent SSH sessions")
    require(audit.prior_tips(before), "missing pre-issuance inventory")
    db = Path(db)
    require(db.is_file() and db.resolve(strict=True) == db and db.with_name(db.name + ".prepare.lock").is_file(),
            "missing controller database or preparation lock")
    d.private_directory(db.parent)
    data = archive(operations, auditor, review_candidate=review_candidate)
    command = transport.command(data)

    original = dict(services)
    if custody is not None:
        require(issuance_point is not None and review_candidate and set(custody) == {"issuer", "withdrawal"}, "missing withdrawal review")
        original[UNITS["IBM"]] = custody["issuer"]

    def read():
        return reservation(db, stage, original[UNITS["IBM"]], checkpoint, packet)

    def one(host):
        unit = UNITS[host]
        policy = [host, stage, req, hashes, services[unit], policies[unit], models]
        raw = data + canonical(dict(before=before.hex(), policy=policy, prefix=prefix, custody=custody if host == "IBM" else None))
        result = subprocess.run([*sessions[host], command], input=raw, capture_output=True, timeout=135)
        return peer_response(host, result)

    with d.fee_writer(db, preparing=True):
        req, hashes, mailbox = read()
        if issuance_point is not None:
            require(review_candidate, "owner signatures require native candidate review")
            intent = issuance(db, stage, original, checkpoint, packet, req, issuance_point)
        require((prior_receipt is None) == (trusted_sha256 is None), "incomplete receipt pin")
        def scope_of(bundle):
            return history_scope(stage, original, models, req, hashes, mailbox, before, operations, bundle)

        scope = previous = scope_of(data)
        # A busy specialized slot can outlast the time needed for hundreds of
        # historical RPCs. Rebuild the exact history-only bundle from the same
        # pinned sources. Only the current tip gets a fresh candidate review.
        require(type(from_history) is bool, "invalid history mode")
        if from_history:
            require(review_candidate and custody is None and prior_receipt is not None,
                    "expected unheld history before candidate review")
            previous = scope_of(archive(operations, auditor, review_candidate=False))
        if custody is not None:
            require(custody["withdrawal"]["issuanceSha256"] == intent, "changed retained owner intent")
            previous, scope = restart_scope(services, custody, req, mailbox, prior_receipt, trusted_sha256, scope)
        prefix = None if prior_receipt is None else checkpoint_trail(
            prior_receipt, trusted_sha256, previous, checkpoint["block"], hashes, mailbox)
        with ThreadPoolExecutor(4) as pool:
            rows = dict(zip(HOSTS, pool.map(one, HOSTS), strict=True))
        require(read() == (req, hashes, mailbox), "controller records changed during audit")
        if issuance_point is not None:
            require(intent == issuance(db, stage, original, checkpoint, packet, req, issuance_point),
                    "owner request changed during audit")
    verified = audit.reconcile(rows, hashes, mailbox, before=before)
    if review_candidate:
        import testnet12_enrollment_review as review
        verified["candidateReview"] = review.reconcile(rows, verified, stage, req, packet)
    if issuance_point is not None:
        verified["issuanceSha256"] = intent
    if custody is not None:
        anchors = verified["candidateReview"]["finality"]
        require(anchors["originStable"] is True and anchors["firstChildStable"] is True
                and anchors["firstSelectedChild"] == custody["withdrawal"]["firstSelectedChild"],
                "lost pre-stop finality")
        verified["withdrawalSha256"] = sha256(canonical(custody["withdrawal"])).hexdigest()
    trail = verified["result"]["trail"]
    require(trail["origin"] == checkpoint["block"] and trail["tip"] == verified["result"]["tip"],
            "wrong reconciliation range")
    require(trail["segmentStart"] == (checkpoint["block"] if prefix is None else prefix["tip"]),
            "wrong segment boundary")
    return dict(verified, scopeSha256=scope, priorReceiptSha256=trusted_sha256,
                operationsCommit=operations, auditorCommit=auditor, archiveSha256=sha256(data).hexdigest(),
                originalDaa=checkpoint["daa"], feesSompi=req["fees"], deadlineExclusive=req["deadlineExclusive"],
                services=len(rows), resendAuthorized=False)
