"""Compare TB1 schedule projections with selected-edge density. Never prepare a signing packet."""
from hashlib import sha256
from itertools import pairwise
import json
from pathlib import Path
import struct
import sys

from tb1_common_recovery_request import (
    ADOPTED_STAGE_POLICY_ID, COMMON_SIGNATURE_BYTES, PUBLIC_T12_RECOVERY, TESTNET12_BLOCK_MASS, carrier_load,
    joint_ready_replay_bounds, joint_ready_reservation, public_capacity_review,
    public_vss_shapes, recovery_ruleset, review_role_continuation, reviewed_stage_policy,
)
from testnet12_blue_merges import E, read, page_data
from testnet12_public_fence_preflight import PROFILE_SHA256, require
from testnet12_registrant_observation import digest
from testnet12_tb1_clock_review import controls, summarize
from testnet12_tb1_history import distribution, double_blue_preview, replay_clock, samples

PURPOSES = ("EXEC", "PANEL", "ROLE")


def validate_trial(shared, point, *, mode="compact"):
    base = shared["paidPreview"]
    original = read(E/"tb1-paid-clock-304.json")["results"]["paidPreview"]
    require(base["relativeRounds"] == original["rounds"] and base["paidLimits"] == original["nativeLimits"]
            and base["serviceUntilExclusive"] == original["serviceUntilExclusive"], "different paid baseline")
    require(mode in ("compact", "sampled", "ready", "dense", "lead"), "unknown diagnostic schedule")
    sampled = mode != "compact"
    compact = shared[mode + "Preview"]
    stride = 1218 if sampled else 736
    expected = {}
    for name, row in base["relativeRounds"].items():
        *_, ready, freeze = row["vssAndFreezeBlue"]
        if sampled and name != "PANEL":
            freeze = (195 if name == "EXEC" else 304) * 331 // 100
            ready = freeze - 24
        elif sampled:
            freeze = 204 * 331 // 100
        spans = (56, 24, 24, 32) if mode == "ready" else (64, 24, 24, 24)
        if mode in ("dense", "lead"):
            spans = (80, 28, 28, 28)
            if name == "PANEL" and mode == "lead":
                ready = 136 + sum(spans)
        cuts = [ready - sum(spans[i:]) for i in range(5)]
        expected[name] = dict(row, vssAndFreezeBlue=cuts + [freeze])
    c = compact["continuation"]
    require(compact == dict(base, relativeRounds=expected, continuation=c)
            and compact["syntheticSchedule"] and not compact["actualAnchorChecked"], "different trial terms")
    d, b = point["daa"] + 1, point["blue"] + 1
    require((c["originDaa"], c["originBlue"]) == (d, b), "wrong preview origin")
    profile = dict(publicationPolicy="TB1HCR01", maxOpenAssignments=3,
                   partition=compact["partition"], phases=compact["phases"])
    reviewed_stage_policy(profile, ADOPTED_STAGE_POLICY_ID, compact["maxCandidatesWithin4096"])
    rules = dict(baseConsensusParamsId="4d2b4faf3ba1bfd740e374c7d6f9620bbd6a672ed87baad4700acb6d6fe14d9e",
                 initialRecoveryActivationDaa=24618, commonRolesActivationDaa=24618, stagePolicyId=ADOPTED_STAGE_POLICY_ID)
    require(recovery_ruleset(rules).hex() == shared["ruleset"] == PUBLIC_T12_RECOVERY, "wrong ruleset")
    rounds = {}
    for purpose, policy in zip(PURPOSES, c["initialPolicies"], strict=True):
        row = expected[purpose]
        rounds[purpose] = dict(vssAndFreezeBlue=[b+x for x in row["vssAndFreezeBlue"]],
                               releaseFromDaa=d+row["releaseFromDaa"], deadlineExclusiveDaa=d+row["deadlineExclusiveDaa"],
                               freezePolicy=policy)
    plan = dict(rounds=rounds, validFromDaa=d, serviceUntilExclusive=d+368, evidenceUntilExclusive=d+512, ruleset=rules)
    terms, opening = c["terms"], bytes.fromhex(c["openingHex"])
    require(terms == dict(terms, service_from_daa=d+368, service_until_exclusive=d+736, evidence_until_exclusive=d+880,
                          max_candidates=compact["maxCandidatesWithin4096"], exposure_sompi=shared["illustrativeTb1Sompi"]),
            "changed successor limits")
    for i, name in enumerate(PURPOSES):
        row = rounds[name]
        require(struct.unpack_from("<8Q", opening, i*128) == (
            *(x+stride for x in row["vssAndFreezeBlue"]), row["releaseFromDaa"]+368, row["deadlineExclusiveDaa"]+368)
            and opening[i*128+64:(i+1)*128] == (bytes(64) if name == "ROLE" else bytes.fromhex(row["freezePolicy"])),
            "different first successor")
    require(opening[384:] == struct.pack("<QQ", stride, 368), "different stride")
    review = review_role_continuation(plan, terms, opening, profile)
    if mode in ("dense", "lead"):
        require(shared.get("selectedBodyBounds") == dict(
            minimumEstimatedNonCoinbase=178, maxNonCoinbaseCount=702, maxOutputScript=108,
            coinbaseOutputs=482, coinbasePayload=792, vectorBorsh=202272), "different native body bounds")
        # Preserve the general estimate including any excess. This extra
        # projection is scoped to the pinned public profile, not a signing input.
        review["validatedBodies"] = review_role_continuation(plan, terms, opening, profile, validated_t12=True)
    return review


