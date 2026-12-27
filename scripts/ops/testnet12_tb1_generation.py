"""Unsigned RFC-0006 §9.2 preflight and historical timing replay.

No preset, signing, activation or request export. Capacity and Court on the
selected parent are decided by the node. Replay uses the first opening only.
"""
from collections import Counter
import struct

import testnet12_tb1_native_preview as preview
from testnet12_tb1_cut_bodies import role_publication
from testnet12_tb1_rc3_room import repeat_scores, intake, stage_rates
from testnet12_public_fence_preflight import require

rule_id = preview.recovery.generation_rule_id
tb = preview.recovery
PURPOSES = ("EXEC", "PANEL", "ROLE")
DECISION_BYTES = 1 + 4 + 8 + 64 + 4 + 3 * 64 + 1 + 400


# Native TB1RST01 row and table/key/value framing.
RESTART_BYTES = 1 + 4 + 8 + 64 + 4 + 5 * 64 + 6 * 8 + 1


def review(proposal, terms, rules, identity, profile, *, indexed):
    """Refuse an old contract, a different network or a release row that no longer fits."""
    tb.fields(terms, "next_suite next_schedule service_from_daa service_until_exclusive evidence_until_exclusive exposure_sompi max_candidates")
    require(identity["genesis"] == tb.GENESIS == rules["genesis"] and rules["prior_params"] == identity["params"]
            and rules["prior_schedule"] == identity["schedule"] and rules["activation_daa"] <= proposal["validFromDaa"]
            and tb.recovery_ruleset(proposal["ruleset"]).hex() == tb.PUBLIC_T12_RECOVERY
            and terms["next_schedule"] == rule_id(rules) and terms["next_suite"] == proposal["suite"],
            "wrong predecessor, activation or generation commitment")
    start, end, evidence, exposure = (tb.uint(terms[k]) for k in (
        "service_from_daa", "service_until_exclusive", "evidence_until_exclusive", "exposure_sompi"))
    maximum = tb.uint(terms["max_candidates"], 32)
    require(type(indexed) is bool and maximum >= 4 and exposure and proposal["rounds"]["ROLE"]["deadlineExclusiveDaa"] <= start
            and start < end <= evidence and evidence+end-start < 2**64 and rules["daa_after_start"][2][1] <= end-start,
            "invalid generation duty window")
    tb.reviewed_stage_policy(profile, tb.ADOPTED_STAGE_POLICY_ID, maximum)
    tb.check_public_carriers(profile, proposal)
    tb.check_public_carriers(profile, dict(rounds={
        p: dict(vssAndFreezeBlue=cuts) for p, cuts in zip(PURPOSES, rules["blue_after_result"], strict=True)
    }))
    minimum = tb.public_evidence_bytes(maximum)["ROLE"] + DECISION_BYTES + 207*indexed + RESTART_BYTES*("restart" in rules)
    if rules.get("candidate_intent", False):
        minimum += 2 * (1 + 4 + 8 + 64 + 4) + 4 + maximum * (132 + 4 * 64 + 1) + 4 * 64
    limit = profile["phases"]["ROLE"][8][5]
    require(minimum <= limit, "generation evidence exceeds ROLE reservation")
    raw = tb.digest(terms["next_suite"], 64) + tb.digest(terms["next_schedule"], 64) + struct.pack(
        "<4QI", start, end, evidence, exposure, maximum)
    require(tb.hash_bytes("MISAKA/TB1/common-role/terms/v1", raw).hex() == proposal["rounds"]["ROLE"]["freezePolicy"],
            "wrong initial ROLE commitment")
    return dict(ruleId=terms["next_schedule"], roleBytes=minimum, remainingBytes=limit-minimum,
                previewOnly=True, signingAuthorized=False, submitted=False)


