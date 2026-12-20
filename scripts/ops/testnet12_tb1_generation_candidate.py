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
CONTEXT = bytes.fromhex(tb.GENESIS + tb.PUBLIC_T12_RECOVERY + tb.ADOPTED_STAGE_POLICY_ID)
SUITE = tb.hash_bytes("MISAKA/TB1/testnet12/generation/suite/v1",
                      CONTEXT + b"AL-VSS/p521/4/1/ML-DSA-87/ML-KEM-768/AES-256-GCM/SHA3-512/SHAKE256").hex()
EXEC = tb.hash_bytes("MISAKA/TB1/testnet12/generation/EXEC/v1",
                     CONTEXT + bytes.fromhex(SUITE) + b"MOE3/FOW1/unique-ticket/short-freeze").hex()


def storage(maximum):
    base = tb.public_evidence_bytes(tb.uint(maximum, 32))["ROLE"]
    limit = 1 << 20
    total = base + gen.DECISION_BYTES
    return dict(candidates=maximum, publicEvidence=base, decision=gen.DECISION_BYTES, index=207,
                roleBytes=total, free=limit-total, indexedBytes=total+207, indexedFree=limit-total-207)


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


def service_horizon(start, generations):
    """G1 trial only. Bounds on the next funded duty, never a grant."""
    gen.require(tb.uint(generations) > 0, "empty duty horizon")
    end = tb.uint(tb.uint(start) + generations * 368)
    return end, tb.uint(end + 144)


def plan(identity, activation, anchor, blue, daa, initial, successor, windows, *, indexed):
    """Use explicit trial windows only. Existing acceptance contracts are out of scope."""
    return unsigned_trial(identity, activation, anchor, blue, daa, initial, successor, windows,
                          indexed=indexed, service=368, successor_windows=windows)


def unsigned_trial(identity, activation, anchor, blue, daa, initial, successor, windows, *, indexed, service, successor_windows):
    """Offline envelope only. The Holder plan keeps its separate fixed service."""
    gen.require(16 < tb.uint(service) <= 368 and tb.uint(daa)+service*7+144 < 2**64, "outside unsigned service search")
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
    terms = dict(next_suite=SUITE, next_schedule=gen.rule_id(rules), service_from_daa=daa+service,
                 service_until_exclusive=daa+2*service, evidence_until_exclusive=daa+2*service+144,
                 exposure_sompi=review.EXPOSURE, max_candidates=MAXIMUM)
    raw = bytes.fromhex(SUITE+terms["next_schedule"]) + struct.pack(
        "<4QI", daa+service, daa+2*service, daa+2*service+144, review.EXPOSURE, MAXIMUM)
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
    report = gen.prepare_review(proposal, terms, rules, identity, indexed=indexed)
    service_end, evidence_end = daa+7*service, daa+7*service+144
    return dict(report, generationSevenServiceEnd=service_end, generationSevenEvidenceEnd=evidence_end,
                status="UNADOPTED_CANDIDATE", suite=SUITE, execPolicy=EXEC, panelPolicy=review.PANEL,
                rolePolicy=role, roleTermsSha256=sha256(raw).hexdigest(), initialQuorum=3, predecessor=tb.PREDECESSOR,
                validFromDaa=daa, deadlineExclusiveDaa=daa+16, generationFourServiceEnd=daa+4*service,
                generationFourEvidenceEnd=daa+4*service+144, exposureSompi=review.EXPOSURE,
                requiredBindings=binding_plan(report["dutyAssignment"], bindings), storage=storage(MAXIMUM))


def preflight(identity, trial, *, indexed):
    """Replay the isolated S2 clock before Holder preparation, without signing.

    No occupancy or foreign reservations are inferred from this synthetic
    clock. Observed public branches and the actual acceptance parent still
    need independent checks. No phase can borrow a different signed opening.
    """
    from testnet12_tb1_generation_calendar import mixed_role_delays
    report = plan(identity, **trial, indexed=indexed)
    parent = dict(block=trial["anchor"], blue=trial["blue"], daa=trial["daa"])
    child = dict(parent=parent["block"], blue=tb.uint(parent["blue"]+1), daa=parent["daa"])
    history = dict(snapshot=dict(parent=parent, child=child, rows={}),
                   steps=[[1, 0, False], [1, 1, False]])
    result = mixed_role_delays(history, trial, identity, indexed=indexed)
    report["isolatedAlternatingClock"] = dict(
        completedOrigins=result["completedOrigins"], checkedPatterns=len(result["checks"]),
        fitsBothPhases=result["allPatternsChecked"] and result["completedOrigins"] == [0, 1],
        nativeAdmissionConfirmed=False, publicTimingConfirmed=False)
    return report


def main():
    import argparse
    from pathlib import Path
    import testnet12_tb1_rc3 as rc
    from testnet12_mad2_payments import canonical, document, private_directory, retained
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("original", "profile", "release", "trial"):
        parser.add_argument("--"+key, type=Path, required=True)
    parser.add_argument("--out", type=Path, help="retain an immutable unsigned report in a private directory")
    args = parser.parse_args()
    raw = args.profile.read_bytes()
    identity, stage = rc.pins(args.original.read_bytes(), raw, args.release.read_bytes())
    trial = document(args.trial.read_bytes())
    tb.fields(trial, "activation anchor blue daa initial successor windows")
    gen.require(tb.uint(trial["activation"]) > stage["activation_daa"], "requires independent Fence")
    indexed = document(raw)["palw_common_duty"].get("common_role_release_v2") is not None
    raw = canonical(preflight(identity, trial, indexed=indexed))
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
    from smol_admission_carriers import CONSENT_FEE_INPUT, point
    from testnet12_tb1_isolated_holders import BINDING_LIMIT
    _, roster, funding, _ = review.sources()
    rows = funding['transactions']
    seats = report['requiredBindings']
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
    start = report['validFromDaa']
    end = tb.uint(start+tb.uint(service)*7)
    gen.require((end, end+144) == (report['generationSevenServiceEnd'], report['generationSevenEvidenceEnd'])
                and report['storage']['indexedFree'] >= 0, 'invalid duty or storage horizon')
    return dict(referenceOnly=True, initialQuorum=report['initialQuorum'], bindings=seats,
                recoveryCapSompi=fees['recovery']['feeCapSompi'], openingCapSompi=funding['totalFeeCapSompi'],
                storage=report['storage'], keyBoundAssignment=report['keyBoundAssignment'],
                dutyFloor=dict(maximum_successor_generations=6, maximum_bindings=6,
                               maximum_service_until_daa=end, maximum_evidence_until_daa=end+144,
                               maximum_signed_bytes=6*BINDING_LIMIT, maximum_retained_bytes=12*BINDING_LIMIT,
                               maximum_role_exposure_sompi=report['exposureSompi']),
                recurringFeeQuoteSompi=None, payerVerified=False, archiveVerified=False,
                selectedSourcesVerified=False, paymentAuthorized=False, signingAuthorized=False)