def bounds(rounds):
    return joint_ready_replay_bounds(rounds, public_capacity_review(rounds, signature_bytes=COMMON_SIGNATURE_BYTES))


def role_limits(preview):
    """One maximum transcript. A sparse transcript may need fewer selected bodies."""
    phases = preview["phases"]["ROLE"]
    edges, signature_rates = [], set()
    for i, (_, count, size) in enumerate(public_vss_shapes(COMMON_SIGNATURE_BYTES), 1):
        signature_rates.add(TESTNET12_BLOCK_MASS // (4 * size))
        row, load = phases[i], carrier_load(1, size)
        rate = min(row[0]//load["computeMass"], row[1]//load["transientMass"], row[4]//size)
        require(rate > 0, "no complete carrier fits")
        edges.append((count + rate - 1)//rate)
    # Read projections depend only on the span. Check the most expensive
    # signature rate across all stages separately at the I/O boundary.
    rounds = preview["relativeRounds"]
    def fits(span):
        cuts = [0, 1, 2, 3, span, span+1]
        replay = bounds(dict(rounds, ROLE=dict(rounds["ROLE"], vssAndFreezeBlue=cuts)))
        return all(replay[key]["projectedReadBytes"] <= phases[phase][3]
                   for phase, key in [(5, "roleReadyReplay"), (7, "rolePublicationReplay")])
    low, high = 4, 5
    require(fits(low), "no representable ROLE window")
    while fits(high):
        low, high = high, 2*high
    while high-low > 1:
        mid = (low+high)//2
        if fits(mid):
            low = mid
        else:
            high = mid
    work = low * max(signature_rates)
    require(work <= phases[5][2] and work + 4 <= phases[7][2], "ROLE work needs separate sizing")
    return dict(stageEdges=edges, minimumEdges=sum(edges), projectedMaxBlue=low)


def density(trace, limits):
    """All overlapping intervals, independent of the proposed origin or internal cuts."""
    n = limits["minimumEdges"]
    require(n > 0 and all(x[1] < y[1] and x[2] <= y[2] for x, y in zip(trace, trace[1:])), "invalid trace")
    widths = [y[1]-x[1] for x, y in zip(trace, trace[n:])]
    return dict(firstDaa=trace[0][2], lastDaa=trace[-1][2], intervals=len(widths),
                withinProjection=sum(x <= limits["projectedMaxBlue"] for x in widths),
                blueSpan=distribution(widths))


def role_scans(trace, cuts, limits):
    """Count (exchange, Ready] bodies only where all five ROLE anchors exist.
    The exchange can start anywhere. Ignore all other scheduling constraints.
    """
    require(len(cuts) == 5 and all(x < y for x, y in pairwise(cuts)), "unordered ROLE anchors")
    positions = {row[1]: i for i, row in enumerate(trace)}
    require(len(positions) == len(trace) and all(x[1] < y[1] for x, y in pairwise(trace)), "invalid selected order")
    widths, enough = [], []
    complete = 0
    for blue in positions:
        if blue + cuts[-1] - cuts[0] > trace[-1][1]:
            break
        complete += 1
        indices = [positions.get(blue + x - cuts[0]) for x in cuts]
        if None in indices:
            continue
        widths.append(indices[-1]-indices[0])
        if all(b-a >= n for (a, b), n in zip(pairwise(indices), limits["stageEdges"], strict=True)):
            enough.append(widths[-1])
    return dict(complete=complete, exact=len(widths), selectedBodies=distribution(widths),
                fullStageRoom=len(enough), bodiesWithRoom=distribution(enough),
                withRoomWithinBodyProjection=sum(n <= limits["projectedMaxBlue"] for n in enough))


def review(history, blocks, extension, binary, *reports):
    audit = sha256(binary.read_bytes()).hexdigest()
    pins = []
    previous = None
    for sample, file in zip(read(E/"shared-301.json")["captures"], reports, strict=True):
        r = read(file)
        native, obs = r["native"], r["observation"]
        point = obs["point"]
        require(point == sample["point"] and native["parent"] == point["block"] and native["child"] == sample["child"]
                and native["copies"] == 3 and r["auditSha256"] == audit and r["profileSha256"] == PROFILE_SHA256
                and obs["captureSha256"] == sample["rpcSha256"] and r["nativeInputSha256"] == sample["nativeInputSha256"]
                and len(r["rejectedViews"]) == 19 and len(r["rejectedNative"]) == 9, "wrong capture")
        shared = native["sharedSeats"]
        continuation = validate_trial(shared, point)
        preview = shared["compactPreview"]
        relative = {k: v for k, v in preview.items() if k != "continuation"}
        require(previous is None or relative == previous, "changed relative trial")
        previous = relative
        pins.append(dict(daa=point["daa"], schedule=continuation["scheduleCommitment"], policy=continuation["rolePolicy"],
                         nativeInputSha256=r["nativeInputSha256"]))
    require(len(pins) == 3, "missing native observations")
    peers = [read(history/f"time{i}.json.gz") for i in (0, 1, 3)]
    recent = samples(peers, point)
    trace, more = recent[::-1], read(extension/"trace.json")
    prior = read(E/"tb1-cut-gaps-306.json")
    require(digest(recent) == prior["traceSha256"] and digest(more) == prior["extension"]["traceSha256"]
            and more[0] == trace[-1], "unverified history or extension")
    combined = trace + more[1:]
    positions = {row[0]: i for i, row in enumerate(combined)}
    update = positions[read(E/"ordinary-deployed-31560.json")["afterBlock"]]
    stop = positions[read(E/"linux-start-286.json")["after3"]["block"]]
    require(0 < update < stop < len(trace), "wrong history boundaries")
    limits = role_limits(preview)
    windows = {name: density(rows, limits) for name, rows in (
        ("original", trace), ("extended", combined), ("sinceUpdate", combined[update:]), ("sinceStop", combined[stop:]))}
    ledger = page_data(blocks/"0", peers[0]["who"], trace)
    for i, peer in zip((1, 3), peers[1:], strict=True):
        require(page_data(blocks/str(i), peer["who"], trace) == ledger, "different control inputs")
    merges = [[y[0], x[0], ledger[y[0]]["mergeSetBluesHashes"], ledger[y[0]]["mergeSetRedsHashes"]]
              for x, y in pairwise(trace)]
    require(digest(merges) == prior["mergeSetsSha256"], "unverified merge sets")
    clocks = controls(trace, ledger)
    results = {name: summarize(replay_clock(preview, rows)) for name, rows in dict(clocks, selected=recent).items()}
    comparisons = {}
    for name, trial in (("paid", shared["paidPreview"]), ("double", double_blue_preview(shared)), ("compact", preview)):
        replay = bounds(trial["relativeRounds"])
        cuts = trial["relativeRounds"]["ROLE"]["vssAndFreezeBlue"][:5]
        scans = {key: role_scans(combined[i:], cuts, limits) for key, i in
                 (("extended", 0), ("sinceUpdate", update), ("sinceStop", stop))}
        comparisons[name] = dict(independentRoleScans=scans, jointReady=joint_ready_reservation(trial, replay),
                                 roleReady=replay["roleReadyReplay"], rolePublication=replay["rolePublicationReplay"])
    return dict(auditSha256=audit, captures=pins, traceSha256=digest(recent), extensionSha256=digest(more),
                limits=limits, windows=windows, relativeRounds=preview["relativeRounds"], comparisons=comparisons,
                projectedReplayCalendar=continuation["projectedReplayCalendar"], handoverGaps=continuation["roleHandoverBlueGaps"],
                replay=results, actualTransactions=False, measuredIo=False, activated=False)


if __name__ == "__main__":
    print(json.dumps(review(*map(Path, sys.argv[1:])), indent=2))
