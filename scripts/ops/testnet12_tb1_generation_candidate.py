"""Proposed T12 generation commitments and *unsigned* seat work list.

No authority, envelope, signed transaction or signable request is exported.
A caller must supply both schedules, the Fence and the proposed anchor.
"""
from hashlib import sha256
import struct

import testnet12_tb1_generation as gen

tb = gen.tb
review = gen.preview
MAXIMUM = 3300
CONTEXT, SUITE, EXEC = tb.G1_CONTEXT, tb.G1_SUITE, tb.G1_EXEC


def storage(maximum):
    base = tb.public_evidence_bytes(tb.uint(maximum, 32))["ROLE"]
    limit = 1 << 20
    total = base + gen.DECISION_BYTES
    return dict(candidates=maximum, publicEvidence=base, decision=gen.DECISION_BYTES, index=207,
                roleBytes=total, free=limit-total, indexedBytes=total+207, indexedFree=limit-total-207)


def booking_capacity(peak):
    """Unsigned sizing only. Include the entire framed row and prior obligations."""
    gen.require(type(peak) is int and 0 < peak < 1 << 64, "invalid peak booking bytes")
    def free(n):
        return storage(n)["indexedFree"] - gen.RESTART_BYTES - peak

    # Search only within the existing candidate ceiling. No changes to signed terms.
    lo, hi = 0, MAXIMUM + 1
    while hi - lo > 1:
        mid = (lo + hi) // 2
        if free(mid) >= 0:
            lo = mid
        else:
            hi = mid
    return dict(peakBytes=peak, restartBytes=gen.RESTART_BYTES, freeAtConfiguredLimit=free(MAXIMUM),
                storageCeiling=lo or None, configuredLimit=MAXIMUM, admissionVerified=False)


def binding_plan(assignment, bindings):
    """Commit each KEY02 body separately from the keyset fixed before recovery."""
    from testnet12_mad2_first_preflight import network_domain
    _, _, funding, owners = review.sources()
    fees = {row["stage"]: row for row in funding["transactions"]}
    custody = {row["bondIndex"]: row for row in owners["candidates"]}
    root = review.E.parent / "testnet12-tb1-successor-public"
    jobs = []
    for seat, binding in enumerate(bindings):
        bond = binding["index"]
        owner = custody[bond]
        fee = fees[f"bond-{bond}"]
        material = review.read(root/f"bond-{bond}.json")
        identity = tb.digest(binding["operator"], 64) + tb.digest(binding["transactionId"], 64) + struct.pack("<I", bond)
        network = tb.digest(network_domain(tb.GENESIS), 64)
        keys = tb.digest(material["signingKeyHex"], 2592) + b"".join(
            tb.digest(c["commitment"], 64) for c in material["channels"])
        gen.require(binding["seat"] == seat and tb.hash_bytes("MISAKA/TB1/successor-duty-keys/v1",
                    network + bytes([seat]) + identity + keys).hex() == binding["keyCommitment"], "seat key mismatch")
        body = network + tb.digest(assignment, 64) + identity + bytes([seat]) + keys
        split = owner["ownerCustodian"] != owner["roleCustodian"]
        jobs.append(dict(seat=seat, bond=bond, operator=binding["operator"], commitment=binding["keyCommitment"],
                         splitOwner=split, bindingBodySha256=sha256(body).hexdigest(),
                         bindingBodyBytes=len(body), feeCapSompi=fee["feeCapSompi"],
                         feeOutpoint=fee["outpoint"], requiredPacket="TB1KEY02",
                         possessionTransfer="TB1KPF01" if split else None))
    gen.require(len(jobs) == len({r["feeOutpoint"] for r in jobs}) == 4, "missing or duplicated initial assignment")
    return jobs


def service_horizon(start, generations, service=368):
    """The old trial omitted the span and used 368. This is never a grant."""
    gen.require(tb.uint(generations) > 0 and 16 < tb.uint(service) <= 368, "invalid duty horizon")
    end = tb.uint(tb.uint(start) + generations * service)
    return end, tb.uint(end + 144)


