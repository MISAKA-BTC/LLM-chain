"""Advance IBM's single heartbeat input after the preceding T12 stage was accepted.

The controller pins the reserved bytes and the original first submission.
The issuer can only reopen completed payments. No retries or parent rewrites.
"""
from testnet12_signed_action import handoff
from copy import deepcopy
from hashlib import blake2b, sha256, sha3_512
import os
from pathlib import Path
import stat
from tempfile import NamedTemporaryFile

from smol_fee_budget import check_unreserved, fee_writer, heartbeat_packet, lookup, lookup_packet, render_heartbeat
import testnet12_mad2_dispatch as first
import testnet12_mad2_ballots as ballots
from testnet12_mad2_follow import load_intent, model_digest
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


def recovery(db):
    return any(os.path.lexists(db.with_name(db.name+"."+name))
               for name in ("first-held-candidate.json", "first-held-delivery.json"))


def routed(saved, request):
    """Only the unsigned miner routing fields may follow a newly reviewed descendant."""
    req = request["payment"]
    packet = render_heartbeat(req["stage"], saved)
    if "originalPacketSha256" in request:
        require(req["stage"] in ("proposal", "vote") and request["originalPacketSha256"] == digest(saved)
                and saved["templateParent"] != req["tip"] and saved["reviewDaa"] <= req["daa"]
                and request["tip"] == req["tip"] != req["parent"]
                and (packet["proposalId"] == req["terms"]["proposalId"] if req["stage"] == "proposal" else
                     saved["anchor"] == req["terms"]["anchor"] == request["acceptedChild"]
                     and saved["yes"] is req["terms"]["yes"]
                     and saved["commitment"] == req["terms"]["expectedCommitment"])
                and packet["deadlineExclusive"] == req["deadline"] > max(req["daa"]+1, req["virtual"]),
                "changed model recovery")
        packet = dict(packet, templateParent=req["tip"], selectedParent=req["parent"])
    return packet


def predecessor_packet(db, prior):
    if prior == "proposal":
        request = m.read_record(record(db, prior))
        packet = routed(lookup_packet(db, prior), request)
        require(digest(packet) == request["packetSha256"], "different prior proposal")
        return packet
    original = heartbeat_packet(db, prior)
    if prior != "enrollment" or not recovery(db):
        return original
    from testnet12_enrollment_predecessor import delivery, h
    req = m.read_record(db.with_name(db.name+"."+h.JOURNAL))
    intent = m.read_record(db.with_name(db.name+"."+delivery.INTENT))
    require(intent["candidateSha256"] == h.digest(req) and same(intent["projection"], h.projection(req, original)),
            "different registration route")
    return dict(original, pinned_block=req["point"]["block"], source_parent=req["point"]["parent"])


def registration(db, live, point, enrollment):
    expected = point["services"][first.UNITS["IBM"]]
    pair = live["history"]["pair"]
    proof = pair["submission"]
    epoch = expected["service"]["importEpoch"]
    require(expected["sourceCommit"] == first.bundle.SOURCE and proof["feeInputsAbsent"] is True
            and proof["resendAuthorized"] is False and proof["virtualDaa"] == point["virtual"],
            "unresolved native registration")
    if recovery(db):
        from testnet12_enrollment_predecessor import controller
        return controller(db, live, point, enrollment)[1]
    original = heartbeat_packet(db, "enrollment")
    native = load_intent(db.with_name(db.name+".first-native.json"), proof["intentSha256"],
                         blake2b(canonical(original)).hexdigest(), epoch)
    first.check_signed_pair(native, original, enrollment)
    require(native["child"] == point["registration"]
            and native["enrollment"]["transactionHashes"] == pair["transactionHashes"], "different registered issuer")
    return native


# Explicit operator option, never inferred from missing terms or a ballot request.
FIRST_PROPOSAL = object()


