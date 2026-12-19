"""One-shot fee preparation for the first T12 SmolLM2 registered proposal and decision.

The sole budget database stays on the controller. The local issuer binds
each operation to its originals before invoking the CLI. Nothing here sends
a packet to the heartbeat miner.
"""
from functools import partial
from hashlib import sha256
import os
from pathlib import Path
import stat
import subprocess
from types import SimpleNamespace

import smol_admission_carriers as c
from smol_fee_budget import LIMITS, check_unreserved, fee_writer, lookup, lookup_packet
from testnet12_mad2_ballots import (registered_point, verify_quorum, expected_wire, roster, SERVICE_SEATS,
                                   model_window, check_evidence)
from testnet12_mad2_handoff import same
from testnet12_mad2_payments import (BASE, PAYER, canonical, document, gate, private_directory, require,
                                    retained, sync_directory)
from testnet12_mad2_reservation import BINDING, BINDING_INPUT, ENROLLMENT_INPUT
from testnet12_selected_carrier import transaction_hash


def read_record(path):
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        meta = os.fstat(stream.fileno())
        require(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid() and meta.st_nlink == 1
                and not meta.st_mode & 0o077 and 0 < meta.st_size <= 1 << 20, "unsafe model fee record")
        raw = stream.read(meta.st_size+1)
        require(len(raw) == meta.st_size, "model record changed")
    return document(raw)


def run_once(stage, command, request, tip, reviewed, output, *, recover, before_sign):
    """Reopen completed outputs only. A bare intent is never permission to sign again."""
    require(stage in ("proposal", "vote") and command[-2:] == ["--output-packet", str(output)],
            "unexpected model signing command")
    private_directory(BASE)
    root = BASE / ("first-model-"+stage)
    grant = dict(request)
    if stage == "vote":
        c.pinned_candidate(Path(grant.pop("candidate")))
        grant["candidateSha256"] = c.CANDIDATE
    intent = dict(stage=stage, tip=tip, parent=reviewed["selectedParent"], daa=reviewed["reviewDaa"],
                  profile=reviewed["consensusParamsId"], schedule=reviewed["consensusScheduleId"],
                  request=grant, candidate=c.CANDIDATE, roster=c.SERVICE_MANIFEST)
    receipt, packet = root/"receipt.json", root/"packet.json"
    if recover:
        private_directory(root)
        require(same(read_record(root/"intent.json"), intent), "different model signing intent")
        # No process may infer success from a partial stdout or a packet alone.
        done = read_record(root/"completed.json")
    else:
        before_sign()
        root.mkdir(mode=0o700)
        sync_directory(BASE)
        retained(root/"intent.json", canonical(intent))
        fd = os.open(receipt, os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_WRONLY, 0o600)
        with os.fdopen(fd, "wb") as stream:
            subprocess.run([*command[:-1], str(packet)], stdin=subprocess.DEVNULL, check=True, stdout=stream)
            stream.flush()
            os.fsync(stream.fileno())
        done = {p.name: sha256(canonical(read_record(p))).hexdigest() for p in (receipt, packet)}
        retained(root/"completed.json", canonical(done))
    result, envelope = read_record(receipt), read_record(packet)
    require(same(done, {p.name: sha256(canonical(x)).hexdigest() for p, x in ((receipt, result), (packet, envelope))}),
            "model packet changed after signing")
    with output.open("xb") as stream:
        stream.write(canonical(envelope))
    return result


def grant(txid, stage):
    require(gate.digest64(txid), "wrong model change source")
    return dict(point=dict(transactionId=txid, index=0), fee_cap=LIMITS[stage], payer_seed=PAYER)


