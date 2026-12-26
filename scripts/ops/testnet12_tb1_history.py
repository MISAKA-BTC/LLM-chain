"""Replay relative test windows on agreed selected headers. Never construct a certificate."""
from bisect import bisect_left, bisect_right
from collections import Counter
import gzip
from itertools import groupby, pairwise
import json
from pathlib import Path
import sys

from tb1_common_recovery_request import (ADOPTED_STAGE_POLICY_ID, COMMON_SIGNATURE_BYTES,
                                         PAID_FINAL_CHILDREN, earliest_paid_final, earliest_publication, joint_ready_projection,
                                         public_vss_shapes, reviewed_stage_policy,
                                         original_intake_room, vss_inclusion_windows)
from testnet12_public_fence_preflight import IDENTITY, digest64, require, uint, unique_object
from testnet12_registrant_observation import digest


def samples(inputs, point):
    require(len(inputs) in (3, 4) and len({s["who"]["peer"] for s in inputs}) == len(inputs)
            and all(s["who"]["peer"] and all(s["who"][k] == v for k, v in IDENTITY.items()) for s in inputs)
            and all(s["data"] == inputs[0]["data"] for s in inputs), "inconsistent timing sources")
    rows = inputs[0]["data"]
    require(rows and rows[0][:3] == [point["block"], point["blue"], point["daa"]]
            and all(digest64(h) and uint(b) and uint(d) and uint(t) for h, b, d, t in rows)
            and len(set(x[0] for x in rows)) == len(rows)
            and all(a[1] > b[1] and a[2] >= b[2] for a, b in zip(rows, rows[1:])), "wrong selected trace")
    return rows