def first_terms(live, point, native, rpc):
    """Local ID policy for the first registered SmolLM2 proposal. No automatic ballot."""
    history = live["history"]
    end = history["serviceEnd"]
    authority = dict(point["authority"], block=point["registration"])
    now = max(point["virtual"], point["daa"]+1)
    require(native["child"] == point["registration"] and native["enrollment"]["marker"] == authority["rosterMarker"]
            and native["enrollment"]["deadlineExclusive"] == end == point["activation"] + ballots.SERVICE_DURATION
            and gate.uint(now) and now < end and m.model_window(point["activation"], end) == history["pair"]["releaseDaa"]
            and same(live["currentAuthority"], authority), "wrong initial proposal committee or term")
    status = live["models"][m.c.CLASS]
    tip, report = m.c.selected_admission(rpc)
    model = report["model"]
    require(tip == point["tip"] and same(report["authority"], authority) and report["selectedDaa"] == point["daa"]
            and report["nowDaa"] == now and report["commonAdmissionActive"] is True
            and status["modelViewSha256"] == model_digest(model) and model["model"] == m.c.CLASS
            and all(model[k] is False for k in ("authorized", "miningAuthorized", "stopped", "burnPaused"))
            and all(model[k] is None for k in ("latestProposal", "latestDecision", "pendingAdmissionOpening",
                                             "pendingAdmissionAuthority", "effectiveAdmissionYes")),
            "not a fresh first SmolLM2 proposal")
    # The native child and model definition are immutable. A different tip,
    # allocation epoch or process must not generate a second proposal ID.
    scope = dict(genesis=m.c.TESTNET12_GENESIS, registration=point["registration"], authority=authority,
                 stageId=native["enrollment"]["stageId"], candidate=m.c.CANDIDATE, model=m.c.CLASS,
                 binding=m.BINDING, generation=1, deadlineExclusive=end)
    proposal_id = sha3_512(b"MISAKA/testnet-12/SmolLM2-1.7B/first-proposal/v1" + canonical(scope)).hexdigest()
    return dict(proposalId=proposal_id, deadlineExclusive=end)


def prior_reply(request):
    return dict(priorSha256=digest(request), ready=True, submissionConfirmed=False, resendAuthorized=False)


def require_previous(db, native, point, stage, deadline, child, invoke):
    """Controller under the fee writer. A fresh read never authorizes a ballot or a payment."""
    expected = point["services"][first.UNITS["IBM"]]
    old = predecessor_packet(db, "enrollment" if stage == "proposal" else "proposal")
    enrollment, consent = native["enrollment"]["transactionIds"]
    req = dict(stage=stage, tip=point["tip"], registration=point["registration"], deadline=deadline,
               enrollmentId=enrollment, consentId=consent, acceptedChild=child,
               intentSha256=native["sha256"], previousSha256=digest(old), serviceSha256=digest(expected))
    result = document(invoke("IBM", expected, "model-prior", canonical(req)))
    require(same(result, prior_reply(req)), "different heartbeat predecessor receipt")
    return result["priorSha256"]