def plan(stage, terms, enrollment_id, proposal):
    """Choose confirmed change from different parents. Reject extra instructions."""
    if stage == "proposal":
        require(set(terms) == {"proposalId", "deadlineExclusive"} and gate.digest64(terms["proposalId"])
                and gate.uint(terms["deadlineExclusive"]), "invalid registered proposal terms")
        fees = [grant(BINDING, "proposal"), grant(enrollment_id, "disclosure")]
        return dict(terms, fees=fees), fees, ["proposal", "disclosure"]
    require(stage == "vote" and set(terms) == {"anchor", "expectedCommitment", "yes", "operation"}
            and set(terms["operation"]) == {"action", "votes"} and terms["operation"]["action"] == "assemble"
            and type(terms["yes"]) is bool and terms["expectedCommitment"] == proposal["commitment"]
            and gate.digest64(terms["anchor"]), "invalid registered decision terms")
    fee = grant(proposal["transactionIds"][0], "vote")
    return dict(terms, operation=dict(terms["operation"], funding=fee)), [fee], ["vote"]


def original_point(rpc, req, tip, parent, daa):
    """Recheck the exact original parent after a response loss. Never rewrap a signed transaction."""
    require(gate.digest64(tip) and gate.digest64(parent) and gate.uint(daa) and daa <= req["daa"],
            "invalid original model point")
    if tip == req["tip"]:
        require(parent == req["parent"] and daa == req["daa"], "different original model point")
        return req
    body = c.block(rpc, tip)
    path = rpc.call("getVirtualChainFromBlock", dict(startHash=tip, includeAcceptedTransactionIds=False,
                                                       minConfirmationCount=None))
    require(body["verboseData"]["isChainBlock"] is True and body["header"]["hash"] == tip
            and body["header"]["daaScore"] == daa and body["verboseData"]["selectedParentHash"] == parent
            and path["removedChainBlockHashes"] == [] and path["addedChainBlockHashes"]
            and path["addedChainBlockHashes"][-1] == req["tip"], "original model point is no longer selected")
    return dict(req, tip=tip, parent=parent, daa=daa)


def verify_packet(req, result, candidate, manifest, fees, stages):
    terms = req["terms"]
    require(result["point"] == result["selectedParent"] == req["parent"] and result["templateParent"] == req["tip"]
            and gate.uint(result["reviewDaa"]) and result["reviewDaa"] == req["daa"]
            and gate.uint(result["deadlineExclusive"]) and result["deadlineExclusive"] == req["deadline"]
            and max(req["virtual"], req["daa"]+1) < req["deadline"], "wrong model payment point or deadline")
    if req["stage"] == "proposal":
        require(result["proposalId"] == terms["proposalId"] and gate.uint(result["generation"]),
                "different proposal identity")
        ids, txs = result["transactionIds"], result["transactions"]
        require(len(ids) == len(txs) == 2, "missing disclosure")
        # Verify the complete registered opening including absent measurement,
        # original policy, descriptor, inventory and commitment.
        body = bytes.fromhex(txs[0]["payload"])
        kernel = body[-(64+1+64+24):-(1+64+24)].hex()
        opening = dict(artifactRoot=c.INVENTORY, descriptor=result["descriptor"],
                       generation=result["generation"], registrationRef=body[200:264].hex(), kernelContract=kernel)
        c.verify_candidate_opening(SimpleNamespace(candidate=candidate), result, req["authority"], opening)
    else:
        ids, txs = [result["transactionId"]], [result["transaction"]]
        require(result["anchor"] == terms["anchor"] and result["yes"] is terms["yes"]
                and result["commitment"] == terms["expectedCommitment"]
                and (result["decisionMarker"], txs[0]["payload"]) == expected_wire(manifest, terms),
                "different signed decision")
    require(len(set(ids)) == len(ids) and all(gate.digest64(txid) for txid in ids), "invalid signed IDs")
    require(ids == [transaction_hash(tx, identifier=True) for tx in txs], "different model transaction ID")
    entries = []
    for stage, txid, tx, fund in zip(stages, ids, txs, fees, strict=True):
        source, change = c.payment(tx)
        cost = fund["output"]["value"] - change
        require(source == c.point(fund["point"]) and tx["inputs"][0]["signatureScript"]
                and 0 < cost <= LIMITS[stage] and change >= 221910, "wrong model fee input, fee or change")
        entries.append((stage, txid, source, cost))
    return entries, dict(zip(ids, txs, strict=True))