def role_terms(daa, service, rule_id):
    """The same finite successor commitment must back the Holder horizon."""
    start, _ = service_horizon(daa, 1, service)
    end, evidence = service_horizon(daa, 2, service)
    terms = dict(next_suite=SUITE, next_schedule=rule_id, service_from_daa=start,
                 service_until_exclusive=end, evidence_until_exclusive=evidence,
                 exposure_sompi=review.EXPOSURE, max_candidates=MAXIMUM)
    raw = bytes.fromhex(SUITE) + tb.digest(rule_id, 64) + struct.pack(
        "<4QI", start, end, evidence, review.EXPOSURE, MAXIMUM)
    return terms, raw


def reference_funding(seats):
    from smol_admission_carriers import CONSENT_FEE_INPUT, point
    _, roster, funding, _ = review.sources()
    rows = funding['transactions']
    excluded = {point(s) for s in roster['seats']} | {CONSENT_FEE_INPUT}
    fees = {row['stage']: row for row in rows}
    gen.require(funding['genesis'] == tb.GENESIS and len(rows) == len(fees) == len({r['outpoint'] for r in rows}) == 5
                and 'recovery' in fees and len(seats) == len({s['bond'] for s in seats}) == 4
                and all(r['outpoint'] not in excluded and 0 < tb.uint(r['feeCapSompi']) <= tb.uint(r['amountSompi'])
                        for r in rows) and sum(r['feeCapSompi'] for r in rows) == funding['totalFeeCapSompi'],
                'invalid reference recovery funding')
    for seat in seats:
        row = fees.get(f"bond-{seat['bond']}")
        gen.require(row and (seat['feeOutpoint'], seat['feeCapSompi']) == (row['outpoint'], row['feeCapSompi']),
                    'different seat funding')
    return funding, fees


def opening_fees(estimate, jobs):
    """One input and one change per control. These are reference caps only."""
    funding, by_stage = reference_funding(jobs)
    fees = estimate["feesSompi"]
    cap = by_stage["recovery"]["feeCapSompi"]
    total = tb.uint(funding["totalFeeCapSompi"])
    key_fee = tb.uint(fees["perKeyBinding"])
    # unsigned_carrier requires positive change on each independent input.
    # The sum of the five caps cannot make an underfunded seat spendable.
    def fits(label):
        recovery = tb.uint(fees["recovery"][label])
        amount = tb.uint(fees["total"][label])
        gen.require(recovery >= tb.CONTROL_FLOOR and amount == recovery + len(jobs)*key_fee,
                    "inconsistent initial fee caps or totals")
        return recovery <= cap and recovery < by_stage["recovery"]["amountSompi"] and amount <= total

    gen.require(tb.uint(fees["keyBindings"]) == len(jobs) == 4 and key_fee >= tb.CONTROL_FLOOR
                and all(key_fee <= tb.uint(job["feeCapSompi"])
                        and key_fee < by_stage[f"bond-{job['bond']}"]["amountSompi"] for job in jobs)
                and fits("threeSignatures"), "initial quorum or binding exceeds the reference fee caps or leaves no change")
    return dict(recoveryCapSompi=cap, totalCapSompi=total, referenceOnly=True,
                fourSignaturesFit=fits("fourSignatures"),
                recurringFeeQuoteSompi=None, selectedSourcesVerified=False)


def plan(identity, activation, anchor, blue, daa, initial, successor, windows, *, indexed):
    """Legacy clock search has a fixed service and the same windows for both schedules."""
    return unsigned_trial(identity, activation, anchor, blue, daa, initial, successor, windows,
                          indexed=indexed, service=368, successor_windows=windows)