def advance(args, stage, binding_block, accepting_block, *, rpc, observe, invoke,
            proposal_terms=None, peers=None, slots=None, yes=None):
    """One operator-approved stage, never a vote inferred from proposing a model.

    Use running.collect with the recovered first submission for observe. Call
    separately for proposal and vote, supplying the exact seats and decision
    only after the proposal has been accepted. A response is a mailbox receipt.
    """
    proposal = stage == "proposal"
    require((proposal and (isinstance(proposal_terms, dict) or proposal_terms is FIRST_PROPOSAL) and peers is slots is yes is None)
            or (stage == "vote" and proposal_terms is None and type(yes) is bool
                and peers is not None and slots is not None), "ambiguous model authorization")
    require(gate.digest64(binding_block) and gate.digest64(accepting_block)
            and callable(invoke), "invalid binding or transport")
    db = Path(args.db).resolve(strict=True)
    private_directory(db.parent)
    with fee_writer(db, preparing=True) as write:
        require(not os.path.lexists(record(db, stage)), "model dispatch attempted; reconcile original")
        enrollment = lookup_packet(db, "enrollment")
        manifest = m.SERVICE_SEATS.read_bytes()
        initial = deepcopy(observe())
        point = m.registered_point(initial, manifest, enrollment)
        services = point["services"]
        expected = services[first.UNITS["IBM"]]
        nodes = {r["peer"]: r["importEpoch"] for r in initial["before"]["nodes"]}
        require(all(row["sourceCommit"] == first.bundle.SOURCE
                    and nodes[row["service"]["peer"]] == row["service"]["importEpoch"]
                    for row in services.values()) and rpc.call("getInfo")["p2pId"] == expected["service"]["peer"],
                "wrong integrated service for model operation")
        native = registration(db, initial, point, enrollment)
        cp = initial["before"]["checkpoint"]
        # A competing lane can strand a one-shot ballot or payment at this parent.
        sources = ([m.BINDING+":0", enrollment["transactionId"]+":0"] if proposal else
                   [heartbeat_packet(db, "proposal")["transactionIds"][0]+":0"])

        def candidate():
            return first.template(rpc, dict(cp, **{k: expected[k] for k in gate.IDENTITY}), point["virtual"],
                                  expected["service"]["importEpoch"], stage, sources)

        before = candidate()

        def fixed():
            live = observe()
            require(same(point, m.registered_point(live, manifest, enrollment))
                    and same(cp, live["before"]["checkpoint"]) and same(initial["history"], live["history"])
                    and same(initial["models"], live["models"]), "model point changed, preserve original records")
            return live

        if proposal:
            if proposal_terms is FIRST_PROPOSAL:
                terms = first_terms(initial, point, native, rpc)
            else:
                terms = deepcopy(proposal_terms)
        else:
            terms, vote_prior = collect_vote(args, db, native, point, cp, binding_block, accepting_block,
                                 rpc=rpc, observe=fixed, invoke=invoke, peers=tuple(peers), slots=tuple(slots), yes=yes)
            require(same(before, candidate()), "changed heartbeat template after ballot collection")

        def before_payment():
            if proposal:
                return require_previous(db, native, point, stage, terms["deadlineExclusive"], point["registration"], invoke)
            return vote_prior

        m.reserve_locked(args, stage, terms, binding_block, accepting_block,
                         before_payment=before_payment,
                         rpc=rpc, observe=fixed, invoke=invoke, write=write, reviewed_template=before)
    return publish(args, stage, terms, binding_block, accepting_block, rpc=rpc, observe=fixed, invoke=invoke)


def collect_vote(args, db, native, point, cp, binding_block, accepting_block, *, rpc, observe, invoke, peers, slots, yes):
    """Under the original fee writer. Pin the choice before the first signer is contacted."""
    proposal = predecessor_packet(db, "proposal")
    prior = m.read_record(record(db, "proposal"))
    require(prior["packetSha256"] == digest(proposal) and prior["intentSha256"] == native["sha256"]
            and prior["payment"]["stage"] == "proposal" and prior["payment"]["registration"] == point["registration"]
            and prior["payment"]["bindingBlock"] == binding_block
            and prior["payment"]["bindingAcceptance"] == accepting_block, "different original proposal dispatch")
    txid = proposal["transactionIds"][0]
    source = txid + ":0"
    check_unreserved(db, ["vote"], [source])
    binding = lookup(db, "binding")
    require(binding == dict(txid=m.BINDING, outpoint=m.BINDING_INPUT, fee=m.LIMITS["binding"]),
            "wrong original binding reservation")
    choice = db.with_name(db.name+".first-model-ballot.json")

    quorum = db.with_name(db.name+".first-model-quorum.json")
    require(not os.path.lexists(quorum) or os.path.lexists(choice), "missing original ballot intent")
    decision = {}
    vote_prior = None

    def authorize(review):
        nonlocal vote_prior
        require(review["proposalTransactionIds"] == proposal["transactionIds"]
                and review["commitment"] == proposal["commitment"] and review["generation"] == proposal["generation"]
                and review["deadlineExclusive"] == proposal["deadlineExclusive"]
                and gate.digest64(review["proposalAcceptingBlock"]), "different accepted proposal")
        m.c.binding_acceptance(rpc, binding_block, accepting_block, point["tip"], binding)
        history = {m.BINDING: binding_block, txid: review["proposalBlock"]}
        amount = m.c.authorized_value(source, rpc, history, db)
        req = dict(tip=point["tip"], parent=cp["parent"], header=cp["palwCommitment"],
                   parentDaa=cp["parentDaa"], virtual=point["virtual"])
        m.confirm(req, rpc, [m.grant(txid, "vote")], {source: amount}, 0)
        # Deliberately exclude the transient observing tip. The anchor,
        # original proposal, generation, deadline, seats and choice cannot move.
        decision.update(registration=point["registration"], intentSha256=native["sha256"],
                        proposalSha256=prior["packetSha256"], anchor=review["proposalBlock"],
                        generation=review["generation"], commitment=review["commitment"],
                        deadline=review["deadlineExclusive"], yes=yes, slots=list(slots))
        if os.path.lexists(choice):
            require(same(m.read_record(choice), decision), "changed MAD2 ballot intent")
        vote_prior = require_previous(db, native, point, "vote", decision["deadline"], decision["anchor"], invoke)
        m.retained(choice, canonical(decision))

    result = ballots.collect(args, peers, observe=observe, invoke=invoke, slots=slots, yes=yes, before_sign=authorize)
    assembly = result["assembly"]
    require(same(m.read_record(choice), decision), "ballot intent changed during voting")
    m.retained(quorum, canonical(assembly))
    require(vote_prior is not None, "missing ballot predecessor review")
    return assembly, vote_prior