def confirm(req, rpc, fees, amounts, maturity):
    require(c.snapshot(rpc, req["parent"], req["header"], include_fee_clock=True)
            == (req["parentDaa"], req["tip"], req["virtual"]), "fee snapshot changed")
    coins = c.spendable(rpc, fees, expected_sink=req["tip"], expected_virtual_daa=req["virtual"])
    for fee in fees:
        key = c.point(fee["point"])
        coin = coins.get(key)
        require(coin and type(coin["amount"]) is int and coin["amount"] == amounts[key]
                and coin["scriptPublicKey"] == c.SCRIPT and coin["isCoinbase"] is False,
                "unconfirmed or incorrect model change")
        c.check_coin_maturity(coin, req["parentDaa"], maturity)
        fee.update(output=dict(value=coin["amount"], scriptPublicKey=c.SCRIPT), accepting_daa=coin["blockDaaScore"])
    return coins


def issuer_amounts(req, rpc, enrollment, proposal):
    """Recompute values on IBM from the actual selected originals, without a copy of the Mac DB."""
    *_, value = c.binding_acceptance(rpc, req["bindingBlock"], req["bindingAcceptance"], req["tip"],
                                     dict(txid=BINDING, outpoint=BINDING_INPUT, fee=LIMITS["binding"]))
    envelope, receipt = enrollment["envelope"], enrollment["receipt"]
    ids = [receipt["transactionId"], receipt["committeeConsentTransactionId"]]
    require(ids == [req["enrollmentId"], req["consentId"]] and envelope["genesis"] == c.TESTNET12_GENESIS,
            "wrong original fee pair")
    c.verify_inclusion(rpc, req["authority"]["block"], dict(templateParent=envelope["pinned_block"]),
                       ids, envelope["transactions"])
    source, enrolled = c.payment(envelope["transactions"][0])
    require(source == ENROLLMENT_INPUT and 0 < c.ROOTS[source] - enrolled <= LIMITS["enrollment"],
            "incorrect enrollment change")
    if proposal is None:
        return {BINDING+":0": value, ids[0]+":0": enrolled}
    source, change = c.payment(proposal["transactions"][0])
    require(source == BINDING+":0" and 0 < value - change <= LIMITS["proposal"], "incorrect proposal change")
    return {proposal["transactionIds"][0]+":0": change}


def review_opening(args, rpc, req, proposal, activation):
    model_window(activation, req["deadline"])
    if proposal is not None:
        opening = c.verify_proposal_packets(args, rpc, proposal, req["authority"])
        require(opening["selectedTip"] == req["tip"] and opening["selectedDaa"] == req["daa"]
                and opening["proposalBlock"] == req["terms"]["anchor"]
                and opening["authorityBlock"] == req["authority"]["block"]
                and opening["deadlineExclusive"] == req["deadline"]
                and opening["nowDaa"] == max(req["virtual"], req["daa"]+1), "wrong frozen proposal")
        check_evidence(activation, req["deadline"], opening.get("evidenceUntilExclusive"))
        return opening
    tip, report = c.selected_admission(rpc)
    require(tip == req["tip"] and same(report["authority"], req["authority"])
            and report["selectedDaa"] == req["daa"] and report["nowDaa"] == max(req["virtual"], req["daa"]+1)
            and report["model"]["model"] == c.CLASS and report["model"]["stopped"] is False
            and report["model"]["pendingAdmissionOpening"] is None
            and req["terms"]["deadlineExclusive"] == req["deadline"], "wrong model or active authority")


