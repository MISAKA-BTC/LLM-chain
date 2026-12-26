"""Collect the first registered 1.7B model ballot on the selected T12 branch.

Use authenticated per-host transports, the original candidate and fee ledger,
and running.collect with the integrated service pins. Never opens a private
key on the controller. A quorum is input to funding, not an accepted decision.
"""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256, sha3_512
import os
from pathlib import Path
import re
import stat
import subprocess

import smol_admission_carriers as c
from review_smol_committee_terms import EVIDENCE_WINDOW, SERVICE_DURATION
from testnet12_mad2_first_preflight import network_domain
from testnet12_mad2_follow import SERVICE_SEATS
from testnet12_mad2_handoff import same
from testnet12_mad2_payments import canonical, document, gate, private_directory, require
from testnet12_mad2_seats import HOSTS

SIGN = b"MISAKA/private/MAD2/MODEL_ADMISSION/ballot/v2"
QUORUM = b"MISAKA/private/MAD2/MODEL_ADMISSION/quorum/v2"
KEY = b"MISAKA/private/MAD2/vote-key/v2"
ROOT = Path("/root/t12-committee")


def roster(raw):
    require(sha256(raw).hexdigest() == c.SERVICE_MANIFEST, "wrong vote manifest")
    manifest = document(raw)
    terms = bytes.fromhex(manifest["mad2TermsHex"])
    require(len(terms) == 84 + 4*2592 and int.from_bytes(terms[80:84], "big") == 1, "wrong ballot roster")
    keys = [terms[i:i+2592] for i in range(84, len(terms), 2592)]
    require(len(set(keys)) == 4, "duplicate ballot keys")
    network = bytes.fromhex(network_domain(c.TESTNET12_GENESIS))
    marker = sha3_512(b"MISAKA/private/MAD2/MODEL_ADMISSION/authority/v1" + network + terms[72:]).hexdigest()
    authority = dict(policy=terms[:64].hex(), version=int.from_bytes(terms[64:72], "big"), rosterMarker=marker)
    return authority, keys, terms[72:]


def message(commitment, anchor, yes):
    require(gate.digest64(commitment) and gate.digest64(anchor) and type(yes) is bool, "invalid ballot")
    return sha3_512(SIGN + bytes.fromhex(commitment + anchor) + bytes([yes])).digest()


def signature(row, slot):
    require(set(row) == {"slot", "signatureHex"} and type(row["slot"]) is int and row["slot"] == slot
            and re.fullmatch("[0-9a-f]{9254}", row["signatureHex"]), "wrong signer or signature")
    return bytes.fromhex(row["signatureHex"])


def expected_wire(raw, request):
    """Encode the exact expected carrier. The funding CLI authenticates each signature before spending."""
    _, _, table = roster(raw)
    digest = message(request["expectedCommitment"], request["anchor"], request["yes"])
    votes = request["operation"]["votes"]
    require(request["operation"]["action"] == "assemble" and len(votes) == 3, "expected exactly three signatures")
    rows = bytearray()
    previous = -1
    for row in votes:
        slot = row["slot"]
        require(type(slot) is int and previous < slot < 4, "unordered or duplicate seat")
        sig = signature(row, slot)
        rows.extend(slot.to_bytes(4, "big") + sig)
        previous = slot
    payload = c.TAGS["vote"] + table + bytes.fromhex(request["anchor"]) + bytes([request["yes"]]) + rows
    return sha3_512(QUORUM + digest + rows).hexdigest(), payload.hex()


def verify_quorum(raw, request):
    from cryptography.exceptions import InvalidSignature
    from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA87PublicKey

    wire = expected_wire(raw, request)
    _, keys, _ = roster(raw)
    digest = message(request["expectedCommitment"], request["anchor"], request["yes"])
    for row in request["operation"]["votes"]:
        slot, sig = row["slot"], bytes.fromhex(row["signatureHex"])
        try:
            MLDSA87PublicKey.from_public_bytes(keys[slot]).verify(sig, digest, SIGN)
        except InvalidSignature as exc:
            raise ValueError(f"invalid model vote at slot {slot}") from exc
    return wire


def journal_path(marker, generation, slot):
    require(gate.digest64(marker) and gate.uint(generation) and type(slot) is int and 0 <= slot < 4,
            "invalid ballot generation or slot")
    key = sha3_512(KEY + bytes.fromhex(marker + c.CLASS) + generation.to_bytes(8, "big")).hexdigest()
    return ROOT / f"mad2-{key}-{slot}"


def journal_bytes(path, size):
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        meta = os.fstat(stream.fileno())
        require(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid() and meta.st_nlink == 1
                and meta.st_mode & 0o077 == 0 and meta.st_size == size, "unsafe ballot record")
        data = stream.read(size+1)
        require(len(data) == size, "truncated ballot record")
        return data


