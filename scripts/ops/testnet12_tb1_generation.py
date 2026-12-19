"""Unsigned RFC-0006 §9.2 preflight and historical timing replay.

No preset, signing, activation or request export. Capacity and Court on the
selected parent are decided by the node. Replay uses the first opening only.
"""
from collections import Counter
import struct

import testnet12_tb1_native_preview as preview
from testnet12_tb1_rc3_room import repeat_scores, intake, stage_rates
from testnet12_public_fence_preflight import require

tb = preview.recovery
PURPOSES = ("EXEC", "PANEL", "ROLE")
DECISION_BYTES = 1 + 4 + 8 + 64 + 4 + 3 * 64 + 1 + 400


def rule_id(rules):
    tb.fields(rules, "prior_params prior_schedule genesis activation_daa blue_after_result daa_after_start max_shift")
    cuts, windows = rules["blue_after_result"], rules["daa_after_start"]
    require(len(cuts) == len(windows) == 3 and tb.uint(rules["max_shift"], 8) <= 15
            and all(len(row) == 6 and row[0] >= 8 and all(a < b for a, b in zip(row, row[1:])) for row in cuts)
            and cuts[0][-1] >= max(cuts[0][4], cuts[1][4])+2 and cuts[0][-1]+9 <= cuts[1][-1] < cuts[2][-1]
            and all(len(row) == 2 and 0 < row[0] < row[1] for row in windows)
            and windows[0][1] <= windows[1][0] and windows[1][1] <= windows[2][0], "invalid generation envelope")
    prior = tb.digest(rules["prior_params"], 32) + tb.digest(rules["prior_schedule"], 32) + tb.digest(rules["genesis"], 64)
    values = [rules["activation_daa"], *(n for row in cuts+windows for n in row)]
    wire = prior + struct.pack("<25QB", *map(tb.uint, values), rules["max_shift"])
    return tb.hash_bytes("MISAKA/TB1/selected-generation/rules/v1", wire).hex()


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
    minimum = tb.public_evidence_bytes(maximum)["ROLE"] + DECISION_BYTES + 207*indexed
    limit = profile["phases"]["ROLE"][8][5]
    require(minimum <= limit, "generation evidence exceeds ROLE reservation")
    raw = tb.digest(terms["next_suite"], 64) + tb.digest(terms["next_schedule"], 64) + struct.pack(
        "<4QI", start, end, evidence, exposure, maximum)
    require(tb.hash_bytes("MISAKA/TB1/common-role/terms/v1", raw).hex() == proposal["rounds"]["ROLE"]["freezePolicy"],
            "wrong initial ROLE commitment")
    return dict(ruleId=terms["next_schedule"], roleBytes=minimum, remainingBytes=limit-minimum,
                previewOnly=True, signingAuthorized=False, submitted=False)


def replay(rows, occupied, initial, service, rules, profile, width):
    """Keep each origin through four generations. Do not try a second edge after a missed cut."""
    rule_id(rules)
    # role_room uses the same relative release floor for the incoming
    # activation bound. Do not project a different first release profile.
    require(min(r["releaseFromDaa"] for r in initial.values()) == rules["daa_after_start"][0][0],
            "different initial release floor")
    trace, steps, _ = repeat_scores(rows, service, 4)
    require(len(occupied) == len(steps) and all(type(x) is bool for x in occupied)
            and rules["daa_after_start"][2][1] <= service, "wrong occupancy or service")
    rates = {key: stage_rates(profile["phases"][key]) for key in PURPOSES}
    index = {row[1]: i for i, row in enumerate(trace)}
    failures = [Counter() for _ in range(4)]
    for origin in range(len(steps)):
        blue, daa = trace[origin][1:3]
        busy = {j-origin for j in range(origin, len(trace)) if occupied[(j-1) % len(steps)]}
        plan = initial
        for g, outcome in enumerate(failures):
            positions = [index.get(blue+x) for row in plan.values() for x in row["vssAndFreezeBlue"]]
            if any(j is None or trace[j][2]-daa > (g+1)*service for j in positions):
                outcome["missingCutByServiceEnd"] += 1
                break
            role = plan["ROLE"]
            close = index[blue+role["vssAndFreezeBlue"][-1]]
            pub = tb.earliest_publication(trace, close, daa+role["releaseFromDaa"], daa+role["deadlineExclusiveDaa"],
                                          len(trace), occupied={origin+j for j in busy})
            if pub is None:
                outcome["noRolePublication"] += 1
                break
            result_blue = trace[pub][1]-blue
            next_plan = {purpose: dict(vssAndFreezeBlue=[result_blue+x for x in cuts],
                                       releaseFromDaa=(g+1)*service+window[0],
                                       deadlineExclusiveDaa=(g+1)*service+window[1])
                         for purpose, cuts, window in zip(PURPOSES, rules["blue_after_result"], rules["daa_after_start"])}
            def first(rounds):
                return min(r["vssAndFreezeBlue"][0] for r in rounds.values())
            stats = Counter()
            status = intake(trace, origin, {}, plan, stats, rates, width, handover=(first(next_plan)-first(plan), service),
                            generation=g, parent_carriage=False, occupied=busy, local_packets=True)
            if status != "timingOnly" or not stats["fits_independentMaxima"]:
                outcome[status if status != "timingOnly" else "insufficientStageSlots"] += 1
                break
            outcome["timingAndSlots"] += 1
            plan = next_plan
    return dict(phases=len(steps), outcomes=[dict(row) for row in failures], firstCandidateOnly=True, accepted=False)
