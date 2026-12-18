"""Advance IBM's single heartbeat input after the preceding T12 stage was accepted.

The controller pins the reserved bytes and the original first submission.
The issuer can only reopen completed payments. No retries or parent rewrites.
"""
from hashlib import blake2b, sha256
import os
from pathlib import Path
import stat
from tempfile import NamedTemporaryFile

from smol_fee_budget import fee_writer, heartbeat_packet, lookup, lookup_packet, render_heartbeat
import testnet12_mad2_dispatch as first
from testnet12_mad2_follow import load_intent
from testnet12_mad2_handoff import same
import testnet12_mad2_model_fees as m
from testnet12_mad2_payments import canonical, document, gate, private_directory, require, sync_directory


def digest(packet):
    return sha256(canonical(packet)).hexdigest()


def receipt(request):
    return dict(stage=request["payment"]["stage"], packetSha256=request["packetSha256"],
                inboxInstalled=True, submissionConfirmed=False, acceptanceConfirmed=False, resendAuthorized=False)


def previous(stage, req):
    if stage == "proposal":
        return "enrollment", req["registration"]
    require(stage == "vote", "unknown model transition")
    return "proposal", req["terms"]["anchor"]


def record(db, stage):
    return db.with_name(db.name + ".first-model-" + stage + ".dispatch.json")


def publish(args, stage, terms, binding_block, accepting_block, *, rpc, observe, invoke):
    """Pass running.collect with the recovered native first intent as observe."""
    db = Path(args.db).resolve(strict=True)
    private_directory(db.parent)
    require(stage in ("proposal", "vote"), "wrong model dispatch stage")
    with fee_writer(db, preparing=True):
        path = record(db, stage)
        require(not os.path.lexists(path), "model dispatch attempted; reconcile before any further action")
        req, expected, live, point, enrollment, fees, stages, amounts, coins = m.review(
            args, stage, terms, binding_block, accepting_block, rpc=rpc, observe=observe, reserved=True)
        pair = live["history"]["pair"]
        proof = pair["submission"]
        epoch = expected["service"]["importEpoch"]
        require(expected["sourceCommit"] == first.bundle.SOURCE and proof["feeInputsAbsent"] is True
                and proof["resendAuthorized"] is False and proof["virtualDaa"] == req["virtual"],
                "unresolved native registration")
        original = heartbeat_packet(db, "enrollment")
        native = load_intent(db.with_name(db.name+".first-native.json"), proof["intentSha256"],
                             blake2b(canonical(original)).hexdigest(), epoch)
        require(native["child"] == req["registration"] and native["enrollment"]["transactionIds"]
                == [req["enrollmentId"], req["consentId"]] and native["enrollment"]["transactionHashes"]
                == pair["transactionHashes"], "different registered issuer")
        saved = lookup_packet(db, stage)
        manifest = m.SERVICE_SEATS.read_bytes()
        entries, signed = m.verify_packet(req, saved, args.candidate, manifest, fees, stages)
        for label, txid, source, fee in entries:
            require(same(lookup(db, label, include_transaction=True),
                         dict(txid=txid, outpoint=source, fee=fee, transaction=signed[txid])),
                    "model payment differs from reservation")
        prior, child = previous(stage, req)
        old = heartbeat_packet(db, prior)
        if prior == "proposal":
            earlier = m.read_record(record(db, prior))
            require(earlier["packetSha256"] == digest(old) and earlier["intentSha256"] == native["sha256"]
                    and earlier["payment"]["registration"] == req["registration"], "different proposal dispatch")
        request = dict(tip=req["tip"], payment=req, serviceSha256=digest(expected), intentSha256=native["sha256"],
                       previousSha256=digest(old), acceptedChild=child, packetSha256=digest(heartbeat_packet(db, stage)))
        after = observe()
        require(same(point, m.registered_point(after, manifest, enrollment))
                and same(live["history"], after["history"]) and same(live["models"], after["models"])
                and same(coins, m.confirm(req, rpc, fees, amounts, 0)), "changed before model dispatch")
        first.exclusive(path, request)
        result = document(invoke("IBM", expected, "model-dispatch", canonical(request)))
        require(same(result, receipt(request)), "uncertain model dispatch; reconcile original")
        return result


