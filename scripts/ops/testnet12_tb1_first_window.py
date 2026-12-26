"""Offline RC3 G1 sensitivity using the two *fixed Blue* 316 DAA trials.

Only EXEC and PANEL of the first paid Job are replayed. These unsigned
trials from docs/maintenance/tb1-clock-limits.md do not select an origin,
authorize a recovery, install an edge contract or check ROLE continuity.
"""
import argparse
from bisect import bisect_left
from collections import Counter
from hashlib import sha256
from itertools import pairwise
import json
from pathlib import Path

from tb1_common_recovery_request import earliest_paid_final, earliest_publication
from testnet12_first_lead_history import RC3
from testnet12_mad2_first_preflight import document
from testnet12_mad2_handoff import same
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_cut_bodies import intake
from testnet12_tb1_history import ADOPTED_STAGE_POLICY_ID, distribution, reviewed_stage_policy
from testnet12_tb1_ready_room import LOADS, stage_rates

POLICY = Path(__file__).resolve().parents[2] / "docs/evidence/palw/testnet12-tb1-stage-policy-ready-replay-candidate.json"
FINAL_WIDTH = 16  # Inclusive T12 PostFinal limit from EXEC close.
TAIL = 155  # Same remaining DAA horizon as the first-only edge comparison.
STAGES = ("complaint", "correction", "consistent", "ready")


def _trial(split):
    return {
        "EXEC": dict(vssAndFreezeBlue=[135, 189, 206, 224, 240, 267 if split else 269],
                     releaseFromDaa=135 if split else 136, deadlineExclusiveDaa=142 if split else 143),
        "PANEL": dict(vssAndFreezeBlue=[36, 85, 101, 119, 135, 284 if split else 286],
                      releaseFromDaa=143 if split else 144, deadlineExclusiveDaa=151 if split else 152),
    }


def spare_plan():
    """Independent of the evaluation history. See common_search.arrange regression."""
    plan = _trial(False)
    plan["PANEL"]["vssAndFreezeBlue"][:5] = [36, 88, 108, 128, 148]
    plan["EXEC"]["vssAndFreezeBlue"][:5] = [148, 204, 225, 244, 263]
    return plan


def _checked_trace(capture):
    rows = capture["trace"]
    require(capture["diagnosticOnly"] is True and isinstance(rows, list) and rows, "expected diagnostic trace")
    for row in rows:
        require(isinstance(row, list) and len(row) == 7 and digest64(row[0]) and digest64(row[4])
                and all(uint(row[n]) for n in (1, 2, 3, 5, 6)) and row[5] > 0, "invalid selected header")
    require(len({rows[0][4], *(r[0] for r in rows)}) == len(rows)+1
            and all(a[0] == b[4] and a[1] < b[1] and 0 <= b[2]-a[2] <= 1 and a[3] <= b[3]
                    for a, b in pairwise(rows)), "broken selected path or nonmonotone clock")
    peers = capture["peers"]
    require(len(peers) == len({p["peer"] for p in peers}) == 4
            and all(isinstance(p["peer"], str) and p["peer"] and uint(p["importEpoch"])
                    and all(p[k] == v for k, v in RC3.items()) for p in peers), "expected four distinct RC3 peers")
    for observations, row in zip(capture["anchors"], (rows[0], rows[-1]), strict=True):
        require(len(observations) == 4 and all(same(o[1:], observations[0][1:]) for o in observations),
                "different endpoint observations")
        for pin, (who, point, parents) in zip(peers, observations, strict=True):
            require(same(who, pin) and same([point[k] for k in ("block", "blue", "daa", "parent")],
                                            [row[0], row[1], row[2], row[4]])
                    and isinstance(parents, list) and row[0] in parents and all(map(digest64, parents))
                    and len(set(parents)) == len(parents), "endpoint differs from pinned peer or selected history")
    return rows


