"""Read the registered envelope without changing the operator's original fee packet."""
from hashlib import blake2b, sha256

import testnet12_enrollment_delivery as delivery
from testnet12_mad2_handoff import same
from testnet12_mad2_payments import canonical, require

h = delivery.h
d = h.d


def predecessor(original, request, intent, receipt, pin, *, issuer, marker, child, signed_hashes):
    """Bind original transactions to an independently observed registration child.

    A local submission journal alone cannot establish selected-chain acceptance.
    The caller must supply the child and signed hashes from the four-node review.
    """
    expected, wire = delivery._project(request, original, marker, {d.UNITS["IBM"]: issuer})
    require(same(expected, intent) and intent["resendAuthorized"] is False
            and issuer["unit"] == d.UNITS["IBM"]
            and request["issuanceSha256"] and request["withdrawalSha256"],
            "unverified recovery predecessor")
    record = delivery.native(intent, receipt, pin)
    terms = record["enrollment"]
    require(record["child"] == child and terms["transactionHashes"] == signed_hashes
            and len(set(signed_hashes)) == 2 and terms["marker"] == marker
            and record["importEpoch"] == issuer["service"]["importEpoch"]
            and blake2b(wire).hexdigest() == record["packetBlake2b"]
            and sha256(canonical(original["transactions"])).hexdigest() == intent["projection"]["signedPairSha256"],
            "different selected registration")
    return d.document(wire), record


def controller(db, live, point, enrollment):
    """Under the controller fee lock, read the exact submitted bytes and both journals."""
    pair = live["history"]["pair"]
    proof = pair["submission"]
    issuer = point["services"][d.UNITS["IBM"]]
    require(live["matchingPeers"] == live["matchedServices"] == 4
            and live["history"]["phase"] == "registered"
            and pair["matchedSeats"] == 4 and pair["ownerSignaturesIndependentlyVerified"] is True
            and pair["enrollmentId"] == enrollment["transactionId"]
            and pair["consentId"] == enrollment["committeeConsent"]["transactionId"]
            and proof["feeInputsAbsent"] is True and proof["resendAuthorized"] is False
            and proof["virtualDaa"] == point["virtual"]
            and live["history"]["registrationBlock"] == point["registration"],
            "missing four-service acceptance")

    def path(name):
        return db.with_name(db.name+"."+name)

    request = d.read_record(path(h.JOURNAL))
    intent = d.read_record(path(delivery.INTENT))
    receipt = h.audit.mailbox_bytes(path("first-native.json"))
    original = d.check_funded_enrollment(enrollment)
    require(request["requestSha256"] == h.digest(d.read_record(path("first-dispatch.json")))
            and request["originalParent"] == original["pinned_block"]
            and request["deadlineExclusive"] == live["history"]["serviceEnd"]
            and request["stageId"] == live["history"]["stageId"],
            "different enrollment contract")
    return predecessor(original, request, intent, receipt, proof["intentSha256"], issuer=issuer,
                       marker=enrollment["rosterMarker"], child=point["registration"],
                       signed_hashes=pair["transactionHashes"])


def issuer_envelope(base, child):
    """Check the fee and native records on IBM without changing the original parent seal."""
    from pathlib import Path
    import os
    if not any(os.path.lexists(base/name) for name in (h.JOURNAL, delivery.INTENT, h.audit.HOLD)):
        return None
    require(Path(base) == d.PACKET.parent.parent, "wrong issuer base")
    request = d.read_record(base/h.JOURNAL)
    intent = d.read_record(base/delivery.INTENT)
    dispatch = d.read_record(base/d.DISPATCH)
    req = dispatch["request"]
    held = d.read_record(base/h.audit.HOLD/"withdrawn.json")
    original = d.read_record(base/"first-signed-pair.json")["envelope"]
    require(request["withdrawalSha256"] == h.digest(held) and held["withdrawn"] is True
            and request["requestSha256"] == held["requestSha256"] == h.digest(req)
            and request["stageId"] == req["stageId"] and request["deadlineExclusive"] == req["deadlineExclusive"]
            and request["mailboxSha256"] == held["mailboxSha256"]
            and h.audit.mailbox_bytes(base/h.audit.HOLD/d.PACKET.parent.name/d.PACKET.name) == canonical(original)
            and blake2b(canonical(original)).hexdigest() == req["packetBlake2b"]
            and request["originalParent"] == req["point"]["block"]
            and intent["candidateSha256"] == h.digest(request)
            and same(h.projection(request, original), intent["projection"]), "changed recovery journals")
    envelope = dict(original, pinned_block=request["point"]["block"], source_parent=request["point"]["parent"])
    raw = h.audit.mailbox_bytes(d.PACKET.parent/d.SUBMIT)
    record = delivery.native(intent, raw, sha256(raw).hexdigest())
    term = record["enrollment"]
    txs = envelope["transactions"]
    require(record["child"] == child and term["stageId"] == req["stageId"]
            and term["deadlineExclusive"] == req["deadlineExclusive"]
            and term["marker"] == d.roster(d.MANIFEST.read_bytes())[0]["rosterMarker"]
            and term["parent"] == envelope["pinned_block"] and term["reviewedParent"] == envelope["source_parent"]
            and record["packetBlake2b"] == blake2b(canonical(envelope)).hexdigest()
            and term["transactionIds"] == req["transactionIds"] == [d.transaction_hash(t, identifier=True) for t in txs]
            and term["transactionHashes"] == dispatch["transactionHashes"] == [d.transaction_hash(t) for t in txs]
            and same(term["feeInputs"], [t["inputs"][0]["previousOutpoint"] for t in txs]),
            "changed first registration")
    return envelope, raw
