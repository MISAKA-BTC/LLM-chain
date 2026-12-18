"""Unsigned T12 recovery timing and carrier pressure at the first RC3 service."""
from collections import Counter
from hashlib import sha256
from itertools import pairwise
import struct

import testnet12_tb1_mass as mass
import testnet12_tb1_native_preview as native
import testnet12_tb1_rc3 as rc3
import testnet12_tb1_successor_trace as past
from testnet12_mad2_handoff import same
from testnet12_public_fence_preflight import require, uint
from testnet12_tb1_cut_bodies import intake
from testnet12_tb1_ready_room import stage_rates


def fixed_preview(receipt, point, boundary, baseline, identity, mode):
    """Bind both recovery generations to the four-source capture and its exact template."""
    rc3.check_assets(receipt, baseline)
    require(same(receipt["point"], dict(point["point"], **identity))
            and receipt["candidate"]["parents"] == point["parents"]
            and receipt["assetsSha256"] == point["assetsSha256"]
            and receipt["crossing"]["block"] == boundary[0] and receipt["crossing"]["daa"] == boundary[2]
            and receipt["profileSha256"] == rc3.PROFILE and receipt["releaseSha256"] == rc3.RELEASE
            and receipt["matchingPeers"] == 4 and receipt["previewOnly"] is True
            and all(receipt[k] is False for k in ("adopted", "signingAuthorized", "submitted", "protectedMassConfirmed")),
            "wrong RC3 preview or scope")
    require(mode in (native.PACE, native.COMPACT, native.WINDOW, native.LATE_EXEC, native.MERGE_EXEC), "unreviewed RC3 schedule")
    resources = native.inputs()
    candidate = receipt["candidate"]
    result, body, opening = native._prepare(mode, point["point"], candidate, receipt["stableAnchor"], resources)
    answer = dict(point=point["point"]["block"], daa=point["point"]["daa"],
                  candidateClock=[candidate["daa"], candidate["blue"]], committedRoot=candidate["palwStateRoot"],
                  lifecycleSlotClear=True, commonRecoveryRuleset=body[64:96].hex(),
                  assignment=native.recovery.hash_bytes(native.recovery.KEY_BOUND_RECOVERY_CONTEXT, body).hex())
    require(same(receipt["trials"], [dict(result, native=answer)])
            and receipt["manifestBytes"] == len(resources[0]) and receipt["bodyBytes"] == len(body)
            and receipt["reviewedBindings"] == len(resources[1]) and receipt["suite"] == native.SUITE
            and receipt["network"] == "testnet-12" and receipt["execPolicy"] == native.EXEC
            and receipt["illustrativeExposureSompi"] == native.EXPOSURE and receipt["maxCandidates"] == native.MAXIMUM,
            "different preview assignment or terms")
    if mode in (native.LATE_EXEC, native.MERGE_EXEC):
        rounds = native.late_exec_rounds()
    elif mode == native.PACE:
        rounds = native.pace_rounds(resources[3])
    else:
        rounds = native.window_rounds() if mode == native.WINDOW else native.compact_rounds()
    return rounds, struct.unpack_from("<QQ", opening, 384), resources[2]