def check_seat(host, slot):
    require(type(slot) is int and 0 <= slot < 4 and HOSTS[slot] == host, "wrong ballot host")
    private_directory(ROOT)
    require(not any(os.path.lexists(ROOT/name) for name in ("signing.seed", "committee-seat.json")),
            "ambiguous signing identity")
    paths = list(ROOT.glob(f"seat{slot}-*.secret.json"))
    require(len(paths) == 1, "missing or duplicate committee file")
    meta = paths[0].lstat()
    require(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid() and meta.st_nlink == 1
            and not meta.st_mode & 0o077 and 0 < meta.st_size <= 16384, "unsafe committee file")


def model_window(activation, deadline):
    """FirstEnrollmentV1 limits the voting deadline, not the later evidence deadline."""
    require(gate.uint(activation) and gate.uint(deadline)
            and activation < deadline <= activation + SERVICE_DURATION
            and gate.uint(activation + SERVICE_DURATION + EVIDENCE_WINDOW), "vote outside first service term")
    return deadline + EVIDENCE_WINDOW


def check_evidence(activation, deadline, recorded):
    expected = model_window(activation, deadline)
    require(gate.uint(recorded) and recorded == expected, "different original model evidence deadline")


def sign_local(host, rpc, cli, req, manifest, candidate):
    """The native signer reopens the full proposal and verifies the actual key."""
    require(set(req) == {"slot", "tip", "anchor", "commitment", "generation", "deadline", "yes", "registration"},
            "unexpected ballot request")
    slot = req["slot"]
    check_seat(host, slot)
    pinned = c.pinned_candidate(candidate)
    authority, _, _ = roster(manifest.read_bytes())
    digest = message(req["commitment"], req["anchor"], req["yes"])
    tip, report = c.selected_admission(rpc)
    info = report["model"]
    latest = info["latestProposal"]
    require(gate.digest64(req["registration"]) and tip == req["tip"] and info["model"] == c.CLASS
            and same(info["pendingAdmissionAuthority"], dict(authority, block=req["registration"]))
            and info["pendingAdmissionOpening"]["descriptor"] == pinned["descriptor"]
            and info["pendingAdmissionOpening"]["artifactRoot"] == c.INVENTORY
            and latest["state"] == "VOTING" and latest["anchor"] == req["anchor"]
            and gate.uint(latest["generation"]) and latest["generation"] == req["generation"]
            and gate.uint(req["deadline"]) and gate.uint(latest["deadlineExclusive"])
            and latest["deadlineExclusive"] == req["deadline"]
            and gate.uint(report["nowDaa"]) and gate.uint(report["selectedDaa"])
            and max(report["nowDaa"], report["selectedDaa"]) < req["deadline"]
            and info["stopped"] is False, "different or expired local proposal")
    check_evidence(cli.first["activation_daa"], req["deadline"], info.get("latestEvidenceUntilExclusive"))
    path = journal_path(authority["rosterMarker"], req["generation"], slot)
    saved = path.with_suffix(".sig")
    if os.path.lexists(path):
        require(journal_bytes(path, 64) == digest, "conflicting ballot")
    else:
        require(not os.path.lexists(saved) and not os.path.lexists(path.with_suffix(".sig.pending")),
                "missing original ballot reservation")
    prior = journal_bytes(saved, 4627) if os.path.lexists(saved) else None
    command = cli.pinned_command("sign-mad2-model-vote", tip) + [
        "--model", c.CLASS, "--anchor", req["anchor"], "--commitment", req["commitment"],
        "--decision", "yes" if req["yes"] else "no", "--manifest", str(manifest),
        "--candidate", str(candidate), "--slot", str(slot), "--directory", str(ROOT)]
    current_tip, current = c.selected_admission(rpc)
    require(current_tip == tip and same(current, report), "admission changed before ballot signing")
    row = document(subprocess.check_output(command, stdin=subprocess.DEVNULL))
    sig = signature(row, slot)
    require(journal_bytes(path, 64) == digest and journal_bytes(saved, 4627) == sig
            and (prior is None or prior == sig), "native ballot differs from durable vote")
    return canonical(row)


