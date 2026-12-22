"""Read-only first EXEC diagnostic using the CLI's unsigned registrationQuote.

Use observe_paid_overlap in place of observe_first_exec to include pressure.
The quote's carried book is one parent older than the candidate's state root.
Never export a permit, move a reserved cut or treat template traffic as a
reservation for future blocks. RC3 ordinary stage records only.
"""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import struct

import testnet12_tb1_generation_calendar as cal
import testnet12_mad2_room as room
from testnet12_first_lead import observe_first_exec
from testnet12_mad2_handoff import same
from testnet12_mad2_tip import ADDRESS, candidate_from_reply, post_root
from testnet12_paid_producer import _pin
from testnet12_public_fence_observe import read_committed_court_rows

require, uint = cal.require, cal.tb.uint
MASS = ("computeMass", "transientMass", "storageMass")


def _sum(*vectors):
    return list(map(sum, zip(*vectors, strict=True)))


def traffic(block, quote):
    """Check the candidate body and count the full native paid group without evicting any row."""
    fees, extra = quote["feeQuotes"], quote["panelDirectionFeeQuotes"]
    require(isinstance(fees, list) and isinstance(extra, list)
            and [r["purpose"] for r in fees[:2]] == ["exec-close", "program"]
            and all(r["purpose"] == "retained-panel-direction" for r in fees[2:])
            and all(r["purpose"] == "panel-direction" for r in extra), "incomplete native fee groups")
    spent = [room.point(r["fundingOutpoint"]) for r in fees+extra]
    paid = [[uint(r[name]) for name in MASS] for r in fees+extra]
    require(all(c and t for c, t, _ in paid), "empty native Mass")
    txs = block["transactions"]
    require(txs and txs[0]["subnetworkId"] == room.COINBASE and not txs[0]["inputs"]
            and all(t["subnetworkId"] != room.COINBASE for t in txs[1:]), "invalid coinbase")
    hashes = [bytes.fromhex(room.transaction_hash(t)) for t in txs]
    require(room.root(hashes, room.BODY).hex() == block["header"]["hashMerkleRoot"], "template body changed")
    spent.extend(room.point(i["previousOutpoint"]) for t in txs[1:] for i in t["inputs"])
    require(len(set(spent)) == len(spent), "fee input conflict")
    base = _sum([0, 0, uint(txs[0]["mass"])], *(room.mass(t) for t in txs[1:]))
    return dict(existingMass=base, paidGroupMass=_sum(*paid),
                specialized=sum(t["subnetworkId"] != room.NATIVE for t in txs[1:]),
                transactionsSha256=sha256(b"".join(hashes[1:])).hexdigest())


def court(rows, now, shared_rate=None):
    """Use the winner service fold's unphased sum plus busiest shared turn.

    Turn placement, older rows without a rate, unresolved assigned duties
    and ms Court remain native checks. This never releases their capacity.
    """
    result = [0, 0, 0]
    peak = list(shared_rate or (0, 0, 0))
    pending = set()
    for key, raw in rows.items():
        if key.startswith(b"fast600/job-court-active/v1/"):
            pending.add("fastCourt")
        if key.startswith((b"G14SWIN1", b"G14SSLT1")) and b"G14SVEC1"+key[8:] not in rows:
            pending.add("unpricedCourt")
        if not key.startswith(b"G14SVEC1"):
            continue
        require(len(key) == 80 and len(raw) == 40, "invalid Court vector")
        suffix = key[8:]
        close, hard, compute, transient, verification = struct.unpack("<5Q", raw)
        require(close <= now and close <= hard <= int.from_bytes(suffix[:8], "big")
                and min(compute, transient, verification) > 0, "invalid Court service bounds")
        window = rows.get(b"G14SWIN1"+suffix)
        stock = rows.get(b"G14SSLT1"+suffix)
        require((window is None) != (stock is None), "unowned or ambiguous Court rate")
        if window is not None:
            require(len(window) == 17 and window[-1] == 1, "invalid Court window")
            first, last = struct.unpack("<QQ", window[:-1])
            require(close <= first <= last == hard, "different Court window")
        else:
            require(len(stock) == 66 and stock[0] == stock[-1] == 1, "invalid assigned Court owner")
            claim = stock[1:-1]
            clock = rows.get(b"G14CLK01"+claim, b"")
            require(len(clock) == 60 and close <= int.from_bytes(clock[:8], "little") <= hard
                    and int.from_bytes(clock[16:24], "little") == hard, "different Claim clock")
            require(rows.get(b"G14VCLM1"+claim) == raw[16:], "different Claim rate")
            if now > hard:
                pending.add("postHardDuty")
        if now > hard and stock is None:
            continue
        # Retain the assigned envelope after hard until the native fold
        # can distinguish an unresolved post-Final duty from retained stock.
        turn = rows.get(b"G14TRSV5"+suffix)
        if turn is None:
            result = _sum(result, [compute, transient, verification])
        else:
            require(len(turn) in (10, 74, 82), "invalid Court marker booking")
            period, phase, width = struct.unpack_from("<BBQ", turn)
            require(2 <= period <= 16 and phase < period and width, "invalid Court marker turn")
            pending.add("sharedCourtTurns")
            peak = [max(peak[0], compute), max(peak[1], transient), peak[2]+verification]
    return _sum(result, peak), sorted(pending)


