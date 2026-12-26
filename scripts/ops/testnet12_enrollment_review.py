"""Read-only same-tip review of the already installed T12 enrollment pair.

The signed bytes never leave the original issuer through this reader. The
controller independently verifies its reserved copy against the owner keys
from the four authenticated bond views. No packet or grant is created.
"""
from hashlib import sha256
import subprocess
from tempfile import NamedTemporaryFile

import testnet12_mad2_dispatch as d
from review_smol_committee_terms import EVIDENCE_WINDOW, SERVICE_DURATION, consent_messages
from testnet12_mad2_consent import check_signatures, outpoint
from testnet12_mad2_handoff import same
from testnet12_mad2_payments import canonical, document, require
from testnet12_mad2_room import checked_projection
from testnet12_mad2_tip import check_candidate


def finality(peer, cp, origin, child):
    """Report both selected positions. Neither rules out later merged transactions."""
    tip = cp["block"]
    require(origin != child and origin != tip and all(map(d.gate.digest64, (origin, child, tip))),
            "invalid enrollment anchors")

    def query(anchor):
        answer = peer.call("getPalwFenceSchedule", dict(view="tb1-recovery-anchor", key=tip+"/"+anchor))
        require(answer["available"] is True and answer["found"] is True and d.gate.uint(answer["nowDaa"])
                and answer["nowDaa"] == cp["daa"], "stale enrollment anchor")
        value = document(answer["viewJson"].encode())
        require(value["point"] == tip and value["anchor"] == anchor and type(value["stable"]) is bool
                and d.gate.digest64(value["parentFinalityPoint"]), "different enrollment anchor")
        return value["parentFinalityPoint"], value["stable"]

    root, parent_stable = query(origin)
    other, child_stable = query(child)
    require(root != tip and other == root and query(root) == (root, True)
            and (not child_stable or parent_stable) and (root != origin or (parent_stable and not child_stable))
            and (root != child or child_stable) and (child != tip or not child_stable),
            "inconsistent enrollment finality")
    return dict(point=tip, parentFinalityPoint=root, origin=origin, firstSelectedChild=child,
                originStable=parent_stable, firstChildStable=child_stable)


def verify_owners(raw_manifest, stage, req, keys, transactions):
    """Validate each complete role, not just the signature suffix."""
    manifest = document(raw_manifest)
    cut = stage["activation_daa"]
    messages = consent_messages(cut, raw_manifest)
    require(req["deadlineExclusive"] == cut + SERVICE_DURATION and stage["admission_plan"] == manifest["planId"]
            and len(keys) == len(set(keys)) == 4 and all(len(k) == 2592 for k in keys)
            and len(transactions) == 2 and transactions[0]["payload"] == manifest["mad2EnrollmentPayloadHex"],
            "different first enrollment terms or owner set")
    tag = b"MAD2BD01"
    payload = bytes.fromhex(transactions[1]["payload"])
    require(payload.startswith(tag), "wrong companion type")
    consent = payload[len(tag):]
    stride = 68 + 2*2592 + 4627
    for i, seat in enumerate(manifest["serviceSeats"]):
        role = outpoint(seat) + bytes.fromhex(seat["stopKeyHex"] + seat["resumeKeyHex"])
        require(consent[i*stride:(i+1)*stride-4627] == role, "different consent role")
    check_signatures(keys, messages, consent)


def check_report(report, cp, stage, req, authority):
    d.c.check_enrollment_window(report, cp["daa"])
    d.c.check_binding(report, "enrollment")
    binding = report["bindingReview"]
    require(report["selectedParent"] == cp["parent"] and report["daa"] == cp["parentDaa"]
            and report["plan"] == stage["admission_plan"] and report["evidenceWindowDaa"] == EVIDENCE_WINDOW
            and report["serviceUntilExclusive"] == req["deadlineExclusive"]
            and report["marketAndAuthorityPreflightPassed"] is True
            and report["committeeConsentTransactionPresent"] is True
            and report["coinbaseSpendMaturityDaa"] == d.MATURITY_DAA
            and binding["registeredHex64MarketEligible"] is True
            and same(binding["activeRegistrant"], dict(outpoint=d.c.REGISTRANT_BOND, address=d.c.ADDRESS))
            and same({k: report[k] for k in authority}, authority), "native review differs from original committee")