def _opening_room(pos, plan, rates, busy, stage_blocks):
    """Stricter occupancy sensitivity, only after the original timing screen.

    Follow role_room's recovery/child/key order and ready_room's (start,end]
    convention. Header occupancy is an upper bound on interference. Never
    infer that a free header can actually fit the reservation or a signature.
    """
    if 0 in busy:
        return "occupiedRecovery"
    first = min(pos[lane["vssAndFreezeBlue"][0]] for lane in plan.values())
    if sum(i not in busy for i in range(2, first)) < 4:
        return "noBindingRoom"
    for name, lane in plan.items():
        cuts = [pos[c] for c in lane["vssAndFreezeBlue"][:5]]
        for stage, ((lo, hi), rate, need) in enumerate(zip(pairwise(cuts), rates[name], LOADS["independentMaxima"], strict=True)):
            blocked = busy if stage_blocks is None else stage_blocks[name][stage]
            if sum(i not in blocked for i in range(lo + 1, hi + 1)) * rate < need:
                return "occupiedStage"
    return "headerRoomOnly"


def _measure(rows, plan, rates, busy, counts, short, margins, opening, stage_blocks, costs):
    pos = {r[1]-rows[0][1]: i for i, r in enumerate(rows)}
    # No rounding up to the next selected edge and no reuse of a neighboring cut.
    for lane in plan.values():
        for cut in lane["vssAndFreezeBlue"]:
            if cut not in pos:
                counts["blueSkipped" if cut < rows[-1][1]-rows[0][1] else "shortTrace"] += 1
                return
    stats, edges = Counter(), {}
    status = intake(rows, 0, {}, plan, stats, rates, FINAL_WIDTH, occupied=busy, local_packets=True,
                    fresh_registration=True, record_slots=True, edges=edges)
    if status != "timingOnly":
        counts[status] += 1
        return
    if not stats["fits_independentMaxima"]:
        counts["stageCapacity"] += 1
        # Multiple deficient phases can coexist in a single timing-compatible window.
        for name, caps in stats["stageCapacity"][0].items():
            for stage, cap, need in zip(STAGES, caps, LOADS["independentMaxima"], strict=True):
                if cap < need:
                    short[name+"."+stage] += 1
        return
    counts["timingAndStageSlots"] += 1
    state = _opening_room(pos, plan, rates, busy, stage_blocks)
    opening[state] += 1
    a = pos[plan["EXEC"]["vssAndFreezeBlue"][-1]]
    panel = plan["PANEL"]
    p = pos[panel["vssAndFreezeBlue"][-1]]
    pub = earliest_publication(rows, p, rows[0][2]+panel["releaseFromDaa"],
                               rows[0][2]+panel["deadlineExclusiveDaa"], len(rows), occupied=busy)
    final = earliest_paid_final(rows, pub, occupied=busy)
    cutoff = rows[a][2]+FINAL_WIDTH
    require(final is not None and final+1 < len(rows) and rows[final][2] <= cutoff, "missing paid tail")
    # Latest free Final with an observing child. A G14 approval needs a
    # separate observation before that Final. These are header gaps only.
    last = max(i for i in range(final, len(rows)-1) if i not in busy and rows[i][2] <= cutoff)
    approval = max(i for i in range(pub+2, last-1) if i not in busy)
    margins["originalRoomMs"].append(edges["intakeRoom"])
    margins["approvalRoomMs"].append(rows[approval][3]-rows[pub+1][3])
    margins["earliestFinalSpareDaa"].append(cutoff-rows[final][2])
    if state == "headerRoomOnly" and costs:
        if edges["intakeRoom"] < costs.producer:
            return "shortInference"
        if rows[approval][3]-rows[pub+1][3] < costs.inventory_and_replay:
            return "shortReplay"
        return "partialMeasurementsFit"


