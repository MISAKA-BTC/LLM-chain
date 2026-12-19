"""Reconcile a lost model dispatch reply. No reissue, submit, or acceptance inference."""
import fcntl
from hashlib import blake2b
import os
import stat
from pathlib import Path

import testnet12_mad2_model_dispatch as d
from testnet12_mad2_model_dispatch import canonical, document, first, gate, m, private_directory, require, same


def evidence(request, saved, child):
    req = request["payment"]
    stage = req["stage"]
    packet = d.render_heartbeat(stage, saved)
    require(request["tip"] == req["tip"] == packet["templateParent"]
            and req["parent"] == packet["selectedParent"] and req["deadline"] == packet["deadlineExclusive"]
            and request["packetSha256"] == d.digest(packet), "different model packet")
    require(child is None or (gate.digest64(child) and int(child, 16) and child not in
            (req["tip"], req["parent"], request["acceptedChild"])), "invalid recorded child")
    if stage == "proposal":
        ids, txs = packet["transactionIds"], packet["transactions"]
        require(len(ids) == 2 and ids[0] != ids[1], "missing disclosure")
    else:
        ids, txs = [packet["transactionId"]], [packet["transaction"]]
    require(ids == [m.transaction_hash(tx, identifier=True) for tx in txs], "wrong transaction IDs")
    return dict(d.receipt(request), dispatchSha256=d.digest(request), verifiedSha256=d.digest(saved),
                parent=req["tip"], recordedChild=child, transactionIds=ids,
                transactionHashes=[m.transaction_hash(tx) for tx in txs])


def read_install(host, pins, expected, raw):
    """IBM only. The miner can replace the pointer independently of the issuer lock."""
    request = document(raw)
    stage = request["payment"]["stage"]
    unit = first.UNITS["IBM"]
    require(host == "IBM" and expected["unit"] == unit and expected["sourceCommit"] == first.bundle.SOURCE
            and raw == canonical(request) and request["serviceSha256"] == d.digest(expected)
            and stage in ("proposal", "vote"), "wrong receipt service or stage")

    def snapshot():
        root = base/("first-model-"+stage)
        private_directory(root)
        require(same(m.read_record(root/"dispatch.json"), request), "different IBM model dispatch")
        parent, previous_child, old = d.previous_input(base, request, expected["service"]["importEpoch"])
        require(same(m.read_record(root/"previous.json"), old), "different archived predecessor")
        saved = m.read_record(root/"verified.json")
        pointer = d.pointer_for(d.render_heartbeat(stage, saved))
        if pointer == (parent, previous_child):
            child = None
        else:
            require(pointer[0] == request["tip"], "unrelated heartbeat pointer")
            child = pointer[1]
        return canonical(evidence(request, saved, child))

    def verify():
        current = first.bundle.inspect(unit, pins["prior"], pins["release"], pins["preview"], pins["launcher"])
        require(same(current, expected), "changed IBM service")

    with first.issuer_lock() as base:
        require(base == m.BASE, "different issuer directory")
        verify()
        result = snapshot()
        verify()
        require(snapshot() == result, "changed model receipt")
        return result


def inspect_dispatch(db, stage, expected, *, invoke):
    """Use the original service pins and Transport.invoke. A later tip is never a new signing point."""
    db = Path(db).resolve(strict=True)
    private_directory(db.parent)
    require(stage in ("proposal", "vote") and expected["unit"] == first.UNITS["IBM"]
            and expected["sourceCommit"] == first.bundle.SOURCE, "wrong model receipt")
    lock = db.with_name(db.name+".prepare.lock")
    with os.fdopen(os.open(lock, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        meta = os.fstat(stream.fileno())
        require(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid() and meta.st_nlink == 1
                and not meta.st_mode & 0o077, "unsafe model receipt lock")
        fcntl.flock(stream, fcntl.LOCK_SH | fcntl.LOCK_NB)

        path = d.record(db, stage)
        request = m.read_record(path)
        req = request["payment"]
        prior, accepted = d.previous(stage, req)
        require(req["stage"] == stage and request["serviceSha256"] == d.digest(expected)
                and accepted == request["acceptedChild"] and request["previousSha256"] == d.digest(d.predecessor_packet(db, prior)),
                "different controller dispatch")
        original = d.predecessor_packet(db, "enrollment")
        native = d.load_intent(db.with_name(db.name+".first-native.json"), request["intentSha256"],
                               blake2b(canonical(original)).hexdigest(), expected["service"]["importEpoch"])
        require(native["child"] == req["registration"] and native["enrollment"]["transactionIds"]
                == [req["enrollmentId"], req["consentId"]], "different first registration")
        saved = d.lookup_packet(db, stage)
        report = evidence(request, saved, None)
        for label, txid, digest in zip(("proposal", "disclosure") if stage == "proposal" else ("vote",),
                                      report["transactionIds"], report["transactionHashes"], strict=True):
            entry = d.lookup(db, label, include_transaction=True)
            require(entry["txid"] == txid and m.transaction_hash(entry["transaction"]) == digest,
                    "different signed reservation")
        result = document(invoke("IBM", expected, "model-receipt", canonical(request)))
        require(same(result, evidence(request, saved, result["recordedChild"])) and same(m.read_record(path), request),
                "inconsistent model receipt")
        return result