def publish(args, stage, terms, binding_block, accepting_block, *, rpc, observe, invoke, original_sha256=None):
    """Pass running.collect with the recovered native first intent as observe."""
    db = Path(args.db).resolve(strict=True)
    private_directory(db.parent)
    require(stage in ("proposal", "vote"), "wrong model dispatch stage")
    with fee_writer(db, preparing=True):
        path = record(db, stage)
        require(not os.path.lexists(path), "model dispatch attempted; reconcile before any further action")
        req, expected, live, point, enrollment, fees, stages, amounts, coins = m.review(
            args, stage, terms, binding_block, accepting_block, rpc=rpc, observe=observe, reserved=True)
        native = registration(db, live, point, enrollment)
        payment, intent = m.payment_intent(db, req, fees, coins)
        m.check_payment(payment, intent)
        saved = lookup_packet(db, stage)
        manifest = m.SERVICE_SEATS.read_bytes()
        original = req
        if original_sha256 is not None:
            require(original_sha256 == digest(saved), "wrong model recovery packet")
            if stage == "proposal":
                require(same(terms, first_terms(live, point, native, rpc)), "wrong proposal recovery terms")
            else:
                proposal = predecessor_packet(db, "proposal")
                choice = dict(registration=point["registration"], intentSha256=native["sha256"],
                              proposalSha256=digest(proposal), anchor=terms["anchor"],
                              generation=proposal["generation"], commitment=proposal["commitment"],
                              deadline=proposal["deadlineExclusive"], yes=terms["yes"],
                              slots=[row["slot"] for row in terms["operation"]["votes"]])
                require(same(m.read_record(db.with_name(db.name+".first-model-ballot.json")), choice)
                        and same(m.read_record(db.with_name(db.name+".first-model-quorum.json")), terms),
                        "different retained vote")
            original = m.original_point(rpc, req, saved["templateParent"], saved["selectedParent"], saved["reviewDaa"])
        entries, signed = m.verify_packet(original, saved, args.candidate, manifest, fees, stages)
        for label, txid, source, fee in entries:
            require(same(lookup(db, label, include_transaction=True),
                         dict(txid=txid, outpoint=source, fee=fee, transaction=signed[txid])),
                    "model payment differs from reservation")
        prior, child = previous(stage, req)
        old = predecessor_packet(db, prior)
        if prior == "proposal":
            earlier = m.read_record(record(db, prior))
            require(earlier["packetSha256"] == digest(old) and earlier["intentSha256"] == native["sha256"]
                    and earlier["payment"]["registration"] == req["registration"], "different proposal dispatch")
        request = dict(tip=req["tip"], payment=req, serviceSha256=digest(expected), intentSha256=native["sha256"],
                       previousSha256=digest(old), acceptedChild=child, packetSha256=digest(heartbeat_packet(db, stage)))
        if original_sha256 is not None:
            request["originalPacketSha256"] = original_sha256
            request["packetSha256"] = digest(routed(saved, request))
        after = observe()
        require(same(point, m.registered_point(after, manifest, enrollment))
                and same(live["history"], after["history"]) and same(live["models"], after["models"])
                and same(coins, m.confirm(req, rpc, fees, amounts, 0)), "changed before model dispatch")
        m.check_payment(payment, intent)
        # Verify the exact signed mass before consuming the one-shot dispatch.
        # A later competing child is still possible; keep the original pins.
        m.model_template(rpc, req, expected, [entry[2] for entry in entries],
                         [signed[entry[1]] for entry in entries])
        return handoff(path, request, lambda: document(invoke("IBM", expected, "model-dispatch", canonical(request))),
                       receipt(request), "uncertain model dispatch; reconcile original")


