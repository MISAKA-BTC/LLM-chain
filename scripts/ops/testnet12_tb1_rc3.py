"""Unsigned TB1 measurements after the dedicated T12 FirstEnrollmentV1 crossing."""
from concurrent.futures import ThreadPoolExecutor
from functools import partial
from hashlib import sha256
from itertools import pairwise

from testnet12_mad2_payments import canonical

import testnet12_tb1_native_preview as preview
import testnet12_tb1_successor_trace as old
from testnet12_mad2_first_preflight import STAGE, document, validate_overlay
from testnet12_mad2_follow import crossing
from testnet12_mad2_tip import candidate_from_reply
from testnet12_mad2_handoff import same
from testnet12_public_fence_preflight import IDENTITY, PROFILE_SHA256, require, uint

RELEASE = "706af6a39ed4db5d5d5843407142670c78d873bf0d93cc9ed4090aad91cf50eb"
PROFILE = "4c0b41eb0a59eef38c841be0a83dd270a967b6b1af5f452c9c0c94091021a9ed"


def pins(original, profile, release):
    require(sha256(original).hexdigest() == PROFILE_SHA256 and sha256(profile).hexdigest() == PROFILE
            and sha256(release).hexdigest() == RELEASE, "different T12 profile or release")
    successor = document(profile)
    validate_overlay(document(original), successor)
    stage, descriptor = successor[STAGE], document(release)
    require(stage["activation_daa"] == 32101 and stage["adoption_anchor"]["daa_score"] == 32100
            and descriptor["genesis"] == IDENTITY["genesis"] and descriptor["external_profile"]["profile_sha256"] == PROFILE,
            "wrong T12 activation")
    return dict(genesis=descriptor["genesis"], params=descriptor["consensus_params_fingerprint"],
                schedule=descriptor["consensus_schedule_id"]), stage


def collect(peers, expected, original, profile, release, *, mode=None):
    """Require a live match to four independently authenticated RC3 services and the actual boundary."""
    identity, stage = pins(original, profile, release)
    require(len(peers) == len(expected) == 4 and len({r["peer"] for r in expected}) == 4
            and all(r["peer"] and uint(r["importEpoch"]) and all(r[k] == v for k, v in identity.items())
                    for r in expected), "expected four RC3 generations")
    require(mode in (None, preview.PACE, preview.COMPACT, preview.WINDOW, preview.LATE_EXEC, preview.MERGE_EXEC, preview.POST_ENROLLMENT), "unreviewed TB1 trial")
    resources = preview.inputs()

    def observe(rpc, pinned):
        require(same(preview._pin(rpc, identity)[0], pinned), "different RC3 peer")
        child = crossing(rpc, stage)
        if mode is not None:
            who, row = preview._sample(rpc, resources, identity, (mode,))
        else:
            who, row = preview._sample(rpc, resources, identity)
        require(same(who, pinned) and row["point"]["blue"] > child["blue"] and row["point"]["daa"] >= child["daa"]
                and same(child, crossing(rpc, stage)), "changed RC3 generation or crossing")
        candidate = row["candidate"]
        reply = rpc.call("getBlockTemplate", dict(payAddress=preview.ADDRESS, extraData=[]))
        preview.recovery.check_recovery_template_slots(reply["block"])
        cut = dict(parents=candidate["parents"], virtualDaa=row["point"]["virtualDaa"])
        require(same(candidate_from_reply(reply, row["point"], candidate["palwStateRoot"], cut), candidate),
                "changed RC3 candidate")
        latest, cp, parents = preview._pin(rpc, identity)
        require(same(latest, pinned) and same(dict(cp, **identity), row["point"])
                and sorted(parents) == candidate["parents"], "RC3 tip moved")
        return who, dict(row, crossing=child)

    with ThreadPoolExecutor(4) as pool:
        observations = list(pool.map(observe, peers, expected))
    return dict(preview.summarize(observations, resources), profileSha256=PROFILE, releaseSha256=RELEASE)


def compare_clock(binary, profile, cases, reference):
    """Require identical native outputs for every observed and projected input under both profiles."""
    import json
    import subprocess
    from testnet12_registrant_observation import digest
    require(sha256(profile.read_bytes()).hexdigest() == PROFILE, "wrong RC3 clock parameters")
    data = b"".join(json.dumps(k).encode() + b"\n" for k in cases)
    lines = subprocess.check_output([str(binary), str(profile)], input=data).splitlines()
    require(len(lines) == reference["distinctInputs"] == len(cases) and
            digest([json.loads(line) for line in lines]) == reference["answersSha256"], "RC3 clock disagreement")


def crossing_index(trace, blocks, stage):
    anchor = stage["adoption_anchor"]
    matches = [i for i, row in enumerate(trace) if row[0] == anchor["block"]]
    require(len(matches) == 1 and matches[0] + 1 < len(trace), "missing or ambiguous RC3 anchor")
    i = matches[0]
    prev, child = trace[i:i+2]
    point = blocks[child[0]]
    require(prev[1:3] == [anchor["blue_score"], anchor["daa_score"]]
            and prev[2] < stage["activation_daa"] == child[2] and child[1] > prev[1]
            and point["selectedParentHash"] == prev[0] and point["header"]["palwStateRoot"] == anchor["palw_state"],
            "different RC3 boundary")
    return i+1