def distribution(values):
    if not values:
        return None
    ordered = sorted(values)
    return dict(min=ordered[0], median=ordered[len(values)//2], max=ordered[-1])


def increments(rows):
    changes = [(b[2]-a[2], b[1]-a[1]) for a, b in pairwise(rows)]
    return dict(byDaaAndBlue=[dict(daa=daa, blue=blue, count=n)
                              for (daa, blue), n in sorted(Counter(changes).items())],
                longestUnitBlueRun=max((sum(1 for _ in group) for unit, group in
                                        groupby(changes, key=lambda x: x[1] == 1) if unit), default=0))


def double_blue_preview(shared):
    """Require the native test to hold every non-Blue input fixed."""
    base, wide = shared["paidPreview"], shared["doubleBluePreview"]
    rounds = {name: dict(row, vssAndFreezeBlue=[2 * n for n in row["vssAndFreezeBlue"]])
              for name, row in base["relativeRounds"].items()}
    require(wide == dict(base, relativeRounds=rounds), "double-Blue preview changed other terms")
    return wide


def project(report, inputs, *, stretch_percent=100, paid=False, double_blue=False):
    native = report["native"]
    shared = native["sharedSeats"]
    require(not double_blue or (paid and stretch_percent == 100), "double-Blue requires unscaled paid clocks")
    preview = double_blue_preview(shared) if double_blue else shared["paidPreview" if paid else "preview"]
    point = report["observation"]["point"]
    require(preview["syntheticSchedule"] is True and native["parent"] == point["block"]
            and native["copies"] == len(inputs), "different preview parent or peers")
    recent = samples(inputs, point)
    result = replay_clock(preview, recent, stretch_percent)
    if paid and stretch_percent == 100:
        result["paidBlueScale"] = 2 if double_blue else 1
        result["independentCloseChecks"] = paid_closes(preview, recent, result["complete"])
    return dict(result, peers=len(inputs), traceSha256=digest(recent), first=recent[-1], last=recent[0])


def paid_closes(preview, recent, complete, *, locate=False):
    """Necessary conditions at real closes, even if another exact VSS anchor was missed.

    Use the same complete origins as replay_clock. These counts overlap. Do not
    infer that a registration opened, move a cutoff, or credit an absent close.
    """
    rounds = preview["relativeRounds"]
    ex, panel, role = (rounds[k] for k in ("EXEC", "PANEL", "ROLE"))
    offsets = [r["vssAndFreezeBlue"][5] for r in (ex, panel, role)]
    require(0 < offsets[0] < offsets[1], "PANEL must follow EXEC")
    rows = recent[::-1]
    by_score = {r[1]: i for i, r in enumerate(rows)}
    final_width = preview["paidLimits"]["finalDaa"]
    release, expiry = ex["releaseFromDaa"], ex["deadlineExclusiveDaa"]
    ex_daa, panel_daa, role_daa, distances, final_slack, release_slack = [], [], [], [], [], []
    vote_slack = []
    final_origins = []
    both_before_release = all_exact = room = final = role_ok = 0
    daas = [row[2] for row in rows]
    for _, blue, daa, _ in rows[:complete]:
        a, p, r = (by_score.get(blue + offset) for offset in offsets)
        for pos, scores in ((a, ex_daa), (p, panel_daa), (r, role_daa)):
            if pos is not None:
                scores.append(rows[pos][2] - daa)
        if a is not None:
            # The ordinary CLI opens at EXEC close. PANEL cannot publish
            # before release, even ignoring replay and approval latency.
            final_slack.append(rows[a][2] - daa + final_width - panel["releaseFromDaa"])
        if a is None or p is None:
            continue
        all_exact += r is not None
        distances.append(p - a)
        both_before_release += rows[p][2] < daa + release
        # Earliest freeze is a+4. The last usable freeze is p-5: batch,
        # certificate, observing child and Original all precede PANEL close.
        if p - a >= 9:
            release_slack.append(rows[p-5][2] - daa - release)
            # The worker must see the release on the preceding selected parent.
            vote_slack.append(rows[p-6][2] - daa - release)
        if (rows[a][2] >= daa + release or rows[p][2] >= daa + panel["releaseFromDaa"]
                or original_intake_room(rows, a, p, daa + release, daa + expiry) is None):
            continue
        room += 1
        # Require separate CLI observations for PANEL and G14 approval.
        pub = earliest_publication(rows, p, daa + panel["releaseFromDaa"], daa + panel["deadlineExclusiveDaa"],
                                   bisect_left(daas, daa + panel["deadlineExclusiveDaa"]))
        earliest = earliest_paid_final(rows, pub)
        if earliest is None or daas[earliest] > daas[a] + final_width:
            continue
        final += 1
        if locate:
            final_origins.append(blue)
        if r is not None and daas[r] < daa + role["releaseFromDaa"]:
            role_ok += earliest_publication(rows, r, daa + role["releaseFromDaa"], daa + role["deadlineExclusiveDaa"],
                                            bisect_left(daas, daa + role["deadlineExclusiveDaa"])) is not None
    return dict(completeOrigins=complete, exactExec=len(ex_daa), exactPanel=len(panel_daa),
                exactRole=len(role_daa), exactExecAndPanel=len(distances), allThreeCloses=all_exact,
                execDaaOffset=distribution(ex_daa), panelDaaOffset=distribution(panel_daa),
                roleDaaOffset=distribution(role_daa), execToPanelHeaders=distribution(distances),
                execFinalBeforePanelRelease=sum(v < 0 for v in final_slack),
                signedFinalMinusPanelRelease=distribution(final_slack),
                pairedPanelBeforeExecRelease=both_before_release,
                pairedTooFewHeaders=sum(n < 9 for n in distances),
                lastVoteParentMinusExecRelease=distribution(vote_slack),
                lastFreezeMinusExecRelease=distribution(release_slack), pairedOriginalRoom=room,
                pairedRoomAndEarliestFinal=final, withRolePublication=role_ok,
                includesVssAndReady=False, recoveryProven=False,
                **({"finalOrigins": final_origins} if locate else {}))


def paired_after_cut(inputs, point, cut, previews):
    """Compare paid EXEC/PANEL windows strictly on the deployed branch.

    This is a partial clock diagnostic. ROLE may be beyond the available
    history, and no sampled origin is a signing input or a successful job.
    """
    require(len(inputs) == 4 and previews, "need four peers and paid previews")
    recent = samples(inputs, point)
    start = next((i for i, row in enumerate(recent) if row[0] == cut["afterBlock"]), None)
    require(start is not None and recent[start][2] == cut["afterDaa"], "deployment checkpoint absent")
    rows = recent[:start+1][::-1]
    require(len(rows) >= 4 and all(a[2] <= b[2] <= a[2]+1 for a, b in pairwise(rows)), "incomplete DAA trace")
    positions = {row[1] for row in rows}
    result = {}
    for name, plan in previews.items():
        ex, panel = (plan["relativeRounds"][key] for key in ("EXEC", "PANEL"))
        cuts = [r["vssAndFreezeBlue"] for r in (ex, panel)]
        require(all(len(c) == 6 and all(uint(n) and n > 0 for n in c)
                    and all(a < b for a, b in pairwise(c)) for c in cuts)
                and cuts[0][-1] < cuts[1][-1], "invalid signed positions")
        expiry = panel["deadlineExclusiveDaa"]
        require(0 < ex["releaseFromDaa"] < ex["deadlineExclusiveDaa"] <= panel["releaseFromDaa"] < expiry
                and uint(plan["paidLimits"]["finalDaa"]) and plan["paidLimits"]["finalDaa"] > 0,
                "invalid paid windows")
        # The certificate may use the final header before expiry. Require
        # four actual successors even then, plus the full Blue horizon.
        complete = sum(len(rows) >= PAID_FINAL_CHILDREN and daa + expiry <= rows[-PAID_FINAL_CHILDREN][2]
                       and blue + cuts[1][-1] <= rows[-1][1]
                       for _, blue, daa, _ in rows)
        if not complete:
            result[name] = {"origins": 0}
            continue
        view = paid_closes(plan, rows[::-1], complete, locate=True)
        joint = sum(all(blue + n in positions for c in cuts for n in c) for _, blue, _, _ in rows[:complete])
        # Report missing positions only where both closes and the earliest
        # Final fit. Use actual Blue order, not the order of purposes.
        missing, first = Counter(), Counter()
        ordered = sorted((offset, purpose) for purpose, offsets in zip(("EXEC", "PANEL"), cuts)
                         for offset in offsets[:5])
        for blue in view["finalOrigins"]:
            gaps = [(offset, purpose) for offset, purpose in ordered if blue + offset not in positions]
            missing[len(gaps)] += 1
            if gaps:
                offset, purpose = gaps[0]
                first[(offset, purpose)] += 1
        result[name] = dict(origins=complete, pairedCloses=view["exactExecAndPanel"],
                            originalRoom=view["pairedOriginalRoom"], earliestFinal=view["pairedRoomAndEarliestFinal"],
                            exactTwelve=joint, exactTwelveAndEarliestFinal=missing[0],
                            missingAtEarliestFinal=[dict(missing=n, origins=count) for n, count in sorted(missing.items())],
                            firstMissingAtEarliestFinal=[dict(offset=n, purpose=p, origins=count)
                                                         for (n, p), count in sorted(first.items())])
    return dict(fromBlock=rows[0][0], toBlock=rows[-1][0], firstDaa=rows[0][2], lastDaa=rows[-1][2],
                traceSha256=digest(rows), headers=len(rows), excludedEarlier=len(recent)-len(rows),
                selectedEdges=len(rows)-1, extraBlue=rows[-1][1]-rows[0][1]-len(rows)+1,
                trials=result, roleChecked=False, readyCapacityChecked=False, actualPlan=False)


def replay_clock(preview, recent, stretch_percent=100):
    """Clock projection only. Synthetic inputs have no block IDs or peer evidence."""
    rounds = preview["relativeRounds"]
    require(preview["stagePolicy"] == ADOPTED_STAGE_POLICY_ID, "unexpected stage policy")
    reviewed_stage_policy(dict(publicationPolicy="TB1HCR01", maxOpenAssignments=3,
                               partition=preview["partition"], phases=preview["phases"]),
                          ADOPTED_STAGE_POLICY_ID, preview["maxCandidatesWithin4096"])
    records = [n for _, n, _ in public_vss_shapes(COMMON_SIGNATURE_BYTES)]
    require(uint(stretch_percent) and 100 <= stretch_percent <= 200, "unsupported diagnostic scale")
    # Scaling is a timing sensitivity test only. The native previews use 100%.
    if stretch_percent != 100:
        rounds = {purpose: dict(vssAndFreezeBlue=[n*stretch_percent//100 for n in row["vssAndFreezeBlue"]],
                                releaseFromDaa=row["releaseFromDaa"]*stretch_percent//100,
                                deadlineExclusiveDaa=row["deadlineExclusiveDaa"]*stretch_percent//100)
                  for purpose, row in rounds.items()}
    vss = vss_inclusion_windows(rounds, 0, recent, preview["phases"])
    joint = joint_ready_projection(rounds, 0, 0, recent)
    rows = recent[::-1]
    by_score = {r[1]: i for i, r in enumerate(rows)}
    daas = [r[2] for r in rows]
    ex, panel, role = [rounds[k] for k in ("EXEC", "PANEL", "ROLE")]
    horizon = max(r["deadlineExclusiveDaa"] for r in rounds.values())
    offsets = {n for r in rounds.values() for n in r["vssAndFreezeBlue"]}
    require(min(offsets) > 5 and horizon > 0, "invalid relative cuts")
    results = Counter()
    intervals = []
    paid_rooms, final_lags, replay_rooms = [], [], []
    limits = preview.get("paidLimits") if stretch_percent == 100 else None
    for origin, (_, blue, daa, start) in enumerate(rows):
        if daa + horizon > daas[-1] or blue + max(offsets) > rows[-1][1]:
            break
        end = bisect_left(daas, daa + horizon)
        intervals.append(rows[end][3] - start)
        if any(blue + n not in by_score for n in offsets):
            results["skippedBlue"] += 1
            continue
        if origin + 5 >= by_score[blue + min(offsets)]:
            results["noBindingRoom"] += 1
            continue
        if any(by_score[blue + hi]-by_score[blue + lo] < count for r in rounds.values()
               for (lo, hi), count in zip(pairwise(r["vssAndFreezeBlue"][:5]), records, strict=True)):
            results["vssTransport"] += 1
            continue
        a, p, r = [by_score[blue + item["vssAndFreezeBlue"][5]] for item in (ex, panel, role)]
        ready = max(by_score[blue + x["vssAndFreezeBlue"][4]] for x in (ex, panel))
        if ready + 1 >= a or daas[ready+1] >= daa + ex["releaseFromDaa"]:
            results["noJointReady"] += 1
        elif any(daas[i] >= daa + x["releaseFromDaa"] for i, x in ((a, ex), (p, panel), (r, role))):
            results["lateFreeze"] += 1
        else:
            room = original_intake_room(rows, a, p, daa + ex["releaseFromDaa"], daa + ex["deadlineExclusiveDaa"])
            if room is None:
                results["noOriginal"] += 1
                continue
            pub, role_pub = (earliest_publication(rows, i, daa + x["releaseFromDaa"], daa + x["deadlineExclusiveDaa"], end)
                             for i, x in ((p, panel), (r, role)))
            if pub is None or role_pub is None:
                results["noPublication"] += 1
                continue
            results["timingOnly"] += 1
            earliest = earliest_paid_final(rows, pub)
            if limits and earliest is not None:
                final_lags.append(daas[earliest] - daas[a])
                paid_rooms.append(room)
                # Ordinary CLI opens at EXEC close. Measure until the last
                # approval leaving both its observing child and Final inside the funding.
                last = bisect_right(daas, daas[a] + limits["finalDaa"]) - 1
                if last >= earliest:
                    replay_rooms.append(rows[last-2][3] - rows[pub+1][3])
    require(intervals and sum(results.values()) == len(intervals), "no complete timing window")
    paid_view = None
    if limits:
        width = limits["finalDaa"]
        require(uint(width) and width > 0 and limits["panelCanOpenByLatestFinal"] is
                (panel["releaseFromDaa"] <= ex["releaseFromDaa"] - 1 + width), "different funding bounds")
        paid_view = dict(widthDaa=width, panelCanOpenByLatestFinal=limits["panelCanOpenByLatestFinal"],
                         minerHeaderRoomMs=distribution(paid_rooms), finalFromCloseDaa=distribution(final_lags),
                         panelReplayHeaderRoomMs=distribution(replay_rooms),
                         withinWidthIfOpenAtClose=sum(n <= width for n in final_lags),
                         finalSuffixMissing=results["timingOnly"]-len(final_lags),
                         assumption="PANEL observation, approval, approval observation, Final on successive children. "
                                    "No funding, selection, duty delivery or execution verified.")
    return dict(stretchPercent=stretch_percent, matchesNativeTestWindows=stretch_percent == 100,
                selectedHeaders=len(rows), paidTiming=paid_view,
                increments=increments(rows), skippedBlue=rows[-1][1]-rows[0][1]-len(rows)+1,
                horizonDaa=horizon, complete=len(intervals), incomplete=len(rows)-len(intervals),
                firstHold=dict(results), horizonHeaderMs=distribution(intervals), vss=vss, jointReady=joint,
                actualDuties=False, actualTransactions=False)


def compare(report, inputs):
    result = project(report, inputs)
    result["sensitivityOnly"] = []
    for pct in (115, 125, 150, 160):
        d = project(report, inputs, stretch_percent=pct)
        result["sensitivityOnly"].append({k: d[k] for k in ("stretchPercent", "matchesNativeTestWindows", "horizonDaa",
                                                           "complete", "firstHold", "vss")})
    return result


if __name__ == "__main__":
    args = sys.argv[1:]
    double = args[:1] == ["--double-blue"]
    paid = double or args[:1] == ["--paid-closes"]
    if paid:
        args = args[1:]
    report = json.loads(Path(args[0]).read_bytes(), object_pairs_hook=unique_object)
    peers = []
    for filename in args[1:]:
        with gzip.open(filename, "rt") as stream:
            peers.append(json.load(stream, object_pairs_hook=unique_object))
    print(json.dumps(project(report, peers, paid=True, double_blue=double) if paid else compare(report, peers), indent=2))