def previous_input(base, request, epoch):
    """Recover the immutable predecessor independently of the current inbox."""
    req = request["payment"]
    prior, child = previous(req["stage"], req)
    dispatch = m.read_record(base/first.DISPATCH)
    from testnet12_enrollment_predecessor import issuer_envelope
    recovered = issuer_envelope(base, req["registration"])
    raw = recovered[1] if recovered else first.read_native("IBM", canonical(dispatch["request"]))
    packet_hash = blake2b(canonical(recovered[0])).hexdigest() if recovered else dispatch["request"]["packetBlake2b"]
    native = first.read_intent(raw, request["intentSha256"], packet_hash, epoch)
    require(native["child"] == req["registration"] and native["enrollment"]["transactionIds"]
            == [req["enrollmentId"], req["consentId"]] and child == request["acceptedChild"],
            "different native registration or selected child")
    if prior == "enrollment":
        old = recovered[0] if recovered else m.read_record(base/"first-signed-pair.json")["envelope"]
        require(blake2b(canonical(old)).hexdigest() == native["packetBlake2b"], "wrong first packet")
        parent = old["pinned_block"]
    else:
        directory = base/"first-model-proposal"
        private_directory(directory)
        issued = m.read_record(directory/"dispatch.json")
        old = routed(m.read_record(directory/"verified.json"), issued)
        require(issued["packetSha256"] == digest(old) and issued["intentSha256"] == native["sha256"]
                and issued["payment"]["registration"] == req["registration"], "wrong earlier proposal")
        parent = old["templateParent"]
    require(parent != req["tip"] and digest(old) == request["previousSha256"], "different heartbeat input")
    return parent, child, old