def registered_point(live, manifest, enrollment):
    from testnet12_mad2_issuer import UNITS
    history = live["history"]
    require(history["phase"] == "registered" and live["matchingPeers"] == live["matchedServices"] == 4,
            "first registration not established on four services")
    pair = history["pair"]
    require(pair["ownerSignaturesIndependentlyVerified"] is True and pair["matchedSeats"] == 4
            and pair["manifestSha256"] == c.SERVICE_MANIFEST
            and pair["enrollmentId"] == enrollment["transactionId"]
            and pair["consentId"] == enrollment["committeeConsent"]["transactionId"],
            "different or unverified original registration")
    authority, _, _ = roster(manifest)
    require(same({k: enrollment[k] for k in authority}, authority), "different first authority")
    before = live["before"]
    cp = before["checkpoint"]
    nodes = before["nodes"]
    services = live["serviceObservations"]
    require(same(cp, live["after"]["checkpoint"]) and same(nodes, live["after"]["nodes"])
            and len(nodes) == len({r["peer"] for r in nodes}) == 4 and set(services) == set(UNITS.values())
            and {row["service"]["peer"] for row in services.values()} == {r["peer"] for r in nodes}
            and all(row["unit"] == unit for unit, row in services.items()), "changed or duplicate ballot service")
    activation = services[UNITS["IBM"]]["activationDaa"]
    require(gate.uint(activation) and all(gate.uint(row["activationDaa"]) and row["activationDaa"] == activation
            for row in services.values()) and gate.uint(history["registrationDaa"])
            and gate.uint(history["serviceEnd"]) and gate.uint(pair["releaseDaa"])
            and activation <= history["registrationDaa"] <= cp["daa"]
            and history["registrationDaa"] < history["serviceEnd"] == activation + SERVICE_DURATION
            and pair["releaseDaa"] == history["serviceEnd"] + EVIDENCE_WINDOW, "wrong first service dates")
    virtual = nodes[0]["virtualDaa"]
    require(gate.digest64(cp["block"]) and gate.digest64(history["registrationBlock"])
            and gate.uint(virtual) and gate.uint(cp["daa"]) and cp["daa"] <= virtual and all(
        r["sink"] == cp["block"] and r["virtualDaa"] == virtual for r in nodes), "different ballot clocks")
    return document(canonical(dict(tip=cp["block"], daa=cp["daa"], virtual=virtual, services=services,
                                   registration=history["registrationBlock"], authority=authority,
                                   activation=activation, registrationDaa=history["registrationDaa"])))


def collect(args, peers, *, observe, invoke, slots, yes, before_sign=None):
    """Collect only the requested quorum. Never replace a missing seat or change a decision."""
    from testnet12_mad2_issuer import UNITS
    require(type(yes) is bool and len(slots) == 3 and all(type(i) is int and 0 <= i < 4 for i in slots)
            and sorted(set(slots)) == list(slots) and len(peers) == 4, "wrong decision, seats or peer count")
    manifest = SERVICE_SEATS.read_bytes()
    enrollment = c.lookup_packet(args.db, "enrollment")
    c.check_funded_enrollment(enrollment)
    point = registered_point(observe(), manifest, enrollment)

    def review(peer):
        info = peer.call("getInfo")
        proposal = c.verify_proposal(args, peer)
        require(gate.digest64(proposal["proposalBlock"]) and gate.digest64(proposal["commitment"])
                and gate.uint(proposal["generation"]) and gate.uint(proposal["deadlineExclusive"])
                and gate.uint(proposal["nowDaa"]) and proposal["nowDaa"] < proposal["deadlineExclusive"]
                and proposal["selectedTip"] == point["tip"] and proposal["selectedDaa"] == point["daa"]
                and proposal["nowDaa"] == max(point["daa"] + 1, point["virtual"])
                and proposal["authorityBlock"] == point["registration"]
                and same(proposal["authority"], point["authority"]), "different proposal or frozen authority")
        check_evidence(point["activation"], proposal["deadlineExclusive"], proposal.get("evidenceUntilExclusive"))
        return info["p2pId"], proposal

    with ThreadPoolExecutor(4) as pool:
        views = list(pool.map(review, peers))
        proposal = views[0][1]
        require({peer for peer, _ in views} == {v["service"]["peer"] for v in point["services"].values()}
                and all(same(p, proposal) for _, p in views), "different proposal views")
        if before_sign is not None:
            before_sign(proposal)
        require(same(point, registered_point(observe(), manifest, enrollment)), "changed before vote")
        request = dict(tip=point["tip"], anchor=proposal["proposalBlock"], commitment=proposal["commitment"],
                       generation=proposal["generation"], deadline=proposal["deadlineExclusive"],
                       registration=point["registration"], yes=yes)

        def sign(i):
            host = HOSTS[i]
            result = document(invoke(host, point["services"][UNITS[host]], "ballot", canonical(dict(request, slot=i))))
            signature(result, i)
            return result

        votes = list(pool.map(sign, slots))
    assembly = dict(anchor=request["anchor"], expectedCommitment=request["commitment"], yes=yes,
                    operation=dict(action="assemble", votes=votes))
    marker, _ = verify_quorum(manifest, assembly)
    require(same(point, registered_point(observe(), manifest, enrollment)), "changed during vote; retain journals")
    return dict(assembly=assembly, decisionMarker=marker, proposal=proposal)