def check_previous(base, request, epoch):
    """Match the immutable registration and the mutable 128-byte native parent/child pointer."""
    req = request["payment"]
    prior, child = previous(req["stage"], req)
    dispatch = m.read_record(base/first.DISPATCH)
    raw = first.read_native("IBM", canonical(dispatch["request"]))
    native = first.read_intent(raw, request["intentSha256"], dispatch["request"]["packetBlake2b"], epoch)
    require(native["child"] == req["registration"] and native["enrollment"]["transactionIds"]
            == [req["enrollmentId"], req["consentId"]] and child == request["acceptedChild"],
            "different native registration or selected child")
    if prior == "enrollment":
        old = m.read_record(base/"first-signed-pair.json")["envelope"]
        require(blake2b(canonical(old)).hexdigest() == native["packetBlake2b"], "wrong first packet")
        parent = old["pinned_block"]
    else:
        directory = base/"first-model-proposal"
        private_directory(directory)
        old = render_heartbeat(prior, m.read_record(directory/"verified.json"))
        issued = m.read_record(directory/"dispatch.json")
        require(issued["packetSha256"] == digest(old) and issued["intentSha256"] == native["sha256"]
                and issued["payment"]["registration"] == req["registration"], "wrong earlier proposal")
        parent = old["templateParent"]
    packet = first.PACKET
    pointer = packet.with_suffix(".submitted-child")
    require(set(packet.parent.iterdir()) == {packet, pointer, packet.parent/first.SUBMIT}
            and parent != req["tip"] and digest(old) == request["previousSha256"]
            and same(m.read_record(packet), old) and packet.read_bytes() == canonical(old), "different heartbeat input")
    with os.fdopen(os.open(pointer, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        meta = os.fstat(stream.fileno())
        require(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid() and meta.st_nlink == 1
                and not meta.st_mode & 0o022 and stream.read(129) == bytes.fromhex(parent+child),
                "unresolved previous heartbeat child")
    return parent


def _advance(root, request, raw, recheck):
    """Under issuer_lock. Preserve the previous input and pointer before advancing."""
    packet = first.PACKET
    require(0 < len(raw) <= 1 << 20 and sha256(raw).hexdigest() == request["packetSha256"], "model packet changed")
    with NamedTemporaryFile(dir=root, prefix=".next-") as pending:
        pending.write(raw)
        pending.flush()
        os.fsync(pending.fileno())
        recheck()
        first.exclusive(root/"dispatch.json", request)
        first.exclusive(root/"previous.json", m.read_record(packet))
        recheck()
        require(sha256(packet.read_bytes()).hexdigest() == request["previousSha256"], "previous packet changed")
        # Only the holder of the common issuer lock writes this private path.
        # An intervening writer after unlink cannot be overwritten by link.
        packet.unlink()
        os.link(pending.name, packet, follow_symlinks=False)
        sync_directory(packet.parent)
    sync_directory(root)
    return canonical(receipt(request))


def install(host, expected, args, rpc, request, directory, *, verify):
    """Called only by issuer.execute with its authenticated IBM service and live carriage."""
    req = request["payment"]
    stage = req["stage"]
    require(host == "IBM" and expected["unit"] == first.UNITS["IBM"] and expected["sourceCommit"] == first.bundle.SOURCE
            and set(request) == {"tip", "payment", "serviceSha256", "intentSha256", "previousSha256", "acceptedChild", "packetSha256"}
            and request["tip"] == req["tip"] and request["serviceSha256"] == digest(expected)
            and stage in ("proposal", "vote"), "wrong model endpoint or service")
    epoch = expected["service"]["importEpoch"]
    with first.issuer_lock() as base:
        root = base/("first-model-"+stage)
        require(base == m.BASE and not os.path.lexists(root/"dispatch.json"), "original model dispatch exists")
        private_directory(root)
        parent = check_previous(base, request, epoch)
        require(first.selected(rpc, request["acceptedChild"])["parent"] == parent, "wrong previous selected parent")
        result, recheck_inputs = m.issue(args, rpc, req, directory, reopen_only=True)
        raw = canonical(render_heartbeat(stage, result))

        def current():
            node = first.identity(rpc)
            cp = first.selected(rpc, req["tip"])
            require(node["peer"] == expected["service"]["peer"] and node["importEpoch"] == epoch
                    and all(node[k] == expected[k] for k in gate.IDENTITY)
                    and cp["parent"] == req["parent"] and cp["daa"] == req["daa"]
                    and cp["palwCommitment"] == req["header"], "changed model service or tip")
            return first.template(rpc, dict(cp, **{k: node[k] for k in gate.IDENTITY}), req["virtual"], epoch)

        candidate = current()

        def recheck():
            verify()
            recheck_inputs()
            require(check_previous(base, request, epoch) == parent and same(m.read_record(root/"verified.json"), result)
                    and same(candidate, current()), "changed before model installation")

        return _advance(root, request, raw, recheck)