def replay(rows, occupied, initial, service, rules, profile, width, *, calendar=None, header_deltas_ms=None, generations=6, role_result_lag=0,
           origins=None, report_origins=False, time_review=None, explain_cuts=False):
    """Keep each origin through the requested handovers. Do not try a second edge after a missed cut."""
    rule_id(rules)
    trace, steps, _ = repeat_scores(rows, service, generations)
    lags = role_result_lag if isinstance(role_result_lag, list) else [role_result_lag] * generations
    require(len(lags) == generations and generations > 0 and all(type(x) is int and x >= 0 for x in lags),
            "invalid per-generation ROLE lag")
    require(len(occupied) == len(steps) and all(type(x) is bool for x in occupied)
            and rules["daa_after_start"][2][1] <= service, "wrong occupancy or service")
    margins = []
    if time_review is not None:
        require(header_deltas_ms is not None and all(type(v) is int and v >= 0 for v in header_deltas_ms),
                "nonnegative header intervals required for timing")
    if header_deltas_ms is not None:
        # Reuse signed header differences solely for measurement. Never use
        # elapsed time to select a shift, grant admission or extend a duty.
        require(len(header_deltas_ms) == len(steps) and all(type(t) is int for t in header_deltas_ms),
                "missing header deltas")
        elapsed = 0
        for j in range(1, len(trace)):
            elapsed += header_deltas_ms[(j-1) % len(steps)]
            trace[j] = (*trace[j][:3], elapsed)
    rates = {key: stage_rates(profile["phases"][key]) for key in PURPOSES}
    index = {row[1]: i for i, row in enumerate(trace)}
    failures = [Counter() for _ in range(generations)]
    missed = [Counter() for _ in failures]
    selected = range(len(steps)) if origins is None else sorted(origins)
    require(all(type(x) is int and 0 <= x < len(steps) for x in selected) and len(set(selected)) == len(selected),
            "invalid replay origins")
    completed = []
    for origin in selected:
        blue, daa = trace[origin][1:3]
        busy = {j-origin for j in range(origin, len(trace)) if occupied[(j-1) % len(steps)]}
        plan = initial
        available = []
        if calendar is not None and not calendar.open(rows, origin, plan, service):
            failures[0]["initialCapacity"] += 1
            continue
        for g, outcome in enumerate(failures):
            # Record one earliest failed prerequisite per origin. Shared cuts
            # are attributed in the fixed purpose order. Never round up to a child.
            bad = []
            for name in PURPOSES:
                for stage, x in enumerate(plan[name]["vssAndFreezeBlue"]):
                    j = index.get(blue+x)
                    if j is None:
                        reason = "blueSkipped" if blue+x <= trace[-1][1] else "shortTrace"
                    elif trace[j][2]-daa > (g+1)*service:
                        reason = "pastService"
                    else:
                        continue
                    bad.append((x, name, stage, reason))
            if bad:
                if explain_cuts:
                    _, name, stage, reason = min(bad, key=lambda row: row[0])
                    missed[g][f"{name}.{stage}.{reason}"] += 1
                outcome["missingCutByServiceEnd"] += 1
                break
            role = plan["ROLE"]
            close = index[blue+role["vssAndFreezeBlue"][-1]]
            pub = role_publication(trace, close, daa+role["releaseFromDaa"], daa+role["deadlineExclusiveDaa"],
                                   {origin+j for j in busy}, lags[g])
            if pub is None:
                outcome["noRolePublication"] += 1
                break
            result_blue = trace[pub][1]-blue
            next_plan = {purpose: dict(vssAndFreezeBlue=[result_blue+x for x in cuts],
                                       releaseFromDaa=(g+1)*service+window[0],
                                       deadlineExclusiveDaa=(g+1)*service+window[1])
                         for purpose, cuts, window in zip(PURPOSES, rules["blue_after_result"], rules["daa_after_start"])}
            if calendar is not None:
                next_plan = calendar.choose(next_plan, g+1, (result_blue, trace[pub][2]-daa), rules["max_shift"])
                if next_plan is None:
                    outcome["noCapacityShift"] += 1
                    break
            edges = {}
            def first(rounds):
                return min(r["vssAndFreezeBlue"][0] for r in rounds.values())
            stats = Counter()
            status = intake(trace, origin, {}, plan, stats, rates, width, handover=(first(next_plan)-first(plan), service),
                            generation=g, parent_carriage=False, occupied=busy, local_packets=True, edges=edges, role_result_lag=lags[g],
                            incoming_release=min(r["releaseFromDaa"] for r in next_plan.values()),
                            fresh_registration=rules.get("receipt_calendar", False))
            if status != "timingOnly" or not stats["fits_independentMaxima"]:
                outcome[status if status != "timingOnly" else "insufficientStageSlots"] += 1
                break
            if calendar is not None:
                if not calendar.reserve(next_plan, g+1, edges["certificate"]):
                    outcome["certificateCapacity"] += 1
                    break
                if not calendar.reserve(next_plan, g+1, edges["activation"], commit=True):
                    outcome["activationCapacity"] += 1
                    break
            if time_review is not None:
                # No feedback into consensus, phase choice or the retained reservation.
                time_review(origin, g, trace, index, busy, plan, edges["intakeRoom"], width)
            outcome["timingAndSlots"] += 1
            plan = next_plan
            available.append(edges["intakeRoom"])
        if len(available) == generations:
            completed.append(origin)
            if header_deltas_ms is not None:
                margins.append(min(available))
    result = dict(phases=len(steps), outcomes=[dict(row) for row in failures], firstCandidateOnly=True, accepted=False)
    if explain_cuts:
        result["firstMissingCut"] = [dict(row) for row in missed]
    if report_origins or origins is not None:
        result.update(testedPhases=len(selected), completedOrigins=completed)
    if role_result_lag:
        result["roleResultExtraBlocks"] = role_result_lag
    if header_deltas_ms is not None:
        result["fourGenerationMinIntakeMs" if generations == 4 else "minIntakeMs"] = sorted(margins)
    if calendar is not None:
        result.update(reservations=calendar.report())
    return result