def unsigned_trial(identity, activation, anchor, blue, daa, initial, successor, windows, *, indexed, service,
                   successor_windows, opening=None):
    """Offline envelope only. The trial never grants authority to a Holder."""
    service_end, evidence_end = service_horizon(daa, 7, service)
    gen.require(identity["genesis"] == tb.GENESIS and tb.uint(activation) <= tb.uint(daa)
                and activation > review.RULES["commonRolesActivationDaa"] and tb.uint(blue)
                and any(tb.digest(anchor, 64)) and type(indexed) is bool, "wrong candidate boundary")
    _, bindings, _, _ = review.inputs()
    baseline = review.window_rounds()
    for name, (lo, hi) in zip(gen.PURPOSES*2, windows+successor_windows, strict=True):
        ref = baseline[name]
        gen.require(tb.uint(hi) <= ref["deadlineExclusiveDaa"] and
                    hi-tb.uint(lo) == ref["deadlineExclusiveDaa"]-ref["releaseFromDaa"], "changed trial window width or later expiry")
    rules = dict(prior_params=identity["params"], prior_schedule=identity["schedule"],
                 genesis=tb.GENESIS, activation_daa=activation, blue_after_result=successor,
                 daa_after_start=successor_windows, max_shift=15)
    terms, raw = role_terms(daa, service, gen.rule_id(rules))
    role = tb.hash_bytes("MISAKA/TB1/common-role/terms/v1", raw).hex()
    rounds = {k: dict(vssAndFreezeBlue=[blue+tb.uint(n) for n in cuts], freezePolicy=policy,
                      releaseFromDaa=daa+lo, deadlineExclusiveDaa=daa+hi)
              for k, cuts, policy, (lo, hi) in zip(gen.PURPOSES, initial, (EXEC, review.PANEL, role),
                                                 windows, strict=True)}
    gen.require(all(cuts[0] > 4 for cuts in initial), "no fresh custody interval")
    seats = [{k: row[k] for k in ("operator", "transactionId", "index")} for row in bindings]
    proposal = dict(ruleset=dict(review.RULES), stableAnchor=anchor, validFromDaa=daa, deadlineExclusiveDaa=daa+16,
                    suite=SUITE, seats=seats, rounds=rounds, serviceFromDaa=daa+16, serviceUntilExclusive=daa+service,
                    evidenceUntilExclusive=daa+service+144, exposureSompi=review.EXPOSURE, maxCandidates=MAXIMUM)
    report = gen.prepare_review(proposal, terms, rules, identity, indexed=indexed, opening=opening)
    jobs = binding_plan(report["dutyAssignment"], bindings)
    return dict(report, generationSevenServiceEnd=service_end, generationSevenEvidenceEnd=evidence_end,
                status="UNADOPTED_CANDIDATE", suite=SUITE, execPolicy=EXEC, panelPolicy=review.PANEL,
                rolePolicy=role, roleTermsSha256=sha256(raw).hexdigest(), initialQuorum=3, predecessor=tb.PREDECESSOR,
                validFromDaa=daa, deadlineExclusiveDaa=daa+16, generationFourServiceEnd=daa+4*service,
                generationFourEvidenceEnd=daa+4*service+144, exposureSompi=review.EXPOSURE,
                requiredBindings=jobs, initialFunding=opening_fees(report["initialFeeEstimate"], jobs), storage=storage(MAXIMUM))


def preflight(identity, trial, *, indexed, opening=None):
    """Replay the isolated S2 clock before Holder preparation, without signing.

    No occupancy or foreign reservations are inferred from this synthetic
    clock. Observed public branches and the actual acceptance parent still
    need independent checks. No phase can borrow a different signed opening.
    """
    from testnet12_tb1_generation_calendar import mixed_role_delays
    fields = "activation anchor blue daa initial successor windows"
    if "service" in trial or "successor_windows" in trial:
        tb.fields(trial, fields + " service successor_windows")
        gen.require(isinstance(trial["successor_windows"], list), "invalid successor windows")
        spec = trial
    else:
        tb.fields(trial, fields)
        spec = dict(trial, service=368, successor_windows=trial["windows"])
    report = unsigned_trial(identity, **spec, indexed=indexed, opening=opening)
    parent = dict(block=trial["anchor"], blue=trial["blue"], daa=trial["daa"])
    child = dict(parent=parent["block"], blue=tb.uint(parent["blue"]+1), daa=parent["daa"])
    history = dict(snapshot=dict(parent=parent, child=child, rows={}),
                   steps=[[1, 0, False], [1, 1, False]])
    result = mixed_role_delays(history, spec, identity, indexed=indexed)
    report["isolatedAlternatingClock"] = dict(
        completedOrigins=result["completedOrigins"], checkedPatterns=len(result["checks"]),
        fitsBothPhases=result["allPatternsChecked"] and result["completedOrigins"] == [0, 1],
        nativeAdmissionConfirmed=False, publicTimingConfirmed=False)
    return report


