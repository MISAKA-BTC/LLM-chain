"""Read-only T12 common recovery preview at an actual template, without signature or packet export."""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
import struct
from pathlib import Path
import sys

sys.path.append(str(Path(__file__).resolve().parents[1] / "drills"))

import tb1_common_recovery_request as recovery
from testnet12_tb1_initial_review import sources
from testnet12_tb1_full_room import E, read
from testnet12_mad2_handoff import same
from testnet12_mad2_tip import ADDRESS, boundary, check_candidate, post_root, read_candidate, gate, require
from testnet12_paid_producer import _pin

RULES = dict(baseConsensusParamsId="4d2b4faf3ba1bfd740e374c7d6f9620bbd6a672ed87baad4700acb6d6fe14d9e",
             initialRecoveryActivationDaa=24618, commonRolesActivationDaa=24618, stagePolicyId=recovery.ADOPTED_STAGE_POLICY_ID)
MODES = ("dense", "lead")
# Deliberately diagnostic domain. No committee has adopted these identifiers.
SUITE = recovery.hash_bytes("MISAKA/testnet-12/TB1/preview-only/suite/v1",
    b"AL-VSS/p521/4/1/ML-DSA-87/ML-KEM-768/AES-256-GCM/SHA3-512/SHAKE256").hex()
EXEC = recovery.hash_bytes("MISAKA/testnet-12/TB1/preview-only/EXEC/v1", bytes.fromhex(recovery.PUBLIC_T12_RECOVERY)).hex()
PANEL = recovery.hash_bytes("MISAKA/private/TB1/PANEL/stake-ticket/full-replay/v1", bytes([0, 0, 0, 1])).hex()
MAXIMUM = 3352
EXPOSURE = 100_000_000


def inputs():
    manifest, roster, _, _ = sources()
    data = bytes.fromhex(manifest["planBorshHex"])
    require(len(data) == 10520 and recovery.hash_bytes("MISAKA/private/TB1/isolated-bootstrap/v1", data).hex()
            == manifest["planId"] == roster["predecessor"] == recovery.PREDECESSOR
            and roster["genesis"] == recovery.GENESIS and roster["generation"] == 1
            and recovery.recovery_ruleset(RULES).hex() == recovery.PUBLIC_T12_RECOVERY, "wrong TB1 predecessor")
    seats = [{k: row[k] for k in ("operator", "transactionId", "index")} for row in roster["seats"]]
    keys = [read(E.parent / "testnet12-tb1-successor-public" / f"bond-{r['index']}.json") for r in seats]
    bindings = recovery.successor_key_bindings(seats, keys)
    require(same(bindings, roster["seats"]), "different public TB1 keys or operator order")
    profile = read(E.parent / "testnet12-tb1-stage-policy-ready-replay-candidate.json")
    recovery.reviewed_stage_policy(profile, RULES["stagePolicyId"], MAXIMUM)
    raw = (E/"tb1-full-room-317.json").read_bytes()
    require(sha256(raw).hexdigest() == "ed994dfeaf6c89746967b13b40c120704d2dcde6c08cf5a85c20165d403387de",
            "different TB1 schedule trials")
    return data, bindings, profile, json.loads(raw)["trials"]


# Unsigned sensitivity trial, frozen from the 32,101..32,130 score deltas.
# Keep the existing dense widths and all DAA deadlines. A 368-DAA service
# at 61 Blue per 29 DAA gives a rounded stride of 774.
PACE = "rc3-61-29"
PACE_STRIDE = 774
COMPACT = "compact"
# Diagnostic only. On the observed two-edges/DAA suffix, 394 is
# the latest EXEC close strictly before release 198 in both phases.
LATE_EXEC = "rc3-exec-394"
# Diagnostic counterexample to the no-merge cadence. Keep the same initial
# rounds and DAA windows. The successor stride changes the ROLE commitment.
MERGE_EXEC = "rc3-exec-394-stride-744"
# Offline and read-only RPC review only. The 32,102..32,148 interval
# spans 94 Blue per 46 DAA. Eight such intervals fit a service.
WINDOW = "rc3-94-46"
WINDOW_STRIDE = 8 * 94
# Read-only sensitivity trial for the post-enrollment RC3 history.
POST_ENROLLMENT = "rc3-exec-404-panel-421-stride-759"