def pressure(profile, rows, parent, quote, body):
    """Exact carried slices now, then stress each DAA change at the already fixed PANEL Blue."""
    blue, daa = uint(quote["candidateBlue"]), uint(quote["candidateDaa"])
    require(quote["point"] == parent["block"] and blue > parent["blue"] and daa >= parent["daa"],
            "different carried book")
    indexed = cal.decode_indexed(profile, rows, parent)
    matches = [(key, b, d) for key, (b, d) in indexed.items() if b[5][1]-1 == blue and daa < d[0][0]]
    require(len(matches) == 1, "missing or ambiguous EXEC reservation at candidate")
    key, b, d = matches[0]
    panel, start, stop = b[11][1]-1, d[0][0], d[3][0]
    require(blue < panel and start < stop, "no PANEL window after EXEC")
    bucket = quote["courtBucketAtParent"]
    require(bucket["block"] == parent["block"] and uint(bucket["evaluatedAtDaa"]) == daa,
            "different Court parent or clock")
    demand = bucket.get("nativeAggregateInput")
    rate = None
    if demand is not None:
        require(uint(demand["candidateBlue"]) == blue and uint(demand["candidateDaa"]) == daa
                and uint(demand["lastHard"]) >= daa and 2 <= uint(demand["period"]) <= 16
                and uint(demand["width"]), "different Court demand")
        rate = [uint(demand["service"][k]) for k in ("compute_mass", "transient_mass", "verification_units")]
        require(min(rate) > 0, "empty Court service demand")
    prior, pending = court(rows, daa)
    if demand is None:
        pending.append("missingNewRate")

    def load(score, now, group):
        used, active = cal.active_resources(indexed, score, now)
        # Keep the whole TB1 partition separate from the measured simultaneous
        # slices. They describe the same lane and must not be added twice.
        service, unresolved = court(rows, now, rate if demand and now <= demand["lastHard"] else None)
        external = _sum(body["existingMass"][:2], group[:2], service[:2])
        total = _sum(external, used[:2])
        protected = _sum(external, profile["partition"][:2])
        return dict(blue=score, daa=now, active=active, resources=used, combinedMass=total,
                    courtEnvelope=service, unresolvedCourt=unresolved,
                    excess=[max(0, n-room.LIMIT) for n in total],
                    partitionExcess=[max(0, n-room.LIMIT) for n in protected])

    current = load(blue, daa, body["paidGroupMass"])
    # The candidate group is not repeated. Current non-coinbase traffic is
    # only a sensitivity case at PANEL. Do not convert a Blue distance to DAA.
    # Check starts, since exits cannot increase simultaneous use.
    changes = {start} | {lo for _, windows in indexed.values() for lo, _, _ in windows if start < lo < stop}
    future = [load(panel, at, (0, 0)) for at in sorted(changes)]
    return dict(assignment=key.hex(), traffic=body, current=current, panelWithSameTraffic=future,
                panelUntilExclusive=stop, existingCourtEnvelope=prior, unresolvedCourt=pending,
                quotedCourtRate=rate,
                storageExcess=max(0, body["existingMass"][2]+body["paidGroupMass"][2]-room.LIMIT),
                tb1PartitionFits=cal.fits(profile, indexed.values(), blue, daa),
                protectedMassConfirmed=False, nativeAdmissionConfirmed=False,
                signingAuthorized=False, paidJobHeld=True)


def observe_paid_overlap(clients, expected, profile, model, *, registration):
    """Read the proof and templates on the same fleet as the unsigned first EXEC quote."""
    require(isinstance(registration, dict), "unsigned first EXEC quote required")
    review = observe_first_exec(clients, expected, profile, model, registration=registration)
    point = review["point"]
    policy = cal.g.preview.inputs()[2]

    def sample(peer, pin):
        check = (pin, point, review["parents"])
        require(same(_pin(peer, profile), check), "changed paid reader")
        rows = read_committed_court_rows(peer, dict(point, parentStateRoot=point["palwCommitment"]))

        def template():
            root = post_root(peer, dict(point, **profile), pin["importEpoch"])
            reply = peer.call("getBlockTemplate", dict(payAddress=ADDRESS, extraData=[]))
            candidate = candidate_from_reply(reply, point, root, dict(point, parents=review["parents"]))
            require(candidate["blue"] == registration["candidateBlue"]
                    and candidate["daa"] == registration["candidateDaa"], "changed paid candidate")
            return candidate, traffic(reply["block"], registration)

        candidate, costs = template()
        result = pressure(policy, rows, review["stateParent"], registration, costs)
        require(same(template(), (candidate, costs)) and same(_pin(peer, profile), check),
                "changed template, parent or import epoch")
        return dict(candidate=candidate, **result)

    with ThreadPoolExecutor(max_workers=4) as pool:
        reports = list(pool.map(sample, clients, expected))
    require(all(same(row, reports[0]) for row in reports), "different paid overlap observations")
    return dict(review, overlap=reports[0], paidJobHeld=True)