def model_template(rpc, req, expected, sources, signed=None):
    """Check the live IBM lane against the reviewed point, including flat DAA edges."""
    from testnet12_mad2_dispatch import identity, selected, template
    node = identity(rpc)
    cp = selected(rpc, req["tip"])
    epoch = expected["service"]["importEpoch"]
    require(node["peer"] == expected["service"]["peer"] and node["importEpoch"] == epoch
            and all(node[k] == expected[k] for k in gate.IDENTITY)
            and cp["parent"] == req["parent"] and cp["daa"] == req["daa"]
            and cp["palwCommitment"] == req["header"], "changed model service or tip")
    candidate = template(rpc, dict(cp, **{k: node[k] for k in gate.IDENTITY}), req["virtual"], epoch,
                         req["stage"], sources, signed)
    require(same(node, identity(rpc)), "changed model service while reading template")
    return candidate


def issue(args, rpc, req, directory, *, reopen_only=False, expected=None, verify=None, original_sha256=None):
    """Issue once or reopen for dispatch, returning the original and a live input check in the latter case."""
    if original_sha256 is not None:
        require(reopen_only and req["stage"] in ("proposal", "vote"), "dispatch recovery only")
    recovery = "recoverOnly" in req
    if recovery:
        require(not reopen_only and req["recoverOnly"] is True, "invalid model recovery mode")
        req = dict(req)
        del req["recoverOnly"]
    stage = req["stage"]
    require(set(req) == {"stage", "terms", "tip", "parent", "header", "parentDaa", "daa", "virtual",
                         "registration", "authority", "enrollmentId", "consentId", "bindingBlock", "bindingAcceptance", "deadline"}
            and stage in ("proposal", "vote") and args.db is None and args.parent == req["parent"]
            and args.header == req["header"] and all(gate.digest64(req[k]) for k in
                ("tip", "parent", "header", "registration", "enrollmentId", "consentId", "bindingBlock", "bindingAcceptance"))
            and all(gate.uint(req[k]) for k in ("parentDaa", "daa", "virtual", "deadline"))
            and req["parentDaa"] <= req["daa"] <= req["virtual"]
            and max(req["virtual"], req["daa"]+1) < req["deadline"], "invalid model authorization")
    private_directory(BASE)
    manifest, candidate = directory/"seats.json", directory/"model.json"
    c.freeze_file(args.manifest, (c.SERVICE_MANIFEST,), manifest)
    c.freeze_file(args.candidate, (c.CANDIDATE,), candidate)
    authority, _, _ = roster(manifest.read_bytes())
    require(same(req["authority"], dict(authority, block=req["registration"])), "wrong original roster")
    enrollment = read_record(BASE/"first-signed-pair.json")
    if stage == "vote":
        private_directory(BASE/"first-model-proposal")
    proposal = read_record(BASE/"first-model-proposal"/"verified.json") if stage == "vote" else None
    request, fees, stages = plan(stage, req["terms"], req["enrollmentId"], proposal)
    cli = c.EnrollmentCli(args, directory)
    require(cli.first is not None, "missing integrated model profile")
    opening = review_opening(args, rpc, req, proposal, cli.first["activation_daa"])
    from testnet12_enrollment_predecessor import issuer_envelope
    recovered = issuer_envelope(BASE, req["registration"])
    if recovered:
        enrollment = dict(enrollment, envelope=recovered[0])
    amounts = issuer_amounts(req, rpc, enrollment, proposal)
    reviewed = cli.review_parent(args, req["tip"], manifest, rpc, req["parentDaa"], stage=stage,
                                 proposal_authority=authority if opening else None)
    require(reviewed["reviewDaa"] == req["daa"] and all(reviewed[k] == v for k, v in authority.items())
            and reviewed["bindingReview"]["activeRegistrant"] == dict(outpoint=c.REGISTRANT_BOND, address=c.ADDRESS),
            "model fee authority changed")
    maturity = reviewed["coinbaseSpendMaturityDaa"]
    coins = confirm(req, rpc, fees, amounts, maturity)
    if opening:
        request["candidate"] = str(candidate)
    checked = directory/"request.json"
    checked.write_bytes(canonical(request))
    root = BASE/("first-model-"+stage)
    recover = os.path.lexists(root)
    if recovery:
        require(recover, "missing original model payment; recovery cannot sign")
    if reopen_only:
        require(recover, "missing original model payment; no signing on dispatch")
    original = req
    if recover:
        private_directory(root)
        intent = read_record(root/"intent.json")
        original = original_point(rpc, req, intent["tip"], intent["parent"], intent["daa"])
        reviewed = dict(reviewed, selectedParent=original["parent"], reviewDaa=original["daa"])

    def before_sign():
        # A pool change can conflict with an unspent input even at the same
        # selected tip. Do not consume the issuer journal on a known conflict.
        require(expected is not None and callable(verify), "missing model signing service")
        verify()
        model_template(rpc, req, expected, [c.point(fee["point"]) for fee in fees])

    result = c.funded_model_packet(cli, stage, original["tip"], manifest, candidate, checked, reviewed,
                                   request, opening, journal=partial(run_once, recover=recover, before_sign=before_sign))
    result["templateParent"] = original["tip"]
    _, signed = verify_packet(original, result, candidate, manifest.read_bytes(), fees, stages)
    require(same(coins, confirm(req, rpc, fees, amounts, maturity)), "model inputs changed during signing")
    if reopen_only:
        if original_sha256 is not None:
            require(original_sha256 == sha256(canonical(result)).hexdigest() and original["tip"] != req["tip"],
                    "changed original proposal")
        require((same(req, original) or original_sha256 is not None) and same(read_record(root/"verified.json"), result),
                "different or stale verified model packet")
        def recheck_inputs():
            require(same(coins, confirm(req, rpc, fees, amounts, maturity)), "model inputs changed before installation")

        return result, recheck_inputs
    retained(root/"verified.json", canonical(result))
    # Bind signatures and mass on the authenticated issuer channel. These
    # hashes stay outside the native packet and the existing fee DB schema.
    return canonical(dict(packet=result, transactionHashes=[transaction_hash(t) for t in signed.values()]))