def compact_rounds():
    raw = (E/"tb1-rolling-308.json").read_bytes()
    require(sha256(raw).hexdigest() == "9e1538dd781227d31cb63238ad8f1ad4810c901035f39b9b2e83b2dc4370969a",
            "changed pre-RC3 compact trial")
    return json.loads(raw)["relativeRounds"]


def late_exec_rounds():
    plan = compact_rounds()
    plan["EXEC"]["vssAndFreezeBlue"][-1] = 394
    return plan


def window_rounds():
    rounds = compact_rounds()
    for purpose, shift in (("EXEC", 8), ("PANEL", 8), ("ROLE", 12)):
        cuts = rounds[purpose]["vssAndFreezeBlue"]
        rounds[purpose]["vssAndFreezeBlue"] = [x + shift for x in cuts]
    return rounds


def pace_rounds(trials):
    dense = trials["dense"]["rounds"]
    positions = {"EXEC": (386, 410), "PANEL": (212, 430), "ROLE": (616, 640)}
    result = {}
    for name, (ready, freeze) in positions.items():
        cuts = dense[name]["vssAndFreezeBlue"]
        require([cuts[4]-x for x in cuts[:5]] == [164, 84, 56, 28, 0], "different dense stage widths")
        result[name] = dict(dense[name], vssAndFreezeBlue=[x-cuts[4]+ready for x in cuts[:5]]+[freeze])
    return result


def schedule(mode, anchor, candidate, bindings, trials):
    require(mode in (*MODES, PACE, COMPACT, WINDOW, LATE_EXEC, MERGE_EXEC, POST_ENROLLMENT) and gate.digest64(anchor) and gate.uint(candidate["daa"])
            and gate.uint(candidate["blue"]), "invalid preview inputs")
    d, b = candidate["daa"], candidate["blue"]
    if mode == PACE:
        stride, plan = PACE_STRIDE, pace_rounds(trials)
    elif mode == POST_ENROLLMENT:
        stride, plan = 759, window_rounds()
        plan["EXEC"]["vssAndFreezeBlue"][-1] = 404
        plan["PANEL"]["vssAndFreezeBlue"][-1] = 421
    elif mode == WINDOW:
        stride, plan = WINDOW_STRIDE, window_rounds()
    elif mode in (LATE_EXEC, MERGE_EXEC):
        stride, plan = (744 if mode == MERGE_EXEC else 736), late_exec_rounds()
    elif mode == COMPACT:
        stride, plan = 736, compact_rounds()
    else:
        stride, plan = 1218, trials[mode]["rounds"]
    rounds = {}
    opening = bytearray()
    for name, policy in (("EXEC", EXEC), ("PANEL", PANEL), ("ROLE", "00"*64)):
        relative = plan[name]
        cuts = [b + n for n in relative["vssAndFreezeBlue"]]
        begin, end = d+relative["releaseFromDaa"], d+relative["deadlineExclusiveDaa"]
        rounds[name] = dict(vssAndFreezeBlue=cuts, releaseFromDaa=begin, deadlineExclusiveDaa=end, freezePolicy=policy)
        opening.extend(struct.pack("<8Q", *(x+stride for x in cuts), begin+368, end+368))
        opening.extend(bytes.fromhex(policy))
    opening.extend(struct.pack("<QQ", stride, 368))
    commitment = recovery.hash_bytes("MISAKA/TB1/common-role/rolling-schedule/v1", opening)
    terms = dict(next_suite=SUITE, next_schedule=commitment.hex(), service_from_daa=d+368,
                 service_until_exclusive=d+736, evidence_until_exclusive=d+880, exposure_sompi=EXPOSURE,
                 max_candidates=MAXIMUM)
    policy = bytes.fromhex(SUITE)+commitment+struct.pack("<4QI", d+368, d+736, d+880, EXPOSURE, MAXIMUM)
    rounds["ROLE"]["freezePolicy"] = recovery.hash_bytes("MISAKA/TB1/common-role/terms/v1", policy).hex()
    seats = [{k: r[k] for k in ("operator", "transactionId", "index")} for r in bindings]
    proposal = dict(ruleset=dict(RULES), stableAnchor=anchor, validFromDaa=d, deadlineExclusiveDaa=d+16,
                    suite=SUITE, seats=seats, rounds=rounds, serviceFromDaa=d+16, serviceUntilExclusive=d+368,
                    evidenceUntilExclusive=d+512, exposureSompi=EXPOSURE, maxCandidates=MAXIMUM)
    return proposal, terms, bytes(opening)


