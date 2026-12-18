"""Single-writer transport boundary for the initial SmolLM2 committee.

The controller passes canonical bytes to an authenticated IBM transport, which
runs issue with local, independently pinned args. Neither endpoint publishes.
A lost response leaves both native journals in place for explicit reconciliation.
"""
from review_smol_committee_terms import consent_messages, read_manifest
import smol_admission_carriers as carriers
from smol_fee_budget import LIMITS, check_funded_enrollment, check_unreserved, fee_writer, lookup
from testnet12_mad2_consent import read_owners
from testnet12_mad2_owners import SERVICE_SEATS, signing_point, verify_replies, same
from testnet12_mad2_payments import PAYER, canonical, document, gate, require

BINDING = ("40e281ad23294e3a1600914cd9e3936aada08dc0e16421e1cb0b3c5f7439c7d7"
           "fff2db953e69966bcff1a8d34ff250faf3efb4c08e685d14d0c29c900dde881d")
BINDING_INPUT, ENROLLMENT_INPUT = sorted(carriers.ROOTS, key=carriers.ROOTS.get)


def issue(args, rpc, raw):
    """Issuer only. No fee DB, arbitrary payment instructions or change ancestry."""
    req = document(raw)
    require(set(req) == {"stage", "owners", "parent", "commitment", "tip", "virtual"}
            and args.stage == "enrollment" and args.db is None and not args.bond_consent_transaction
            and args.mad2_release and args.override_params_file and args.cli
            and gate.uint(req["virtual"]) and all(gate.digest64(req[k]) for k in ("tip", "parent", "commitment"))
            and args.parent == req["parent"] and args.header == req["commitment"], "wrong issuer request")
    txid, index = ENROLLMENT_INPUT.split(":")
    grant = dict(point=dict(transactionId=txid, index=int(index)), payer_seed=PAYER, fee_cap=LIMITS["enrollment"])
    # Only the remaining, independently approved original input. authorized_value
    # checks it directly against ROOTS and never consults a second database.
    replies = []

    def retain(entries, *, signed_transactions, packet):
        require(len(entries) == 1 and entries[0][0] == "enrollment" and entries[0][2] == ENROLLMENT_INPUT
                and signed_transactions == {packet["transactionId"]: packet["transaction"]}, "wrong issuer payment")
        replies.append(canonical(packet))

    carriers.prepare_unreserved(args, rpc, grant, {}, ["enrollment"], [grant], retain, first_request=req)
    reply, = replies
    return reply


def reserve(db, stage, replies, *, peer, observe, invoke):
    """Hold the original fee writer through review, authenticated RPC and reservation."""
    source = ENROLLMENT_INPUT
    support = carriers.CONSENT_FEE_INPUT
    with fee_writer(db, preparing=True) as write:
        require(lookup(db, "binding") == dict(txid=BINDING, outpoint=BINDING_INPUT, fee=LIMITS["binding"]),
                "missing original binding reservation")
        check_unreserved(db, ["enrollment"], [source, support])
        live = observe()
        point = signing_point(stage, live)
        cp = live["before"]["checkpoint"]
        raw = SERVICE_SEATS.read_bytes()
        cut = stage["activation_daa"]
        manifest = read_manifest(cut, raw)
        require(stage["admission_plan"] == manifest["planId"], "wrong roster")
        _, keys, _ = read_owners(peer, cp, manifest)
        consent = verify_replies(keys, consent_messages(cut, raw), manifest, replies)
        request = canonical(dict(stage=stage, owners=replies, tip=point["tip"], parent=cp["parent"],
                                 commitment=cp["palwCommitment"], virtual=point["virtual"]))
        require(same(point, signing_point(stage, observe())), "changed before issuer request")
        result = document(invoke(request))
        envelope = check_funded_enrollment(result)
        primary, companion = envelope["transactions"]
        txid, receipt = result["transactionId"], result["committeeConsent"]
        require(gate.digest64(txid) and gate.digest64(receipt["transactionId"])
                and envelope["genesis"] == stage["genesis"] and envelope["source_parent"] == cp["parent"]
                and envelope["pinned_block"] == point["tip"] and primary["payload"] == manifest["mad2EnrollmentPayloadHex"]
                and companion["payload"] == consent.hex() and primary["inputs"][0]["signatureScript"]
                and companion["inputs"][0]["signatureScript"], "wrong first enrollment pair")
        primary_input, change = carriers.payment(primary)
        consent_input, consent_change = carriers.payment(companion)
        fee = carriers.ROOTS[source] - change
        require(primary_input == source and 0 < fee <= LIMITS["enrollment"]
                and consent_input == support and receipt["inputSompi"] == carriers.CONSENT_INPUT_SOMPI
                and 0 < carriers.CONSENT_INPUT_SOMPI - consent_change <= carriers.CONSENT_FEE_CAP,
                "wrong first enrollment funding")
        require(same(point, signing_point(stage, observe())), "changed during issuer request; preserve journals")
        write([("enrollment", txid, source, fee)], signed_transactions={txid: primary}, packet=result)
        return result