def prepare_review(proposal, terms, rules, identity, *, indexed, opening=None):
    """Check the key-bound initial body and its committed successor without choosing a ROLE result.

    Returns public identifiers, sizes and required resources only. The conservative
    single-assignment review cannot certify the eventual parent or its live reservations.
    """
    from hashlib import sha256
    manifest, bindings, profile, _ = preview.inputs()
    seats = [{k: row[k] for k in ("operator", "transactionId", "index")} for row in bindings]
    require(preview.same(proposal["seats"], seats), "different initial operators or bond order")
    old_release = struct.unpack_from("<Q", manifest, 64+4*2592+6*8)[0]
    body = tb.body_for(proposal, old_release)
    tb.reviewed_stage_policy(profile, tb.ADOPTED_STAGE_POLICY_ID, proposal["maxCandidates"])
    result = review(proposal, terms, rules, identity, profile, indexed=indexed)
    duty = tb.public_paid_duty(proposal["ruleset"])
    require(duty is not None, "missing funded Court profile")
    # VSS widths and overlaps are translation invariant for the next generation.
    # Use relative Blue positions and service-relative DAA, never an invented block.
    relative = dict(validFromDaa=0, evidenceUntilExclusive=terms["evidence_until_exclusive"]-terms["service_from_daa"],
                    rounds={p: dict(vssAndFreezeBlue=b, releaseFromDaa=d[0], deadlineExclusiveDaa=d[1])
                            for p, b, d in zip(PURPOSES, rules["blue_after_result"], rules["daa_after_start"], strict=True)})
    def inspect(plan):
        rounds = plan["rounds"]
        require(tb.paid_original_window(rounds, True)["fitsEarliestOriginal"], "no space for a paid Original")
        return dict(capacity=tb.single_assignment_capacity(profile, plan), paidFinal=tb.paid_final_window(rounds, duty))

    loads = tb.capacity_review(proposal, short_freeze=True, authenticated_handover=True)
    minimum = loads["initialCarrierPacking"]["minimumBlocks"]["threeSignatures"]
    require(minimum is not None, "quorum or initial duty key cannot fit")
    tb.joint_ready_reservation(profile, loads)
    bound = body + b"".join(tb.digest(r["keyCommitment"], 64) for r in bindings)
    packet = tb.review_packet(bound, manifest, b"")
    # The first receipt commits the absolute plan. Its ROLE policy separately
    # binds the relative generation rule. Never hash an opening as either ID.
    schedule = tb.hash_bytes("MISAKA/TB1/common-duty/first-schedule/v2", body[248:760])
    require(schedule == body[824:888] and schedule.hex() != result["ruleId"], "wrong first schedule commitment")
    span = terms["service_until_exclusive"] - terms["service_from_daa"]
    if opening is not None:
        result["derivedOpening"] = tb.review_generation_opening(proposal, terms, rules, *opening)
    return dict(result, initial=inspect(proposal), relativeSuccessor=inspect(relative),
                initialScheduleId=schedule.hex(), serviceSpanDaa=span, blueStride=0, daaStride=span,
                blueAfterResult=rules["blue_after_result"], daaAfterStart=rules["daa_after_start"],
                maxShift=rules["max_shift"], nativeAdmissionConfirmed=False, paymentAuthorized=False,
                initialFeeEstimate=dict(sompiPerComputeMass=tb.CONTROL_RATE, floorSompi=tb.CONTROL_FLOOR,
                                        premiumDivisor=tb.CONTROL_PREMIUM_DIVISOR,
                                        feesSompi=loads["initialCarrierPacking"]["feesSompi"]),
                dutyAssignment=tb.hash_bytes(tb.COMMON_RECOVERY_CONTEXT, body).hex(),
                keyBoundAssignment=tb.hash_bytes(tb.KEY_BOUND_RECOVERY_CONTEXT, bound).hex(),
                reviewPacketSha256=sha256(packet).hexdigest(), reviewBytes=len(packet),
                initialMinimumBlocks=minimum, adopted=False,
                diagnosticPolicy=proposal["suite"] == preview.SUITE or proposal["rounds"]["EXEC"]["freezePolicy"] == preview.EXEC)


def main():
    import argparse
    from pathlib import Path
    from testnet12_mad2_payments import canonical, document
    import testnet12_tb1_rc3 as rc

    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("original", "profile", "release", "draft"):
        parser.add_argument("--"+key, type=Path, required=True)
    args = parser.parse_args()
    profile = args.profile.read_bytes()
    identity, stage = rc.pins(args.original.read_bytes(), profile, args.release.read_bytes())
    draft = document(args.draft.read_bytes())
    tb.fields(draft, "proposal terms rules")
    require(tb.uint(draft["rules"]["activation_daa"]) > stage["activation_daa"], "not a separate generation Fence")
    indexed = document(profile)["palw_common_duty"].get("common_role_release_v2") is not None
    print(canonical(prepare_review(**draft, identity=identity, indexed=indexed)).decode())


if __name__ == "__main__":
    main()