def review(args, stage, terms, binding_block, accepting_block, *, rpc, observe, reserved):
    """Use under the single fee writer, both before issuance and before staging the originals."""
    from testnet12_mad2_issuer import UNITS
    require(gate.digest64(binding_block) and gate.digest64(accepting_block)
            and stage in ("proposal", "vote"), "invalid model operation")
    c.pinned_candidate(args.candidate)
    raw = SERVICE_SEATS.read_bytes()
    require(lookup(args.db, "binding") == dict(txid=BINDING, outpoint=BINDING_INPUT, fee=LIMITS["binding"]),
            "wrong original binding reservation")
    enrollment = lookup_packet(args.db, "enrollment")
    c.check_funded_enrollment(enrollment)
    proposal = lookup_packet(args.db, "proposal") if stage == "vote" else None
    _, fees, stages = plan(stage, terms, enrollment["transactionId"], proposal)
    sources = [c.point(fee["point"]) for fee in fees]
    if not reserved:
        check_unreserved(args.db, stages, sources)
    if proposal:
        verify_quorum(raw, terms)
    live = observe()
    point = registered_point(live, raw, enrollment)
    cp = live["before"]["checkpoint"]
    expected = point["services"][UNITS["IBM"]]
    require(rpc.call("getInfo")["p2pId"] == expected["service"]["peer"], "unexpected issuer peer")
    req = dict(stage=stage, terms=terms, tip=point["tip"], parent=cp["parent"], header=cp["palwCommitment"],
               parentDaa=cp["parentDaa"], daa=point["daa"], virtual=point["virtual"],
               registration=point["registration"], authority=dict(point["authority"], block=point["registration"]),
               enrollmentId=enrollment["transactionId"], consentId=enrollment["committeeConsent"]["transactionId"],
               bindingBlock=binding_block, bindingAcceptance=accepting_block,
               deadline=(proposal or terms)["deadlineExclusive"])
    require(max(point["virtual"], point["daa"]+1) < req["deadline"], "expired model request")
    review_opening(args, rpc, req, proposal, point["activation"])
    c.binding_acceptance(rpc, binding_block, accepting_block, point["tip"], lookup(args.db, "binding"))
    history = {BINDING: binding_block, req["enrollmentId"]: point["registration"]}
    if proposal:
        history[proposal["transactionIds"][0]] = terms["anchor"]
    amounts = {k: c.authorized_value(k, rpc, history, args.db) for k in sources}
    coins = confirm(req, rpc, fees, amounts, 0)  # Only confirmed non-coinbase change is accepted here.
    return req, expected, live, point, enrollment, fees, stages, amounts, coins