def pointer_for(expected):
    packet = first.PACKET
    pointer = packet.with_suffix(".submitted-child")
    files = {packet, pointer, packet.parent/first.SUBMIT}
    require(set(packet.parent.iterdir()) == files
            and same(m.read_record(packet), expected) and packet.read_bytes() == canonical(expected), "different heartbeat input")
    with os.fdopen(os.open(pointer, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        meta = os.fstat(stream.fileno())
        require(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid() and meta.st_nlink == 1
                and not meta.st_mode & 0o022 and meta.st_size == 128,
                "unresolved previous heartbeat child")
        data = stream.read(129)
        after = pointer.lstat()
        require(len(data) == after.st_size == 128 and os.path.samestat(meta, after)
                and meta.st_ctime_ns == after.st_ctime_ns and set(packet.parent.iterdir()) == files,
                "changed heartbeat pointer")
        return data[:64].hex(), data[64:].hex()


def check_previous(base, request, epoch):
    parent, child, old = previous_input(base, request, epoch)
    require(pointer_for(old) == (parent, child), "unresolved previous heartbeat child")
    return parent


def prior_check(expected, rpc, req):
    """IBM reads the installed predecessor under the same lock as installation."""
    stage = req["stage"]
    require(set(req) == {"stage", "tip", "registration", "deadline", "enrollmentId", "consentId",
                         "acceptedChild", "intentSha256", "previousSha256", "serviceSha256"}
            and stage in ("proposal", "vote") and req["serviceSha256"] == digest(expected)
            and all(gate.digest64(req[k]) for k in ("tip", "registration", "enrollmentId", "consentId", "acceptedChild"))
            and req["tip"] != req["acceptedChild"]
            and (req["registration"] == req["acceptedChild"]) == (stage == "proposal"),
            "invalid model predecessor review")
    m.model_window(expected["activationDaa"], req["deadline"])
    payment = dict(req, terms=dict(anchor=req["acceptedChild"]))
    request = dict(req, payment=payment)
    with first.issuer_lock() as base:
        require(base == m.BASE and not os.path.lexists(base/("first-model-"+stage)/"dispatch.json"),
                "previous model dispatch unresolved")
        parent = check_previous(base, request, expected["service"]["importEpoch"])
        require(first.selected(rpc, req["acceptedChild"])["parent"] == parent, "wrong previous selected parent")
    return canonical(prior_reply(req))


def verify_fee_predecessor(expected, req, rpc, prior_sha256):
    """Run immediately before a fresh payer signature, including standalone model fee requests."""
    stage = req["stage"]
    child = previous(stage, req)[1]
    with first.issuer_lock() as base:
        require(base == m.BASE and not os.path.lexists(base/("first-model-"+stage)/"dispatch.json"),
                "previous model dispatch unresolved")
        old = (m.read_record(base/"first-signed-pair.json")["envelope"] if stage == "proposal" else
               routed(m.read_record(base/"first-model-proposal"/"verified.json"), m.read_record(base/"first-model-proposal"/"dispatch.json")))
        dispatch = m.read_record(base/first.DISPATCH)
        from testnet12_enrollment_predecessor import issuer_envelope
        recovered = issuer_envelope(base, req["registration"])
        if recovered and stage == "proposal":
            old = recovered[0]
        intent = recovered[1] if recovered else first.read_native("IBM", canonical(dispatch["request"]))
        prior = {k: req[k] for k in ("stage", "tip", "registration", "deadline", "enrollmentId", "consentId")}
        prior.update(acceptedChild=child, previousSha256=digest(old), intentSha256=sha256(intent).hexdigest(),
                     serviceSha256=digest(expected))
        if prior_sha256 is not None:
            require(digest(prior) == prior_sha256, "changed model predecessor before payment")
        request = dict(prior, payment=req)
        parent = check_previous(base, request, expected["service"]["importEpoch"])
        require(first.selected(rpc, child)["parent"] == parent, "wrong previous selected parent")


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
            and set(request) - {"originalPacketSha256"} == {"tip", "payment", "serviceSha256", "intentSha256", "previousSha256", "acceptedChild", "packetSha256"}
            and request["tip"] == req["tip"] and request["serviceSha256"] == digest(expected)
            and stage in ("proposal", "vote"), "wrong model endpoint or service")
    epoch = expected["service"]["importEpoch"]
    with first.issuer_lock() as base:
        root = base/("first-model-"+stage)
        require(base == m.BASE and not os.path.lexists(root/"dispatch.json"), "original model dispatch exists")
        private_directory(root)
        parent = check_previous(base, request, epoch)
        require(first.selected(rpc, request["acceptedChild"])["parent"] == parent, "wrong previous selected parent")
        extra = {}
        if "originalPacketSha256" in request:
            require(request["originalPacketSha256"] == digest(m.read_record(root/"verified.json"))
                    and not os.path.lexists(root/"previous.json"), "invalid unsubmitted model packet")
            extra["original_sha256"] = request["originalPacketSha256"]
        result, recheck_inputs = m.issue(args, rpc, req, directory, reopen_only=True, **extra)
        packet = routed(result, request)
        raw = canonical(packet)
        signed = packet["transactions"] if stage == "proposal" else [packet["transaction"]]
        sources = [m.c.payment(tx)[0] for tx in signed]

        def current():
            return m.model_template(rpc, req, expected, sources, signed)

        candidate = current()

        def recheck():
            verify()
            recheck_inputs()
            require(check_previous(base, request, epoch) == parent and same(m.read_record(root/"verified.json"), result)
                    and same(candidate, current()), "changed before model installation")

        return _advance(root, request, raw, recheck)