def fixed_calendar(body, opening, candidate, schedule_hash):
    """Decode the key-bound recovery. Only project a uniform first transition.

    ScheduleOpening::next fixes the stride *after* the first successor.
    A distinct first transition would need its own timing simulation.
    """
    require(len(body) == 1708 and len(opening) == 400, "wrong calendar size")
    stride, service = struct.unpack_from("<QQ", opening, 384)
    daa, blue = candidate["daa"], candidate["blue"]
    # body_for: genesis, ruleset, predecessor, epoch, anchor, request bounds,
    # first plan (suite, roster, three rounds), suite, schedule and duty terms.
    start = 64 + 32 + 64 + 8 + 64
    plan = start + 16
    terms = plan + 512 + 128
    require(stride > 0 and service == 368 and struct.unpack_from("<QQ", body, start) == (daa, daa+16)
            and struct.unpack_from("<QQ", body, terms) == (daa+16, daa+service),
            "nonuniform recovery calendar")
    commitment = recovery.hash_bytes("MISAKA/TB1/common-role/rolling-schedule/v1", opening)
    require(commitment.hex() == schedule_hash, "different successor opening")
    encoded = bytes.fromhex(SUITE) + commitment + struct.pack(
        "<4QI", daa+service, daa+2*service, daa+2*service+144, EXPOSURE, MAXIMUM)
    role = recovery.hash_bytes("MISAKA/TB1/common-role/terms/v1", encoded)
    require(body[plan+512-64:plan+512] == role, "different committed ROLE terms")
    rounds = {}
    for i, purpose in enumerate(("EXEC", "PANEL", "ROLE")):
        offset = plan + 128 + 128*i
        *cuts, release, expiry = struct.unpack_from("<8Q", body, offset)
        policy = body[offset+64:offset+128]
        if purpose == "ROLE":
            policy = bytes(64)
        expected = struct.pack("<8Q", *(x+stride for x in cuts), release+service, expiry+service) + policy
        require(opening[128*i:128*(i+1)] == expected, "nonuniform first successor")
        rounds[purpose] = dict(vssAndFreezeBlue=[x-blue for x in cuts],
                               releaseFromDaa=release-daa, deadlineExclusiveDaa=expiry-daa)
    return rounds, (stride, service)


def _prepare(mode, point, candidate, anchor, resources):
    check_candidate(candidate, point, candidate["palwStateRoot"], point["virtualDaa"])
    manifest, bindings, profile, trials = resources
    proposal, terms, opening = schedule(mode, anchor, candidate, bindings, trials)
    release = struct.unpack_from("<Q", manifest, 64+4*2592+6*8)[0]
    body = recovery.body_for(proposal, release) + b"".join(bytes.fromhex(r["keyCommitment"]) for r in bindings)
    require(len(body) == 1708, "wrong key-bound recovery size")
    fixed_calendar(body, opening, candidate, terms["next_schedule"])
    recovery.check_public_carriers(profile, proposal)
    single = recovery.single_assignment_capacity(profile, proposal)
    duty = recovery.public_paid_duty(RULES)
    initial = recovery.paid_final_window(proposal["rounds"], duty)
    calendars = {}
    for label, bounded in (("general", False), ("validated", True)):
        report = recovery.review_role_continuation(proposal, terms, opening, profile,
                                                   paid_duty=duty, validated_t12=bounded, parent_carriage=True)
        require(report["paidOriginalWindow"]["fitsEarliestOriginal"], "missing successor intake")
        calendars[label] = report["projectedReplayCalendar"]
    capacity = recovery.capacity_review(proposal, short_freeze=True, authenticated_handover=True)
    require(capacity["paidOriginalWindow"]["fitsEarliestOriginal"],
            "missing initial paid intake")
    result = dict(mode=mode, bodySha256=sha256(body).hexdigest(), firstSuccessor=terms["next_schedule"],
                initial=initial, single=single, calendars=calendars, original=capacity["paidOriginalWindow"],
                packingLowerBound=capacity["initialCarrierPacking"]["minimumBlocks"],
                externalMass=recovery.external_mass_review(profile, None))
    return result, body, opening