def repeat_scores(rows, service, generations):
    deltas = [(b[1]-a[1], b[2]-a[2]) for a, b in pairwise(rows)]
    span = sum(y for _, y in deltas)
    require(uint(generations) and 1 <= generations <= 4 and uint(service) and service > 0 and span > 0
            and all(uint(r[1]) and uint(r[2]) for r in rows)
            and all(x > 0 and y in (0, 1) for x, y in deltas), "invalid score cycle")
    trace = [(None, 0, 0, 0)]
    # The last coordinate is a position, not a time. Only presence of a
    # possible intake matters, never a synthetic wall-clock margin.
    for _ in range(1 + (generations*service+span-1)//span):
        for b, d in deltas:
            trace.append((None, trace[-1][1]+b, trace[-1][2]+d, len(trace)))
    return trace, deltas, span


def cycle(rows, rounds, handover, rates, width, *, generations=2, parent_carriage=True, lifecycle=None, local_packets=False):
    """Score-only sensitivity without side deferrals. Never reset the signed origins on rollover."""
    _, service = handover
    trace, deltas, span = repeat_scores(rows, service, generations)
    # Tie occupancy to the same repeating steps as the score history. Each
    # element describes the CHILD ending a step, including the wrap to zero.
    if lifecycle is not None:
        require(len(lifecycle) == len(deltas) and all(type(v) is bool for v in lifecycle),
                "one lifecycle flag per selected edge required")
    busy = {j for j in range(len(trace)) if lifecycle[(j-1) % len(deltas)]} if lifecycle is not None else set()
    results = _rollover(trace, range(len(deltas)), busy, rounds, handover, rates, width, generations, parent_carriage, local_packets)
    return dict(blue=sum(x for x, _ in deltas), daa=span, phases=len(deltas), generations=results)


def prefix_once(rows, split, lifecycle, rounds, handover, rates, width, *, generations=4, local_packets=False):
    """Keep the observed prefix once, then repeat only the contiguous suffix.

    Each origin uses its own actual occupancy, including the first row.
    The split row ends the prefix and is the parent of the first repeated
    step. Unlike a periodic rotation, no synthetic step enters the prefix.
    """
    require(uint(split) and 0 < split < len(rows)-1 and len(lifecycle) == len(rows)
            and all(type(v) is bool for v in lifecycle), "missing observed origin or suffix")
    _, service = handover
    tail, steps, span = repeat_scores(rows[split:], service, generations)
    base = rows[split]
    require(all(uint(row[1]) and uint(row[2]) for row in rows[:split])
            and all(a[1] < b[1] and b[2]-a[2] in (0, 1) for a, b in pairwise(rows[:split+1])),
            "invalid observed prefix")
    trace = [(None, row[1], row[2], j) for j, row in enumerate(rows[:split])]
    trace.extend((None, base[1]+blue, base[2]+daa, split+j) for _, blue, daa, j in tail)
    busy = {j for j, flag in enumerate(lifecycle[:split+1]) if flag}
    busy.update(j for j in range(split+1, len(trace)) if lifecycle[split+1+(j-split-1) % len(steps)])
    groups = {}
    for i in range(split):
        extra = base[1]-rows[i][1]-(split-i)
        groups.setdefault(extra, []).append(i)
    return dict(prefixSteps=split, suffixSteps=len(steps), suffixBlue=sum(x for x, _ in steps), suffixDaa=span,
                byExtraBlue={str(extra): _rollover(trace, origins, busy, rounds, handover, rates, width, generations, True, local_packets)
                             for extra, origins in sorted(groups.items())})


def _rollover(trace, origins, busy, rounds, handover, rates, width, generations, parent_carriage, local_packets):
    stride, service = handover
    alive = set(origins)
    results = []
    for g in range(generations):
        shifted = {name: dict(vssAndFreezeBlue=[x+g*stride for x in r["vssAndFreezeBlue"]],
                              releaseFromDaa=r["releaseFromDaa"]+g*service,
                              deadlineExclusiveDaa=r["deadlineExclusiveDaa"]+g*service)
                   for name, r in rounds.items()}
        cuts = {x for r in shifted.values() for x in r["vssAndFreezeBlue"]}
        outcome = Counter()
        progress = set()
        for i in sorted(alive):
            available = {row[1]-trace[i][1] for row in trace[i:] if row[2]-trace[i][2] <= (g+1)*service}
            if not cuts <= available:
                outcome["missingCutByServiceEnd"] += 1
                continue
            occupied = {j-i for j in busy if j >= i}
            stats = Counter()
            status = intake(trace, i, {}, shifted, stats, rates, width, handover=handover, generation=g,
                            parent_carriage=parent_carriage, occupied=occupied, local_packets=local_packets)
            if status == "timingOnly":
                status = "timingAndSlots" if stats["fits_independentMaxima"] else "insufficientStageSlots"
            outcome[status] += 1
            if status == "timingAndSlots":
                progress.add(i)
        results.append(dict(entering=len(alive), outcomes=dict(outcome), continuing=len(progress)))
        alive = progress
    return results


def merge_history(rows, blocks, checked):
    """Classify actual extra Blue, including non-deferrable heartbeat merges."""
    result = []
    edges = past.edges(rows, blocks, checked)
    for (parent, child), (extra, eligible, _) in zip(pairwise(rows), edges, strict=True):
        if extra == 0:
            continue
        blue = blocks[child[0]]["mergeSetBluesHashes"][1:]
        result.append(dict(parent=parent[0], child=child[0], childDaa=child[2], skippedBlue=extra,
                           sideBodiesEligible=eligible, sideBlues=[
                               dict(block=h, heartbeat=checked[h]["heartbeat"], eligible=checked[h]["eligible"],
                                    offsetFromParentMs=blocks[h]["header"]["timestamp"]-parent[3]) for h in blue]))
    require(sum(row["skippedBlue"] for row in result) == rows[-1][1]-rows[0][1]-len(edges),
            "unaccounted Blue movement")
    return result


def observed_cuts(rows, rounds):
    """Keep partial windows distinct from full coverage. Never credit a skipped score."""
    cuts = sorted(x for r in rounds.values() for x in r["vssAndFreezeBlue"])
    require(len(set(cuts)) == len(cuts) == 18, "unexpected common schedule")
    seen = {r[1] for r in rows}
    result = []
    for i, cut in enumerate(cuts):
        starts = [row[1] for row in rows if row[1]+cut <= rows[-1][1]]
        if not starts:
            break
        result.append(dict(cut=cut, covered=len(starts),
                           allThrough=sum(all(start+c in seen for c in cuts[:i+1]) for start in starts)))
    return dict(cuts=result, firstUncovered=cuts[len(result)] if len(result)<len(cuts) else None)


def historical(rows, blocks, checked, rounds, handover, rates, width, binary, original, profile):
    stride, service = handover
    merges = past.edges(rows, blocks, checked)
    clocks = past.ClockReplay(rows, blocks, checked)
    result = past.successor_window(rows, merges, clocks, rounds, stride, service, 5)
    clock = clocks.run(binary, original, rates, width, record_slots=True, assess=past.evaluate)
    rc3.compare_clock(binary, profile, clocks.cases, clock)
    return dict(clock=clock, throughSuccessorPreparation=past.summarize(result),
                lead=past.activation_lead(rows, stride, service, rounds["PANEL"]["vssAndFreezeBlue"][0]))


def review(pages, earlier, current, addition, binary, meter, original, profile, release, expected, baseline, receipt, mode):
    identity, stage = rc3.pins(original.read_bytes(), profile.read_bytes(), release.read_bytes())
    pin = past.read(past.E/"tb1-rc3-trace-456.json")
    meter_sha = sha256(meter.read_bytes()).hexdigest()
    require(meter_sha == past.read(past.E/"tb1-exclusive-mass-363.json")["meterSha256"]
            and sha256(binary.read_bytes()).hexdigest() == pin["nativeSha256"], "different native tools")
    prefix, blocks, checked, _ = past.capture(pages, earlier, binary)
    start = len(prefix)-1
    trace, blocks, checked, first = rc3.extend(current, expected, identity, prefix, blocks, checked, binary)
    require(past.digest(trace) == pin["traceSha256"] and past.digest(checked) == pin["checkedSha256"]
            and same(first, pin["observation"]), "changed pace baseline")
    cut = rc3.crossing_index(trace, blocks, stage)
    end = len(trace)-1
    trace, blocks, checked, view = rc3.extend(addition, expected, identity, trace, blocks, checked, binary)
    require(same([view[k] for k in ("committee", "authorized", "models")], [False, 0, 7]), "changed T12 authority")
    rounds, handover, policy = fixed_preview(receipt, view, trace[cut], baseline, identity, mode)
    rates = {name: stage_rates(phases) for name, phases in policy["phases"].items()}
    source = past.read(pages/"lead.json")
    shared = source["native"]["sharedSeats"]
    past.validate_trial(shared, source["observation"]["point"], mode="dense")
    past.validate_trial(shared, source["observation"]["point"], mode="compact")
    require(native.compact_rounds() == shared["compactPreview"]["relativeRounds"], "different compact template")
    width = shared["densePreview"]["paidLimits"]["finalDaa"]
    history = historical(trace, blocks, checked, rounds, handover, rates, width, binary, original, profile)
    require(cut >= 58 and trace[end][2] < trace[-1][2], "missing comparison interval")
    windows = {"before": trace[cut-58:cut+1], "fit": trace[cut:end+1], "extended": trace[cut:], "newOnly": trace[end:]}
    windows["afterFirstDaa"] = trace[next(i for i in range(cut, end) if trace[i][2] > trace[cut][2]):]
    timing = {k: cycle(rows, rounds, handover, rates, width) for k, rows in windows.items()}
    require([timing["fit"][k] for k in ("blue", "daa", "phases")] == [61, 29, 58], "wrong training interval")
    evidence = {}
    for folder, section in ((current, trace[start:end+1]), (addition, trace[end:])):
        _, raw = past.load_section(folder/"0", expected[0], section)
        mass.measure_section(raw, profile, meter, evidence)
    selected = trace[cut:]
    require(all(row[0] in evidence for row in selected), "missing RC3 mass")
    label = {native.PACE: 459, native.COMPACT: 462, native.WINDOW: 484, native.LATE_EXEC: 519, native.MERGE_EXEC: 579}[mode]
    trial = f"tb1-native-preview-{label}.json"
    data = mass.packing(selected, {row[0]: evidence[row[0]] for row in selected}, receipt, (mode,),
                        trial, "RC3 selected bodies from crossing through preview")
    return dict(mergeHistory=merge_history(selected, blocks, checked), observed=observed_cuts(selected, rounds),
                traceSha256=past.digest(trace), checkedSha256=past.digest(checked), meterSha256=meter_sha,
                previewSha256=past.digest(receipt), observation=view, first=trace[cut], last=trace[-1], peers=4,
                phases=rates, relativeRounds=rounds, blueStride=handover[0], daaStride=handover[1], finalWidth=width,
                replay=history, cycleSensitivity=timing, packing=data, adopted=False, signingInput=False,
                scope="Historical replay includes the earlier profile. Sensitivity repeats score steps only, with no "
                      "deferrals, propagation, conflicts or time estimates. Fit and extended overlap. Only newOnly "
                      "is entirely subsequent. Packing keeps existing traffic and separate Court headroom.")