def extend(folder, expected, identity, prefix, blocks, checked, binary):
    """Rejoin the archived pre-crossing prefix with a four-source, restart-pinned extension."""
    from testnet12_public_fence_preflight import digest64
    end = old.read(folder/"end.json")
    require(len(end) == len(expected) == 4 and len({w["peer"] for w in expected}) == 4
            and all(w["peer"] and uint(w["importEpoch"]) and all(w[k] == v for k, v in identity.items())
                    for w in expected), "incomplete RC3 sources")
    view = end[0]["observation"]
    for i, (receipt, who) in enumerate(zip(end, expected, strict=True)):
        directory = folder/str(i)
        require(same(receipt, dict(who=who, observation=view)), "different RC3 observation")
        chain = old.read(directory/"trace.json")
        require(len(chain) >= 2 and chain[0] == prefix[-1]
                and chain[-1][:3] == [view["point"][k] for k in ("block", "blue", "daa")]
                and len({row[0] for row in chain}) == len(chain)
                and all(digest64(h) and uint(b) and uint(d) and uint(t) for h, b, d, t in chain),
                "wrong extension interval")
        part, raw = old.load_section(directory, who, chain)
        if i == 0:
            reference = chain, part, raw
        else:
            require(same(chain, reference[0]) and (part, raw) == reference[1:], "different RC3 bodies or trace")
    extra = old.verify_bodies(binary, raw)
    join = prefix[-1][0]
    require(blocks.keys() & part.keys() == {join} and blocks[join] == part[join] and checked[join] == extra[join],
            "inconsistent RC3 overlap")
    for key, blue, daa, timestamp in chain:
        h = part[key]["header"]
        require([blue, daa, timestamp] == [h["blueScore"], h["daaScore"], h["timestamp"]], "changed extension header")
    return prefix + chain[1:], blocks | part, checked | extra, view


def check_assets(view, baseline):
    require(sha256(canonical(baseline)).hexdigest() ==
            "3508d9aa3c6900a817eec5113f6f2c9b17aaa2d987818207cb1412284a4899d5", "different asset baseline")
    point = view["point"]
    current = dict(baseline, sink=point["block"], virtualDaa=point["virtualDaa"])
    require(sha256(canonical(current)).hexdigest() == view["assetsSha256"], "different RC3 balances")


def sensitivity(rows, plans, width):
    """Repeat measured score increments to cover both closes from each phase. No projected blocks."""
    from testnet12_tb1_cut_envelope import close_ranges
    steps = [(b[1]-a[1], b[2]-a[2]) for a, b in pairwise(rows)]
    delta = sum(d for _, d in steps)
    require(delta > 0 and all(b > 0 and d in (0, 1) for b, d in steps), "insufficient RC3 score history")
    horizon = max(plan["PANEL"]["releaseFromDaa"] for plan in plans.values())
    trace = [[None, 0, 0, None]]
    for _ in range(1 + (horizon + delta - 1)//delta):
        for blue, daa in steps:
            trace.append([None, trace[-1][1]+blue, trace[-1][2]+daa, None])
    tests = {}
    for name, plan in plans.items():
        result = close_ranges(trace, plan, width, origin_count=len(steps))
        require(result["complete"] == len(steps), "incomplete phase coverage")
        tests[name] = {k: result[k] for k in ("closePair", "insideBoth", "observedRanges", "maxPending")}
    return dict(blueDelta=sum(b for b, _ in steps), daaDelta=delta, phases=len(steps), scenarios=tests,
                scope="Cyclic repetition of score pairs only. Necessary close ranges only, without clock replay, "
                      "slot availability, signing or adoption. Not an observation or probability.")


def review(pages, earlier, folder, binary, original, profile, release, expected, baseline):
    from testnet12_tb1_history import increments
    identity, stage = pins(original.read_bytes(), profile.read_bytes(), release.read_bytes())
    prefix, blocks, checked, _ = old.capture(pages, earlier, binary)
    previous = old.read(old.E/"tb1-successor-trace-361.json")
    require(old.digest(prefix) == previous["traceSha256"] and old.digest(checked) == previous["checkedSha256"],
            "different prior TB1 measurement")
    trace, blocks, verified, view = extend(folder, expected, identity, prefix, blocks, checked, binary)
    check_assets(view, baseline)
    cut = crossing_index(trace, blocks, stage)
    require(same([view["models"], view["authorized"], view["committee"]], [7, 0, False]),
            "changed committee or authorizations")
    meta = dict(addedHeaders=len(trace)-len(prefix), addedBodies=len(verified)-len(checked), extensionPeers=4,
                extensionSha256=old.digest(trace[len(prefix)-1:]), prefixSha256=previous["traceSha256"])
    report = old.replay(pages, binary, original, trace, blocks, verified, meta,
                        verify_clock=partial(compare_clock, binary, profile))
    from testnet12_tb1_rolling_review import validate_trial
    source = old.read(pages/"lead.json")
    shared = source["native"]["sharedSeats"]
    plans = {}
    for mode in ("compact", "ready", "dense", "lead"):
        validate_trial(shared, source["observation"]["point"], mode=mode)
        plans[mode] = shared[mode+"Preview"]["relativeRounds"]
    report["periodicSensitivity"] = sensitivity(trace[cut:], plans, shared["paidPreview"]["paidLimits"]["finalDaa"])
    report.update(trackedBalancesUnchanged=True, committeeRegistered=view["committee"], miningAuthorized=view["authorized"],
                  rc3=identity, rc3ProfileSha256=PROFILE, releaseSha256=RELEASE, clockAgreement=True,
                  crossing=trace[cut], postCrossingHeaders=len(trace)-cut, postCrossingSteps=increments(trace[cut:]),
                  observation=view, scope="Historical prefix and four RC3 reads. Fixed trial schedules and conditional "
                  "empty-side deferrals only. No live TB1 assignment, adoption, authorization or signing.")
    return report