def review(capture, *, stage_blocks=None, compare_spare=False):
    trace = _checked_trace(capture)
    policy = document(POLICY.read_bytes())
    reviewed_stage_policy(policy, ADOPTED_STAGE_POLICY_ID, 3300)
    rates = {k: stage_rates(policy["phases"][k]) for k in ("EXEC", "PANEL")}
    busy = {i for i, r in enumerate(trace) if r[5] > 1 or r[6] != 8}
    clocks = [r[2] for r in trace]
    windows = [(i, bisect_left(clocks, d+TAIL, i)+1)
               for i, d in enumerate(clocks) if clocks[-1]-d >= TAIL]
    require(windows, "not enough selected history for a first window")
    require(sum(end-start for start, end in windows) <= 10_000_000, "trace too large for bounded replay")
    trials = {}
    policies = {"ignoreOccupancy": None, "conservativeHeader": None}
    if stage_blocks is not None:
        require(set(stage_blocks) == set(rates)
                and all(len(lanes) == len(STAGES)
                        and all(isinstance(cells, set) and all(type(j) is int and 0 <= j < len(trace)
                                                              for j in cells) for cells in lanes)
                        for lanes in stage_blocks.values()), "invalid stage occupancy")
        # Both alternatives reserve non-Heartbeat headers for control packets.
        # Only the VSS sensitivity changes. Do not assume committed PALW can
        # carry any transition, or that coinbase and storage costs are zero.
        other = {i for i, r in enumerate(trace) if r[6] != 8}
        policies["exclusiveControlsWithStageMass"] = {
            lane: [cells | other for cells in phases] for lane, phases in stage_blocks.items()}
        policies["stageMassIncludingCommittedVss"] = stage_blocks
    plans = {"common": _trial(False), "split": _trial(True)}
    costs = None
    if compare_spare:
        from testnet12_tb1_service_time import retained
        costs, _ = retained()
        # Separate, unsigned sensitivity. Never replace a fixed calendar or
        # derive an opening from the future of the trace being measured.
        plans["commonSpare3"] = spare_plan()
    for name, plan in plans.items():
        trials[name] = {}
        for policy_name, exclusions in policies.items():
            counts, short, opening, wall = Counter(), Counter(), Counter(), Counter()
            margins = {k: [] for k in ("originalRoomMs", "approvalRoomMs", "earliestFinalSpareDaa")}
            for i, end in windows:
                def local(indices):
                    return {j-i for j in range(i, end) if j in indices}
                occupied = local(busy) if policy_name != "ignoreOccupancy" else set()
                stages = None
                if exclusions is not None:
                    stages = {lane: [local(cells) for cells in phases] for lane, phases in exclusions.items()}
                sample = _measure([r[:4] for r in trace[i:end]], plan, rates, occupied, counts, short,
                                  margins, opening, stages, costs)
                if sample is not None:
                    wall[sample] += 1
            require(sum(counts.values()) == len(windows), "unclassified first window")
            require(sum(opening.values()) == counts["timingAndStageSlots"], "unclassified opening")
            trials[name][policy_name] = dict(outcomes=dict(counts), shortStages=dict(short),
                                              openingAfterTiming=dict(opening),
                                              headerMargins={k: distribution(v) for k, v in margins.items()})
            if costs:
                require(sum(wall.values()) == opening["headerRoomOnly"], "unclassified worker gap")
                trials[name][policy_name]["afterHeaderRoom"] = dict(
                    observedMinerMs=costs.producer, observedReplayMs=costs.inventory_and_replay,
                    outcomes=dict(wall), publicTimingConfirmed=False,
                    unmeasured=["originalExtra", "approvalExtra", "finalExtra"])
    return dict(mode="G1-fixed-Blue-316-EXEC-PANEL-only", diagnosticOnly=True, signingAuthorized=False,
                adopted=False, activationAllowed=False, roleChecked=False, reservationVerified=False,
                traceRows=len(trace), origins=len(windows), tailDaa=TAIL, occupiedHeaders=len(busy),
                finalWidthDaa=FINAL_WIDTH, rates=rates, trials=trials)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("chain", type=Path)
    cli.add_argument("--sha256", required=True)
    args = cli.parse_args()
    raw = args.chain.read_bytes()
    require(sha256(raw).hexdigest() == args.sha256, "different captured history")
    print(json.dumps(dict(review(document(raw)), sourceSha256=args.sha256), indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
