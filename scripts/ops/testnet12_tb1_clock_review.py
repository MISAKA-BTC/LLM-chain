"""Compare unsigned TB1 schedules on actual T12 headers and isolated clock inputs.

Clock controls preserve observed DAA and timestamps but have no block IDs.
They cannot be supplied as evidence of a selected chain or a recovery.
"""
from hashlib import sha256
import json
from pathlib import Path
import sys

from tb1_common_recovery_request import PUBLIC_T12_RECOVERY, paid_final_window, public_paid_duty
from testnet12_blue_merges import BEAT, E, page_data, read, verify
from testnet12_public_fence_preflight import PROFILE_SHA256, require
from testnet12_tb1_history import ADOPTED_STAGE_POLICY_ID, project, replay_clock, samples


def controls(trace, blocks):
    synthetic = {name: [] for name in ("heartbeatMergesOnly", "unitBlue")}
    score = 0
    for i, (key, blue, daa, stamp) in enumerate(trace):
        if i:
            merges = blocks[key]["mergeSetBluesHashes"]
            prev = trace[i-1]
            require(merges and merges[0] == prev[0] and len(merges) == blue-prev[1], "wrong parent or blue jump")
            score += 1 + sum(blocks[k]["blockKind"] == BEAT for k in merges[1:])
        for name, value in (("heartbeatMergesOnly", score), ("unitBlue", i)):
            synthetic[name].append([None, value, daa, stamp])
    return {name: rows[::-1] for name, rows in synthetic.items()}


def summarize(result):
    return {k: result[k] for k in ("complete", "firstHold", "skippedBlue", "horizonDaa",
                                  "horizonHeaderMs", "paidTiming", "vss", "jointReady")}


def review(history, folder, capture, profile, binary, *reports):
    require(sha256(profile.read_bytes()).hexdigest() == PROFILE_SHA256, "wrong common duties")
    duty = read(profile)["palw_common_duty"]
    rules = dict(baseConsensusParamsId="4d2b4faf3ba1bfd740e374c7d6f9620bbd6a672ed87baad4700acb6d6fe14d9e",
                 initialRecoveryActivationDaa=24618, commonRolesActivationDaa=24618,
                 stagePolicyId=ADOPTED_STAGE_POLICY_ID)
    for group, fields in public_paid_duty(rules).items():
        require(all(duty[group][k] == v for k, v in fields.items()), "different public clock")
    prior = read(E/"shared-301.json")
    pins = []
    audit = sha256(binary.read_bytes()).hexdigest()
    records = [read(f) for f in reports]
    for sample, record in zip(prior["captures"], records, strict=True):
        obs, native = record["observation"], record["native"]
        require(record["profileSha256"] == PROFILE_SHA256 and record["auditSha256"] == audit
                and obs["captureSha256"] == sample["rpcSha256"] and record["nativeInputSha256"] == sample["nativeInputSha256"]
                and obs["point"] == sample["point"] and native["child"] == sample["child"]
                and native["copies"] == 3 and native["parent"] == obs["point"]["block"]
                and native["sharedSeats"]["ruleset"] == PUBLIC_T12_RECOVERY
                and len(record["rejectedViews"]) == 19 and len(record["rejectedNative"]) == 9, "unmatched native audit")
        for name in ("preview", "paidPreview"):
            require(native["sharedSeats"][name] == records[-1]["native"]["sharedSeats"][name], "different preview")
        pins.append(dict(daa=obs["point"]["daa"], nativeInputSha256=record["nativeInputSha256"]))
    proof = verify(folder, history, capture)
    require(proof == read(E/"blue-merges-302.json"), "different merge history")
    peers = [read(history/f"time{i}.json.gz") for i in (0, 1, 3)]
    trace = samples(peers, records[-1]["observation"]["point"])[::-1]
    clocks = controls(trace, page_data(folder/"0", peers[0]["who"], trace))
    result = {}
    for name in ("preview", "paidPreview"):
        preview = records[-1]["native"]["sharedSeats"][name]
        limits = preview["paidLimits"]
        require(limits["finalDaa"] == duty["court_clock"]["notice"]-duty["post_final"]["notice_width_daa"]
                and limits["adjudicationDaa"] == duty["court_clock"]["hard"], "different native clock")
        try:
            static = paid_final_window(preview["relativeRounds"], duty)
        except ValueError as reason:
            require("precedes PANEL release" in str(reason) and not limits["panelCanOpenByLatestFinal"], "unexpected refusal")
            static = dict(refused=str(reason))
        actual = project(records[-1], peers, paid=name == "paidPreview")
        result[name] = dict(rounds=preview["relativeRounds"], serviceUntilExclusive=preview["serviceUntilExclusive"],
                            nativeLimits=limits, initialWindow=static, selected=summarize(actual),
                            syntheticOnly={k: summarize(replay_clock(preview, rows)) for k, rows in clocks.items()})
    return dict(profileSha256=PROFILE_SHA256, ruleset=PUBLIC_T12_RECOVERY, auditSha256=audit, captures=pins,
                traceSha256=proof["traceSha256"], mergesSha256=proof["mergeSetsSha256"],
                syntheticSchedule=True, actualRecovery=False, actualJob=False, results=result)


if __name__ == "__main__":
    print(json.dumps(review(*map(Path, sys.argv[1:])), indent=2, sort_keys=True))