def main(argv=None):
    import argparse
    from pathlib import Path
    import testnet12_tb1_rc3 as rc
    from testnet12_mad2_payments import canonical, document, private_directory, retained
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    for key in ("original", "profile", "release", "trial"):
        parser.add_argument("--"+key, type=Path, required=True)
    parser.add_argument("--out", type=Path, help="retain an immutable unsigned report in a private directory")
    parser.add_argument("--opening", type=Path, help="compare a 400-byte candidate after ROLE result, without admission")
    parser.add_argument("--role-result-blue", type=int)
    parser.add_argument("--shift", type=int)
    parser.add_argument("--peak-booking-bytes", type=int,
                        help="diagnostic total including row framing and retained bookings, excluding restart and index")
    args = parser.parse_args(argv)
    opening = None
    if any(x is not None for x in (args.opening, args.role_result_blue, args.shift)):
        if None in (args.opening, args.role_result_blue, args.shift):
            parser.error("--opening, --role-result-blue and --shift must be supplied together")
        with args.opening.open("rb") as file:
            opening = (file.read(401), args.role_result_blue, args.shift)
    raw = args.profile.read_bytes()
    identity, stage = rc.pins(args.original.read_bytes(), raw, args.release.read_bytes())
    trial = document(args.trial.read_bytes())
    gen.require(tb.uint(trial["activation"]) > stage["activation_daa"], "requires independent Fence")
    indexed = document(raw)["palw_common_duty"].get("common_role_release_v2") is not None
    report = preflight(identity, trial, indexed=indexed, opening=opening)
    if args.peak_booking_bytes is not None:
        report["bookingCapacityEstimate"] = booking_capacity(args.peak_booking_bytes)
    raw = canonical(report)
    if args.out:
        path = args.out.absolute()
        private_directory(path.parent)
        retained(path, raw)
    else:
        print(raw.decode())


if __name__ == "__main__":
    main()


def opening_requirements(report, service):
    """Retained Testnet reference only. These outpoints never fund the private exercise."""
    from testnet12_tb1_isolated_holders import BINDING_LIMIT
    seats = report['requiredBindings']
    funding, fees = reference_funding(seats)
    end, evidence = service_horizon(report['validFromDaa'], 7, service)
    gen.require((end, evidence) == (report['generationSevenServiceEnd'], report['generationSevenEvidenceEnd'])
                and report['storage']['indexedFree'] >= 0, 'invalid duty or storage horizon')
    return dict(referenceOnly=True, initialQuorum=report['initialQuorum'], bindings=seats,
                recoveryCapSompi=fees['recovery']['feeCapSompi'], openingCapSompi=funding['totalFeeCapSompi'],
                storage=report['storage'], keyBoundAssignment=report['keyBoundAssignment'],
                dutyFloor=dict(maximum_successor_generations=6, maximum_bindings=6,
                               maximum_service_until_daa=end, maximum_evidence_until_daa=evidence,
                               maximum_signed_bytes=6*BINDING_LIMIT, maximum_retained_bytes=12*BINDING_LIMIT,
                               maximum_role_exposure_sompi=report['exposureSompi']),
                recurringFeeQuoteSompi=None, payerVerified=False, archiveVerified=False,
                selectedSourcesVerified=False, paymentAuthorized=False, signingAuthorized=False)