def preview(rpc, mode, point, candidate, anchor, resources):
    result, body, _ = _prepare(mode, point, candidate, anchor, resources)
    manifest = resources[0]
    answer = recovery.review_selected_assignment(rpc, body, manifest, b"", pay_address=ADDRESS,
                                                 expected_candidate=candidate)
    require(answer["point"] == point["block"] and answer["daa"] == point["daa"]
            and same(answer["candidateClock"], [candidate["daa"], candidate["blue"]])
            and answer["committedRoot"] == candidate["palwStateRoot"], "different TB1 preview parent or clock")
    return dict(result, native=answer)


def stable_anchor(rpc, point):
    tip = point["block"]

    def query(anchor):
        reply = rpc.call("getPalwFenceSchedule", dict(view="tb1-recovery-anchor", key=tip+"/"+anchor))
        require(reply["available"] is True and reply["found"] is True and gate.uint(reply["nowDaa"])
                and reply["nowDaa"] == point["daa"], "unavailable or stale TB1 anchor")
        value = json.loads(reply["viewJson"], object_pairs_hook=gate.unique_object)
        require(value["point"] == tip and value["anchor"] == anchor and gate.digest64(value["parentFinalityPoint"]),
                "different TB1 anchor query")
        return value

    root = query(tip)["parentFinalityPoint"]
    status = query(root)
    require(root != tip and status["parentFinalityPoint"] == root and status["stable"] is True, "unstable TB1 anchor")
    return root


def sample(rpc, resources):
    return _sample(rpc, resources, gate.IDENTITY)


def _sample(rpc, resources, identity, modes=MODES):
    require(modes in (MODES, (PACE,), (COMPACT,), (WINDOW,), (LATE_EXEC,), (MERGE_EXEC,), (POST_ENROLLMENT,)), "unknown TB1 preview group")
    who, cp, parents = _pin(rpc, identity)
    point = dict(cp, **identity)
    cut = boundary(rpc)
    epoch = who["importEpoch"]
    require(cut["sink"] == cp["block"] and cut["virtualDaa"] == cp["virtualDaa"]
            and cut["importState"]["importSessionEpoch"] == epoch, "different selected parent")
    root = post_root(rpc, point, epoch)
    candidate = read_candidate(rpc, point, root, cut)
    anchor = stable_anchor(rpc, point)
    trials = [preview(rpc, name, point, candidate, anchor, resources) for name in modes]
    require(len({t["native"]["assignment"] for t in trials}) == len(modes), "trial assignment collision")
    require(same(read_candidate(rpc, point, root, cut), candidate) and post_root(rpc, point, epoch) == root
            and same(boundary(rpc), cut) and same(_pin(rpc, identity), (who, cp, parents)), "changed TB1 preview")
    return who, dict(point=point, candidate=candidate, stableAnchor=anchor, trials=trials)


def collect(peers):
    require(len(peers) in (3, 4), "expected three or four ordinary peers")
    resources = inputs()
    with ThreadPoolExecutor(len(peers)) as pool:
        observations = list(pool.map(lambda rpc: sample(rpc, resources), peers))
    return summarize(observations, resources)


def summarize(observations, resources):
    first = observations[0][1]
    require(len({who["peer"] for who, _ in observations}) == len(observations)
            and all(same(first, row) for _, row in observations), "different TB1 preview peers or evidence")
    return dict(**first, network="testnet-12", matchingPeers=len(observations), reviewedBindings=len(resources[1]),
                bodyBytes=1708, manifestBytes=len(resources[0]), previewOnly=True, adopted=False,
                suite=SUITE, execPolicy=EXEC, illustrativeExposureSompi=EXPOSURE, maxCandidates=MAXIMUM,
                signingAuthorized=False, submitted=False, protectedMassConfirmed=False)