def native(peer, stage, req, expected, profile, cp, signed):
    raw = d.MANIFEST.read_bytes()
    authority = d.roster(raw)[0]
    manifest = document(raw)
    manifest["bondConsentTransaction"] = signed[1]
    cli = d.bundle.ROOT / "misaka"
    d.bundle.launch.check_file(cli, expected["cliSha256"])
    with NamedTemporaryFile(dir=d.PACKET.parent.parent) as temp:
        temp.write(canonical(manifest))
        temp.flush()
        cmd = [str(cli), "--network", "testnet-12", "--rpc", f"127.0.0.1:{d.PORTS[d.UNITS['IBM']]-1}",
               "--override-params-file", str(profile), "mining", "review-mad2-enrollment",
               "--pinned-block", cp["block"], "--manifest", temp.name, "--class", d.c.CLASS]
        report = document(subprocess.check_output(cmd, stdin=subprocess.DEVNULL, timeout=60))
    d.c.check_live_profile(report, peer)
    check_report(report, cp, stage, req, authority)
    return sha256(canonical(report)).hexdigest()


def observe(peer, host, stage, req, expected, profile, cp, edge, owners, coins):
    """Called inside check_peer's pinned service, frontier and issuer checks."""
    require(cp["block"] == edge["sink"] != req["point"]["block"]
            and req["point"]["daa"] <= cp["daa"] <= edge["virtualDaa"] < req["deadlineExclusive"],
            "no later live enrollment candidate")
    point = dict(cp, **{k: expected[k] for k in d.gate.IDENTITY})
    signed = None
    if host == "IBM":
        packet, _ = d.original(stage, expected, req)
        signed = document(packet)["transactions"]

    def sample():
        return d.template(peer, point, edge["virtualDaa"], expected["service"]["importEpoch"], signed=signed)

    first = sample()
    review = native(peer, stage, req, expected, profile, cp, signed) if signed is not None else None
    # The mempool and address index can move without a new selected
    # block. Repeat the lock, pending-spend and outpoint checks inside
    # the candidate samples, including on peers without the issuer CLI.
    current = d.check_inputs(peer, cp, edge["virtualDaa"], d.MATURITY_DAA)
    require(same(coins, current), "enrollment fee inputs changed during review")
    require(same(first, sample()), "enrollment candidate changed during review")
    return dict(candidate=first, keys=[k.hex() for k in owners], report=review,
                point={k: cp[k] for k in ("block", "parent", "daa", "parentDaa", "blue")})


def reconcile(rows, verified, stage, req, packet):
    """Compare the native issuer review to all peers, then discard raw keys."""
    from testnet12_mad2_issuer import HOSTS
    require(set(rows) == set(HOSTS), "missing candidate peer")
    live = verified["result"]
    issuer = rows["IBM"]["review"]
    cp = issuer["point"]
    common = dict(issuer["candidate"])
    room = checked_projection(common.pop("heartbeat"))
    report = issuer["report"]
    require(isinstance(report, str) and len(report) == 64 and bytes.fromhex(report).hex() == report
            and cp["block"] == live["tip"] != req["point"]["block"] and cp["daa"] == live["selectedDaa"]
            and live["trail"]["origin"] == req["point"]["block"] and live["trail"]["tip"] == cp["block"]
            and live["trail"]["matchedTransactions"] == 0 and live["trail"]["resendAuthorized"] is False
            and cp["daa"] <= live["virtualDaa"] < req["deadlineExclusive"], "review outside audited interval")
    anchors = issuer["finality"]
    require(anchors["point"] == cp["block"] and anchors["origin"] == live["trail"]["origin"]
            and anchors["firstSelectedChild"] == live["trail"]["firstSelectedChild"],
            "finality outside reviewed history")
    check_candidate(common, cp, common["palwStateRoot"], live["virtualDaa"])
    for host, row in rows.items():
        review = row["review"]
        candidate = dict(review["candidate"])
        # Non-issuers use the conservative unsigned Mass estimate. Only the
        # issuer has the sealed pair. Existing signed transfers must agree.
        other = checked_projection(candidate.pop("heartbeat"))
        require(same(anchors, review["finality"]) and same(cp, review["point"]) and same(candidate, common) and same(issuer["keys"], review["keys"])
                and all(same(other[k], room[k]) for k in ("ordinary", "ordinarySha256"))
                and (host == "IBM" or review["report"] is None), "inconsistent enrollment candidate")
    keys = [bytes.fromhex(k) for k in issuer["keys"]]
    verify_owners(d.SERVICE_SEATS.read_bytes(), stage, req, keys, d.check_funded_enrollment(packet)["transactions"])
    return dict(point=cp, finality=anchors, candidate=common, issuerHeartbeat=room, nativeReviewSha256=report,
                verifiedOwnerConsents=len(keys), originalParentMatches=False, resendAuthorized=False,
                signedPairReissued=False, submissionConfirmed=False, acceptanceConfirmed=False)