def reserve(args, stage, terms, binding_block, accepting_block, *, rpc, observe, invoke):
    """Run the four-peer reader before and after issuance. Bind one fee writer through the whole operation."""
    with fee_writer(args.db, preparing=True) as write:
        return reserve_locked(args, stage, terms, binding_block, accepting_block,
                              rpc=rpc, observe=observe, invoke=invoke, write=write)


def payment_intent(db, req, fees, coins):
    """Freeze the operation, not a future tip. IBM retains the exact signed parent."""
    stage = req["stage"]
    require(stage in ("proposal", "vote"), "wrong model payment stage")
    path = db.with_name(db.name + ".first-model-" + stage + ".payment.json")
    stable = {key: req[key] for key in ("stage", "terms", "registration", "authority", "enrollmentId",
                                       "consentId", "bindingBlock", "bindingAcceptance", "deadline")}
    sources = [dict(outpoint=c.point(fee["point"]), cap=fee["fee_cap"],
                    coin=coins[c.point(fee["point"])]) for fee in fees]
    intent = dict(version=1, genesis=c.TESTNET12_GENESIS, candidate=c.CANDIDATE, roster=c.SERVICE_MANIFEST,
                  operation=stable, sources=sources)
    return path, intent


def check_payment(path, intent):
    require(same(read_record(path), intent), "different model signing intent on controller")


def reserve_locked(args, stage, terms, binding_block, accepting_block, *, rpc, observe, invoke, write, reviewed_template=None,
                   before_payment=None):
    """Share the ballot controller's fee writer without unlocking between signatures and payment."""
    req, expected, _, point, enrollment, fees, stages, amounts, coins = review(
        args, stage, terms, binding_block, accepting_block, rpc=rpc, observe=observe, reserved=False)
    raw = SERVICE_SEATS.read_bytes()
    path, intent = payment_intent(args.db, req, fees, coins)
    recover = os.path.lexists(path)
    if recover:
        check_payment(path, intent)
    else:
        candidate = model_template(rpc, req, expected, [c.point(fee["point"]) for fee in fees])
        require(reviewed_template is None or same(reviewed_template, candidate),
                "changed heartbeat template before model payment")
    request = dict(req, recoverOnly=True) if recover else dict(req)
    if before_payment is not None:
        request["priorSha256"] = before_payment()
        # The proposal predecessor is read remotely. A new heartbeat during
        # that read must not leave an unsigned payment in recovery-only mode.
        if stage == "proposal" and not recover:
            latest = model_template(rpc, req, expected, [c.point(fee["point"]) for fee in fees])
            require(same(candidate, latest), "changed heartbeat template during predecessor review")
    retained(path, canonical(intent))
    reply = document(invoke("IBM", expected, "model-fees", canonical(request)))
    check_payment(path, intent)
    require(set(reply) == {"packet", "transactionHashes"}, "invalid model fee reply")
    result = reply["packet"]
    original = original_point(rpc, req, result["templateParent"], result["selectedParent"], result["reviewDaa"])
    entries, signed = verify_packet(original, result, args.candidate, raw, fees, stages)
    require(reply["transactionHashes"] == [transaction_hash(t) for t in signed.values()],
            "signed model transaction changed in transit")
    require(same(coins, confirm(req, rpc, fees, amounts, 0)), "model payments changed before reservation")
    require(same(point, registered_point(observe(), raw, enrollment)), "service changed; keep original fee files")
    check_payment(path, intent)
    write(entries, signed_transactions=signed, packet=result)
    return result
