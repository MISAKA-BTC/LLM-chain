"""Single-writer transport boundary for the initial SmolLM2 committee.

The controller passes canonical bytes to an authenticated IBM transport, which
runs issue with local, independently pinned args. Neither endpoint publishes.
A lost response leaves both native journals in place for explicit reconciliation.
"""
from hashlib import sha256
import os
from pathlib import Path

from review_smol_committee_terms import consent_messages, read_manifest
import smol_admission_carriers as carriers
from smol_admission_carriers import BINDING_INPUT, ENROLLMENT_INPUT
from smol_fee_budget import LIMITS, check_funded_enrollment, check_unreserved, fee_writer, lookup
from testnet12_mad2_consent import read_owners
from testnet12_mad2_owners import SERVICE_SEATS, signing_point, verify_replies, same
from testnet12_mad2_payments import PAYER, canonical, document, gate, private_directory, require, retained

BINDING = ("40e281ad23294e3a1600914cd9e3936aada08dc0e16421e1cb0b3c5f7439c7d7"
           "fff2db953e69966bcff1a8d34ff250faf3efb4c08e685d14d0c29c900dde881d")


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


def reserve(db, stage, replies, *, peer, observe, invoke, collect=None, before_intent=None):
    """Hold the original fee writer through review, authenticated RPC and reservation."""
    require((replies is not None and collect is None) or (replies is None and callable(collect)),
            "supply either existing replies or a fresh collection")
    return _reserve(db, stage, replies, peer=peer, observe=observe, invoke=invoke, fetch=None, collect=collect,
                    before_intent=before_intent)


def recover(db, stage, *, peer, observe, fetch):
    """Reconcile a lost issuance reply with dispatch.read_signed, never with the signer."""
    require(callable(fetch), "missing read-only issuer transport")
    return _reserve(db, stage, None, peer=peer, observe=observe, invoke=None, fetch=fetch)


def _reserve(db, stage, replies, *, peer, observe, invoke, fetch, collect=None, before_intent=None):
    db = Path(db).resolve(strict=True)
    private_directory(db.parent)
    source = ENROLLMENT_INPUT
    support = carriers.CONSENT_FEE_INPUT
    with fee_writer(db, preparing=True) as write:
        require(lookup(db, "binding") == dict(txid=BINDING, outpoint=BINDING_INPUT, fee=LIMITS["binding"]),
                "missing original binding reservation")
        check_unreserved(db, ["enrollment"], [source, support])
        require(not any(os.path.lexists(db.with_name(db.name+suffix)) for suffix in
                        (".first-dispatch.json", ".first-native.json")), "first dispatch already attempted")
        live = observe()
        point = signing_point(stage, live)
        cp = live["before"]["checkpoint"]
        raw = SERVICE_SEATS.read_bytes()
        cut = stage["activation_daa"]
        manifest = read_manifest(cut, raw)
        require(stage["admission_plan"] == manifest["planId"], "wrong roster")
        _, keys, _ = read_owners(peer, cp, manifest)
        # A partial consent or lost reply may already have consumed the original
        # signing opportunity. Supplying saved owner replies cannot change its point.
        path = db.with_name(f"{db.name}.first-issue-{point['tip']}-{point['virtual']}.json")
        if fetch is None:
            prior = [p for p in db.parent.iterdir() if p.name.startswith(db.name + ".first-issue-")]
            # Only retained() can validate an exact, same-point request. Fresh
            # collection must stop before contacting any owners.
            require(not prior or (collect is None and prior == [path]),
                    "original request exists, reconcile before signing")
        if collect is not None:
            replies = collect(keys)
        if fetch is not None:
            from testnet12_mad2_model_fees import read_record
            from testnet12_mad2_issuer import UNITS
            from testnet12_mad2_fee_probe import MATURITY_DAA, check_inputs
            from testnet12_mad2_ballots import roster
            from testnet12_selected_carrier import transaction_hash
            saved = read_record(path)
            replies = saved["request"]["owners"]
        consent = verify_replies(keys, consent_messages(cut, raw), manifest, replies)
        request = canonical(dict(stage=stage, owners=replies, tip=point["tip"], parent=cp["parent"],
                                 commitment=cp["palwCommitment"], virtual=point["virtual"]))
        require(same(point, signing_point(stage, observe())), "changed before issuer request")
        intent = dict(request=document(request), pointSha256=sha256(canonical(point)).hexdigest())
        if fetch is None:
            if before_intent is not None:
                before_intent()
            retained(path, canonical(intent))
            result = document(invoke(request))
        else:
            require(same(saved, intent), "different original issuance or service generation")
            expected = point["services"][UNITS["IBM"]]
            require(peer.call("getInfo")["p2pId"] == expected["service"]["peer"], "different recovery issuer")
            check_inputs(peer, cp, point["virtual"], MATURITY_DAA)
            query = canonical(dict(stage=stage, point=cp, virtual=point["virtual"]))
            recovery = document(fetch("IBM", expected, query))
            require(set(recovery) == {"packet", "transactionHashes"}, "invalid recovery reply")
            result = recovery["packet"]
            require(same(read_record(path), intent), "changed issuance intent")
        envelope = check_funded_enrollment(result)
        primary, companion = envelope["transactions"]
        txid, receipt = result["transactionId"], result["committeeConsent"]
        require(gate.digest64(txid) and gate.digest64(receipt["transactionId"])
                and envelope["genesis"] == stage["genesis"] and envelope["source_parent"] == cp["parent"]
                and envelope["pinned_block"] == point["tip"] and primary["payload"] == manifest["mad2EnrollmentPayloadHex"]
                and companion["payload"] == consent.hex() and primary["inputs"][0]["signatureScript"]
                and companion["inputs"][0]["signatureScript"], "wrong first enrollment pair")
        if fetch is not None:
            authority, _, _ = roster(raw)
            require(same({k: result[k] for k in authority}, authority)
                    and same(primary, result["transaction"])
                    and [transaction_hash(tx) for tx in (primary, companion)] == recovery["transactionHashes"]
                    and [transaction_hash(tx, identifier=True) for tx in (primary, companion)]
                    == [txid, receipt["transactionId"]], "different recovered first identity")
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
