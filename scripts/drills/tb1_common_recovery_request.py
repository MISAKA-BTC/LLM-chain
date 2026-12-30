"""Inspect testnet-12 recovery proposals or assemble a key-bound TB1RCV03 certificate offline.

The proposal JSON has a ruleset object, stableAnchor, validFromDaa, deadlineExclusiveDaa,
suite, seats, rounds, serviceFromDaa, serviceUntilExclusive, evidenceUntilExclusive,
exposureSompi and maxCandidates. Supply four operator-sorted seats, each with an
operator, transactionId and index. Each EXEC/PANEL/ROLE round specifies six
vssAndFreezeBlue cuts, releaseFromDaa, deadlineExclusiveDaa and freezePolicy.
The ruleset contains baseConsensusParamsId, initialRecoveryActivationDaa,
commonRolesActivationDaa and stagePolicyId from the adopted configuration.
Hashes use canonical lowercase hex. Sign the raw --body-out bytes with pure
ML-DSA-87 and the exact printed context. The published predecessor manifest
supplies verification keys. The program uses public data only.
For offline G1 candidate review use --unsigned-g1 --help as a separate mode.
That mode can neither export signable bytes nor contact a node.
"""
import argparse
import hashlib
import json
import struct
import subprocess
from pathlib import Path

from tb1_public_carrier_capacity import check_public_carriers
from tb1_recovery_request import (
    COMMON_RECOVERY_CONTEXT, KEY_BOUND_RECOVERY_CONTEXT, GENESIS, PREDECESSOR,
    TESTNET12_BLOCK_MASS, carrier_load, digest, peak_interval_load, public_capacity_review, public_vss_shapes, release_batch_bytes, verify_detached,
    observe_timing, publication_depths, timing_review, timing_windows,
)


ADOPTED_STAGE_POLICY_ID = 'c1667795e9b7244945c5b42ec80a86d42800b05a661d6b19572bd44939609774a78cd8399158210039bb7891fefef4c32dbc4bc8a3a8ebf31236b84b0501b830'
SHORT_DEVNET_STAGE_POLICY_ID = '947ceeea1de114f33b3510fa50ec4f64ea7489644fd899ff4e8e879308fa58657b758bf90d0602fb78326ca04f20b432514e61b6276749f683b65811c08c438c'


def hash_bytes(domain, data):
    return hashlib.sha3_512(domain.encode('ascii') + data).digest()


def uint(value, bits=64):
    if type(value) is not int or not 0 <= value < 2**bits:
        raise ValueError(f'expected an unsigned {bits}-bit integer')
    return value


def _isolated_check(ok, message):
    if not ok:
        raise ValueError(message)


def succession_bytes(plan):
    """Schedule::valid and the exact fixed-array Borsh body for Schedule::commit."""
    fields(plan, "calendars open close service exposure_sompi max_candidates max_edges resources opportunities")

    def array(value, n):
        _isolated_check(isinstance(value, list) and len(value) == n, "invalid succession array")
        return value

    def vector(value, n):
        return [uint(x) for x in array(value, n)]

    def rows(name, n):
        return [vector(row, 3) for row in array(plan[name], n)]

    calendars = array(plan["calendars"], 2)
    _isolated_check(all(type(key) is str for key in calendars) and calendars[0] != calendars[1],
                    "expected distinct succession calendar commitments")
    wire = b"".join(digest(key, 64) for key in calendars)
    starts, closes, service = rows("open", 2), rows("close", 2), rows("service", 3)
    exposure = uint(plan["exposure_sompi"])
    maximum, edges = uint(plan["max_candidates"], 32), uint(plan["max_edges"], 32)
    resources, opportunities = vector(plan["resources"], 6), vector(plan["opportunities"], 3)
    _isolated_check(maximum >= 4 and edges and exposure and all(resources) and all(opportunities),
                    "invalid succession resource bounds")
    for index, (a, b, c) in enumerate(service):
        _isolated_check(closes[int(index == 2)][0] <= a < b <= c, "invalid succession service window")
    for i, (start, close) in enumerate(zip(starts, closes, strict=True)):
        demand = (4 if i == 0 else 2) * maximum
        _isolated_check(start[1] >= start[2] and close[2] <= edges
                        and all(b - a >= demand for a, b in zip(start, close, strict=True)),
                        "insufficient succession intake positions")
    clocks = [v for row in starts + closes + service for v in row]
    return wire + struct.pack("<22QII9Q", *clocks, exposure, maximum, edges, *resources, *opportunities)


def check_role_release_order(rules, role):
    """Check the predecessor when the caller has the native ROLE metadata."""
    if role is None:
        _isolated_check("succession" not in rules, "succession requires ROLE release V2")
        return
    descriptor = role["descriptor"]
    _isolated_check(descriptor["genesis"] == rules["genesis"]
                    and 0 < uint(descriptor["activation_daa"]) < uint(rules["activation_daa"]) < 2**64-1,
                    "generation must follow ROLE release V2")


def isolated_follow_bytes(text):
    """Match Plan::decode including checked u64 endpoint arithmetic."""
    _isolated_check(isinstance(text, str) and len(text) == 608, "invalid follow plan length")
    raw = digest(text, 304)
    tag, phase, *words = struct.unpack("<8s37Q", raw)
    _isolated_check(tag == b"TB1FPL01", "invalid follow plan tag")
    for offset in (0, phase):
        previous = None
        for i in range(0, 36, 12):
            lo, hi, width, marker = words[i:i+4]
            _isolated_check(0 < lo <= hi and width and marker == 1, "invalid follow window")
            start = max(lo, hi - offset)
            _isolated_check(previous is None or previous < start, "missing accepting child")
            previous = uint(start + width)
    return raw


# Same ordered extensions as Rules::calendar_id. This is a private
# inspection tool. The public T12 signing contract remains unchanged.
ISOLATED_CONTROLS = (
    ("candidate_intent", "intent/v1"),
    ("bounded_role_controls", "funded-controls/v1"),
    ("protected_key_intake", "protected-key-intake/v1"),
    ("shared_job_capacity", "shared-job-capacity/v1"),
)


def isolated_generation_rule_id(rules):
    """Inspection only. Do not change the legacy signing or public review path."""
    if "succession" in rules:
        base = rules.copy()
        schedule = base.pop("succession")
        _isolated_check(base["genesis"] != GENESIS and base.get("bounded_role_controls") is True
                        and 0 < uint(base["activation_daa"]) < 2**64-1, "succession requires private funded ROLE rules")
        old = bytes.fromhex(isolated_generation_rule_id(base))
        return hash_bytes("MISAKA/TB1/selected-generation/succession/v1", old + succession_bytes(schedule)).hex()
    if not any(name in rules for name, _ in ISOLATED_CONTROLS[2:]) and "edge_commitments" not in rules and "follow_plan" not in rules:
        return generation_rule_id(rules)
    base = dict(rules)
    _isolated_check(base.get("receipt_calendar") is True and "restart" in base and base["genesis"] != GENESIS,
            "isolated receipt and restart required")
    flags = [base.pop(k, False) for k, _ in ISOLATED_CONTROLS]
    _isolated_check(all(type(v) is bool for v in flags) and all(not b or a for a,b in zip(flags, flags[1:])),
            "missing ROLE protection prerequisite")
    ids = base.pop("edge_commitments", None)
    if "edge_commitments" in rules or "follow_plan" in rules:
        _isolated_check(isinstance(ids, list) and len(ids) == 3 and all(isinstance(v, str) for v in ids)
                and len(set(ids)) == 3, "expected three distinct isolated service commitments")
    plan = isolated_follow_bytes(base.pop("follow_plan")) if "follow_plan" in base else None
    generation_rule_id(base)  # validate the complete original envelope, including restart
    restart = base.pop("restart")
    domain = "MISAKA/TB1/selected-generation/"
    if flags[2]:
        _isolated_check(all(uint(row[0] + base["max_shift"]) >= 11 for row in base["blue_after_result"]),
                "insufficient protected KEY positions")
    calendar = bytes.fromhex(generation_rule_id(base))
    if ids is not None:
        calendar = hash_bytes(domain + "edges/v1", calendar + b"".join(digest(v, 64) for v in ids))
    if plan is not None:
        calendar = hash_bytes(domain + "follow/v1", calendar + plan)
    for enabled, (_, suffix) in zip(flags, ISOLATED_CONTROLS, strict=True):
        if enabled:
            calendar = hash_bytes(domain + suffix, calendar)
    offsets = struct.pack("<3Q", restart["normal_until_offset"], restart["from_offset"], restart["until_offset"])
    return hash_bytes(domain + "restart/v1", calendar + offsets).hex()


def isolated_generation_bytes(generation):
    """Pin both independent activations without reinterpreting old signed inputs."""
    def canonical(value):
        return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()

    rules = generation['rules']
    if 'succession' in rules:
        isolated_generation_rule_id(rules)
    if 'firstExecV4Daa' not in generation:
        return canonical(rules)
    at = generation['firstExecV4Daa']
    _isolated_check(type(at) is int and at == 142 and rules['activation_daa'] == 141
            and rules['genesis'] != GENESIS and rules.get('receipt_calendar') is True
            and all(rules.get(k) for k in ('edge_commitments', 'follow_plan', 'restart')),
            'first EXEC requires fresh private TB1 edge rules')
    return canonical(dict(tb1=rules, first_exec_v4_daa=at))


def generation_rule_id(rules):
    if isinstance(rules, dict) and "succession" in rules:
        return isolated_generation_rule_id(rules)
    optional = "".join(" " + name for name in ("receipt_calendar", "restart", "candidate_intent", "bounded_role_controls") if isinstance(rules, dict) and name in rules)
    fields(rules, "prior_params prior_schedule genesis activation_daa blue_after_result daa_after_start max_shift" + optional)
    receipt = rules.get("receipt_calendar", False)
    if type(receipt) is not bool:
        raise ValueError("expected a boolean receipt calendar")
    cuts, windows = rules["blue_after_result"], rules["daa_after_start"]
    if not (isinstance(cuts, list) and isinstance(windows, list)
            and all(isinstance(row, list) and all(type(n) is int for n in row) for row in cuts+windows)
            and len(cuts) == len(windows) == 3 and uint(rules["max_shift"], 8) <= 15
            and all(len(row) == 6 and row[0] >= 8 and all(a < b for a, b in zip(row, row[1:])) for row in cuts)
            and cuts[0][-1] >= max(cuts[0][4], cuts[1][4])+(3 if receipt else 2) and cuts[0][-1]+9 <= cuts[1][-1] < cuts[2][-1]
            and all(len(row) == 2 and 0 < row[0] < row[1] for row in windows)
            and windows[0][1] <= windows[1][0] and windows[1][1] <= windows[2][0]):
        raise ValueError("invalid generation envelope")
    prior = digest(rules["prior_params"], 32) + digest(rules["prior_schedule"], 32) + digest(rules["genesis"], 64)
    values = [rules["activation_daa"], *(n for row in cuts+windows for n in row)]
    wire = prior + struct.pack("<25QB", *map(uint, values), rules["max_shift"])
    domain = "MISAKA/TB1/selected-generation/"
    calendar = hash_bytes(domain + ("rules/v2" if receipt else "rules/v1"), wire)
    intent = rules.get("candidate_intent", False)
    if type(intent) is not bool or intent and not (receipt and "restart" in rules):
        raise ValueError("candidate consent requires receipt calendar and preauthorized restart")
    if intent:
        calendar = hash_bytes(domain + "intent/v1", calendar)
    bounded = rules.get("bounded_role_controls", False)
    if type(bounded) is not bool or bounded and not intent:
        raise ValueError("bounded ROLE carriers require candidate consent")
    if bounded:
        calendar = hash_bytes(domain + "funded-controls/v1", calendar)
    if "restart" not in rules:
        return calendar.hex()
    restart = rules["restart"]
    names = "normal_until_offset from_offset until_offset"
    fields(restart, names)
    normal, start, end = (uint(restart[k]) for k in names.split())
    if not 0 < normal <= start < end <= windows[0][0]:
        raise ValueError("invalid TB1 restart windows")
    return hash_bytes(domain + "restart/v1", calendar + struct.pack("<3Q", normal, start, end)).hex()


def review_generation_opening(proposal, terms, rules, opening, result_blue, shift):
    """Compare one Rules::candidate after terms review. No inference about selection or capacity."""
    start = uint(terms["service_from_daa"])
    span = uint(terms["service_until_exclusive"]) - start
    if (terms["next_schedule"] != generation_rule_id(rules) or uint(shift, 8) > rules["max_shift"]
            or rules["daa_after_start"][2][1] > span or len(opening) != 400):
        raise ValueError("invalid G1 opening, commitment or shift")
    origin = uint(result_blue)
    if origin <= proposal["rounds"]["ROLE"]["vssAndFreezeBlue"][-1]:
        raise ValueError("ROLE result must follow the initial ROLE cut")
    expected = bytearray()
    for purpose, cuts, window in zip(("EXEC", "PANEL", "ROLE"), rules["blue_after_result"],
                                     rules["daa_after_start"], strict=True):
        expected.extend(struct.pack("<8Q", *(uint(origin + n + shift) for n in cuts),
                                    *(uint(start + n) for n in window)))
        expected.extend(bytes(64) if purpose == "ROLE" else digest(proposal["rounds"][purpose]["freezePolicy"], 64))
    expected.extend(struct.pack("<QQ", 0, span))
    if opening != expected:
        raise ValueError("G1 opening differs from the derived rounds or stride")
    return dict(openingSha256=hashlib.sha256(opening).hexdigest(), roleResultBlue=origin, shift=shift,
                blueStride=0, daaStride=span, selectedResultConfirmed=False, firstAdmissibleShiftConfirmed=False)


def fields(obj, names):
    if not isinstance(obj, dict) or set(obj) != set(names.split()):
        raise ValueError(f'expected exactly these fields: {names}')


def public_evidence_bytes(max_candidates):
    """Retained logical bytes for one authenticated assignment under RFC-0006."""
    vss = sum(count * size for _, count, size in public_vss_shapes(COMMON_SIGNATURE_BYTES))
    common = vss + SHORT_FREEZE_BYTES + release_batch_bytes(4, 4, COMMON_SIGNATURE_BYTES) + 8 + 2 * 64
    filings = 4 * (3 * 64 + 4 + 8 + release_batch_bytes(2, 4, COMMON_SIGNATURE_BYTES))
    ready_cut = 2 * 64 + 4 * (1 + 2 * 64) + 4
    joint_receipt = 3 * 64 + 2 * ready_cut
    prepared_row = 3 * 64
    extra = {'EXEC': 8 + 64 + joint_receipt + prepared_row, 'PANEL': 0, 'ROLE': 4 * (COMMON_KEY_BODY_BYTES + 64 + 8) + filings + 236 + HANDOVER_BYTES + INITIAL_PROOF_STOCK + 489 + 132 * uint(max_candidates, 32) + 784}
    return {purpose: common + size for purpose, size in extra.items()}


def reviewed_stage_policy(profile, expected_id, max_candidates=4):
    """Encode the exact Rust stage_capacity::Policy fields in Borsh order."""
    short = isinstance(profile, dict) and 'publicationPolicy' in profile
    original_window = isinstance(profile, dict) and 'originalWindow' in profile
    fields(profile, 'partition phases maxOpenAssignments' + (' publicationPolicy' if short else '')
           + (' originalWindow' if original_window else ''))
    if original_window and (profile['originalWindow'] is not True or profile.get('publicationPolicy') != 'TB1HCR01'):
        raise ValueError('the Original window requires the authenticated handover policy')
    if short and profile['publicationPolicy'] not in ('TB1SFR01', 'TB1HCR01'):
        raise ValueError('unknown TB1 publication policy')
    phases = profile['phases']
    fields(phases, 'EXEC PANEL ROLE')
    encoded = bytearray()

    def append_resources(row):
        if not isinstance(row, list) or len(row) != 6:
            raise ValueError('expected six resource columns per TB1 slice')
        encoded.extend(struct.pack('<6Q', *(uint(value) for value in row)))

    append_resources(profile['partition'])
    for purpose in ('EXEC', 'PANEL', 'ROLE'):
        if not isinstance(phases[purpose], list) or len(phases[purpose]) != 9:
            raise ValueError('expected nine ordered TB1 phases per purpose')
        for row in phases[purpose]:
            append_resources(row)
    encoded.extend(struct.pack('<H', uint(profile['maxOpenAssignments'], 16)))
    domain = 'MISAKA/TB1/stage-capacity-policy/short-freeze/v1' if short else 'MISAKA/TB1/stage-capacity-policy/v1'
    if profile.get("publicationPolicy") == "TB1HCR01":
        domain = "MISAKA/TB1/stage-capacity-policy/authenticated-handover/v1"
    if original_window:
        domain = "MISAKA/TB1/stage-capacity-policy/authenticated-original/v1"
    actual = hash_bytes(domain, encoded)
    if actual != digest(expected_id, 64):
        raise ValueError('stage resource table differs from the proposed signed policy')
    if short:
        load = carrier_load(1, SHORT_FREEZE_BYTES)
        for purpose, stages in phases.items():
            compute, transient, _, _, transport, _ = stages[7]
            if compute < load['computeMass'] or transient < load['transientMass'] or transport < SHORT_FREEZE_BYTES:
                raise ValueError(f'{purpose} certificate slice cannot carry TB1SFR01')
    if profile.get('publicationPolicy') == 'TB1HCR01':
        if not phases['EXEC'][5][2]:
            raise ValueError('joint Ready needs verifier work in the EXEC freeze slice')
        if not profile['partition'][2] or any(not stages[i][2] for stages in phases.values() for i in (0, 1, 2, 3, 4, 6, 7)):
            raise ValueError('authenticated TB1 requires verifier work for private exchange, public VSS, release and certificate')
        load = carrier_load(1, HANDOVER_BYTES)
        compute, transient, _, _, transport, _ = phases['ROLE'][7]
        if compute < load['computeMass'] or transient < load['transientMass'] or transport < HANDOVER_BYTES:
            raise ValueError('ROLE certificate slice cannot carry TB1HCR01')
        minima = public_evidence_bytes(max_candidates)
        for purpose, stages in phases.items():
            minimum = minima[purpose]
            if stages[8][5] < minimum:
                raise ValueError(f'{purpose} retention slice needs at least {minimum} bytes of public evidence')
        if sum(stages[8][5] for stages in phases.values()) > profile['partition'][5]:
            raise ValueError('TB1 retention partition cannot fit the three simultaneous purpose reservations')
    return dict(stagePolicyId=actual.hex(), encodedBytes=len(encoded), profile=profile)


def assignment_windows(profile, proposal, accepted_blue, accepted_daa):
    if profile['maxOpenAssignments'] == 0:
        raise ValueError('no open TB1 assignment fits the profile')
    blue, daa = [], []
    for purpose, stages in profile['phases'].items():
        schedule = proposal['rounds'][purpose]
        cuts = schedule['vssAndFreezeBlue']
        if (len(cuts) != 6 or accepted_blue >= cuts[0] or cuts[-1] >= 2**64 - 1
                or any(left >= right for left, right in zip(cuts, cuts[1:]))):
            raise ValueError(f'{purpose} has no representable preparation window')
        if not accepted_daa < schedule['releaseFromDaa'] < schedule['deadlineExclusiveDaa'] <= proposal['evidenceUntilExclusive']:
            raise ValueError(f'{purpose} release window must follow acceptance and fit within evidence retention')
        ends = [n + 1 for n in cuts]
        for phase, (start, end) in enumerate(zip([accepted_blue] + ends[:-1], ends)):
            blue.append((start, end, stages[phase]))
        for phase in (6, 7):
            daa.append((schedule['releaseFromDaa'], schedule['deadlineExclusiveDaa'], stages[phase]))
        daa.append((accepted_daa, proposal['evidenceUntilExclusive'], stages[8]))
        if not stages[8][5] or any(not any(row) for row in stages):
            raise ValueError(f'{purpose} has an empty stage or no retained storage')

    return blue, daa


def axis_peak(windows):
    starts = {start for start, _, _ in windows}
    return [max(sum(row[i] for lo, hi, row in windows if lo <= start < hi) for start in starts)
            for i in range(6)]


def calendar_capacity(profile, blue, daa, *, require_fit=True):
    blue_peak, daa_peak = axis_peak(blue), axis_peak(daa)
    required = [b + d for b, d in zip(blue_peak, daa_peak)]
    for i, (need, limit) in enumerate(zip(required, profile['partition'])):
        if require_fit and need > limit:
            raise ValueError(f'TB1 column {i}: calendar needs {need}, partition allows {limit}')
    return dict(bluePeak=blue_peak, daaPeak=daa_peak, required=required,
                partitionRemaining=[limit - need for need, limit in zip(required, profile['partition'])])


def single_assignment_capacity(profile, proposal):
    """Peak for this signed schedule alone, in native reservation column order."""
    return calendar_capacity(profile, *assignment_windows(profile, proposal, 0, proposal['validFromDaa']))


def certificate_overlap_capacity(profile, predecessor, successor, *, initial=None, require_fit=True):
    """Necessary capacity at ordinary certification, before the old ROLE window ends."""
    role = predecessor['rounds']['ROLE']
    end = min(role['deadlineExclusiveDaa'], predecessor['serviceUntilExclusive'])
    if role['releaseFromDaa'] >= end:
        raise ValueError('no predecessor ROLE window for the handover certificate')
    if profile['maxOpenAssignments'] < 2:
        raise ValueError('handover certification requires two simultaneous TB1 assignments')
    # The latest legal cut on each independent axis minimizes outstanding work.
    # A selected block at this pair is not guaranteed to exist.
    daa = end - 1
    blue = min(r['vssAndFreezeBlue'][0] for r in successor['rounds'].values()) - 1
    old_blue, old_daa = assignment_windows(profile, predecessor, 0, predecessor['validFromDaa'])
    new_blue, new_daa = assignment_windows(profile, successor, blue, daa)
    def remaining(windows, now):
        return [(max(lo, now), hi, row) for lo, hi, row in windows if hi > now]
    blue_windows = remaining(old_blue, blue) + new_blue
    daa_windows = remaining(old_daa, daa) + new_daa
    assignments = 2
    if initial is not None:
        initial_blue, initial_daa = assignment_windows(profile, initial, 0, initial['validFromDaa'])
        retained_blue = remaining(initial_blue, blue)
        retained_daa = remaining(initial_daa, daa)
        if retained_blue or retained_daa:
            assignments += 1
            blue_windows += retained_blue
            daa_windows += retained_daa
    if assignments > profile['maxOpenAssignments']:
        raise ValueError(f'handover certification needs {assignments} open assignments including initial recovery')
    result = calendar_capacity(profile, blue_windows, daa_windows, require_fit=require_fit)
    result['minimumOpenAssignments'] = assignments
    # An unresolved case extends every phase-8 slice belonging to that assignment.
    horizon = max(hi for _, hi, _ in daa_windows)
    def case_extension(plan):
        return [(max(daa, plan['evidenceUntilExclusive']), horizon, stages[8])
                for stages in profile['phases'].values() if plan['evidenceUntilExclusive'] < horizon]
    def protected_report(windows, count):
        protected = calendar_capacity(profile, blue_windows, windows, require_fit=False)
        return dict(required=protected['required'], minimumOpenAssignments=count,
                    additionalPartitionNeeded=[max(0, -margin) for margin in protected['partitionRemaining']],
                    fits=count <= profile['maxOpenAssignments'] and all(m >= 0 for m in protected['partitionRemaining']))
    with_case = daa_windows + case_extension(predecessor)
    result['withPredecessorCaseStillOpen'] = protected_report(with_case, assignments)
    if initial is not None:
        result['withInitialAndPredecessorCasesStillOpen'] = protected_report(with_case + case_extension(initial), 3)
    return result


def rolling_retention_floor(profile, rounds, evidence, daa_stride, blue_stride):
    """Mandatory phase-8 reservations at a rolling certificate, even without open cases."""
    latest = rounds['ROLE']['deadlineExclusiveDaa'] - 1
    # At this generation's latest possible certificate, generation -k still
    # holds its materials exactly when evidence - k * daa_stride > latest.
    older = (evidence - latest - 1) // daa_stride
    last_cut = max(row['vssAndFreezeBlue'][-1] for row in rounds.values())
    limit = 2**64 - 1
    # Every certificate must also admit the next representable schedule.
    shifts = min((limit - evidence) // daa_stride, (limit - last_cut) // blue_stride)
    older = min(older, shifts - 1)
    assignments = 2 + older  # certifying predecessor and incoming assignment
    retention = [sum(stages[8][i] for stages in profile['phases'].values()) for i in range(6)]
    required = [assignments * amount for amount in retention]
    if assignments > profile['maxOpenAssignments']:
        raise ValueError(f'rolling evidence retention needs {assignments} open assignments')
    for i, (need, limit) in enumerate(zip(required, profile['partition'])):
        if need > limit:
            raise ValueError(f'rolling evidence retention needs {need} in column {i}, partition allows {limit}')
    # All retained generations and both predecessor ROLE publication stages
    # coexist at certification. Native Calendar::fits adds the incoming blue
    # peak independently. All blue windows shift by the same generation stride.
    first_cut = min(row['vssAndFreezeBlue'][0] for row in rounds.values())
    incoming_blue, _ = assignment_windows(profile, dict(rounds=rounds, evidenceUntilExclusive=evidence),
                                          first_cut - 1, min(row['releaseFromDaa'] for row in rounds.values()) - 1)
    blue_peak = axis_peak(incoming_blue)
    role = profile['phases']['ROLE']
    combined = [held + role[6][i] + role[7][i] + blue_peak[i] for i, held in enumerate(required)]
    for i, (need, limit) in enumerate(zip(combined, profile['partition'])):
        if need > limit:
            raise ValueError(f'rolling certification with retained generations needs {need} in column {i}, partition allows {limit}')
    # Each distinct expired assignment with an open case keeps its three original
    # phase-8 slices and one index slot, regardless of how many cases it has.
    limits = {'openAssignments': profile['maxOpenAssignments'] - assignments}
    for i, name in enumerate(('computeMass', 'transientMass', 'verifierWork', 'ioBytes', 'transportBytes', 'retainedBytes')):
        if retention[i]:
            limits[name] = (profile['partition'][i] - combined[i]) // retention[i]
    extra = min(limits.values())
    return dict(minimumOpenAssignments=assignments, minimumPhase8Resources=required,
                expiredAssignmentsWithOpenCases=dict(perAssignmentResources=retention,
                    upperBoundAdditionalAssignments=extra, limiting=[name for name, count in limits.items() if count == extra],
                    assumption='Same signed phase table, expired on both axes. Other live work can reduce this upper bound.'),
                incomingBluePeak=blue_peak, minimumCombinedResources=combined)


def external_mass_review(profile, protected):
    """Compare the whole TB1 partition with independently determined external needs."""
    remaining = [TESTNET12_BLOCK_MASS - n for n in profile['partition'][:2]]
    if profile.get('publicationPolicy') == 'TB1HCR01' and min(remaining) <= 0:
        raise ValueError('authenticated TB1 partition leaves no block Mass for Court and ordinary processing')
    fields = ('computeMass', 'transientMass')
    report = dict(outsideTb1Partition=dict(zip(fields, remaining)), protectedRequirements=None)
    if profile.get('publicationPolicy') == 'TB1HCR01':
        # Conditional packing example for the existing testnet-12 transaction shapes.
        court = carrier_load(1, 34_002)
        base = carrier_load(1, 0)
        script_bytes = 69  # P2PKH-ML-DSA-87
        output_bytes = 8 + 2 + 8 + script_bytes
        payment = [base['computeMass'] + output_bytes + 10 * (2 + script_bytes),
                   base['transientMass'] + 4 * output_bytes]
        after_court = [limit - court[name] for limit, name in zip(remaining, fields)]
        report['courtAndPaymentExample'] = dict(
            courtMass={name: court[name] for name in fields}, paymentMass=dict(zip(fields, payment)),
            fitsCourt=min(after_court) >= 0,
            paymentsBesideCourt=max(0, min(space // need for space, need in zip(after_court, payment))),
            scope='One 34002-byte legacy Court payload with one input and change; standard one-input '
                  'two-output ML-DSA-87 payments with empty payload. Non-contextual block packing only. '
                  'Does not set protectedRequirements or establish a service deadline.')
    if protected is not None:
        needs = [uint(n) for n in protected]
        for field, need, limit in zip(fields, needs, remaining):
            if need > limit:
                raise ValueError(f'{field}: existing Court and ledger need {need}, only {limit} remain outside TB1')
        report.update(protectedRequirements=dict(zip(fields, needs)),
                      margin=dict(zip(fields, [limit - need for limit, need in zip(remaining, needs)])))
    return report


CONTROL_RATE = 10
CONTROL_FLOOR = 250_000
CONTROL_PREMIUM_DIVISOR = 4


def control_fee(payload_bytes):
    """One funded control with one input and one change, no rent or replacement."""
    minimum = CONTROL_RATE * carrier_load(1, payload_bytes)['computeMass']
    return max(CONTROL_FLOOR, minimum + minimum // CONTROL_PREMIUM_DIVISOR)


def mining_publication_fees(report):
    """Two complaint-free rounds through EXEC and PANEL publication under short freeze."""
    sizes = {row['stage']: row['payloadBytesPerRecord'] for row in report['publicVssStageEnvelopes']}
    scenarios = {}
    for seats, batch in [(3, 'threeHoldersThreeDealers'), (4, 'fourHoldersFourDealers')]:
        stages = {}
        for name, count, size in [
            # consistency_allowed emits no public attestation on a complaint-free transcript.
            ('ready', 2 * seats**2, sizes['ready']),
            ('jointReady', 1, 8 + 64),
            ('shortFreezeCertificate', 2, SHORT_FREEZE_BYTES),
            ('releaseBatch', 2, report['execOrPanelReleaseBatchPayloadBytes'][batch]),
            ('certificateReference', 2, report['certificateReferencePayloadBytes']),
        ]:
            fee = control_fee(size)
            stages[name] = dict(transactions=count, payloadBytes=size, eachSompi=fee, totalSompi=count * fee)
        scenarios[str(seats)] = dict(stages=stages, transactions=sum(s['transactions'] for s in stages.values()),
                                     totalSompi=sum(s['totalSompi'] for s in stages.values()))
    return dict(byQualifiedDealerCount=scenarios, scope='Four assigned seats; three or four qualifying dealers with '
                'the same number of Ready signers per dealer and releasing holders. Counts only '
                'these TB1 controls. Excludes recovery, key bindings, ROLE, paid mining and Court carriers, '
                'complaints, corrections, retries and replacement premiums. No spending authorization.')


def initial_carrier_packing(recovery, bindings, protected):
    """Native recovery and each key registration require a sole lifecycle carrier in their block."""
    fields = ('computeMass', 'transientMass')
    protected_mass = (0, 0) if protected is None else protected
    available = [TESTNET12_BLOCK_MASS - uint(value) for value in protected_mass]
    key = carrier_load(1, bindings['payloadBytesPerRecord'])
    binding_fee = control_fee(key['payloadBytesPerRecord'])
    bounds = {}
    headroom = {}
    recovery_fees = {}
    totals = {}
    for label, load in [('threeSignatures', recovery['minimum']), ('fourSignatures', recovery['maximum'])]:
        headroom[label] = {field: limit - max(key[field], load[field]) for field, limit in zip(fields, available)}
        bounds[label] = 1 + bindings['records'] if min(headroom[label].values()) >= 0 else None
        recovery_fees[label] = control_fee(load['payloadBytesPerRecord'])
        totals[label] = recovery_fees[label] + bindings['records'] * binding_fee
    return dict(minimumBlocks=bounds, headroomAfterLargestCarrier=headroom, protectedMassApplied=protected is not None,
                feesSompi=dict(recovery=recovery_fees, perKeyBinding=binding_fee,
                               keyBindings=bindings['records'], total=totals),
                scope='One recovery block followed by one block per selected seat. Each transaction '
                      'assumes one input and one change output. Excludes inclusion delays and private VSS work.')


def recovery_ruleset(config):
    fields(config, 'baseConsensusParamsId initialRecoveryActivationDaa commonRolesActivationDaa stagePolicyId')
    return hashlib.sha3_256(
        b'MISAKA/TB1/testnet12/common-recovery-ruleset/v2'
        + digest(config['baseConsensusParamsId'], 32)
        + struct.pack('<QQ', uint(config['initialRecoveryActivationDaa']), uint(config['commonRolesActivationDaa']))
        + digest(config['stagePolicyId'], 64)
    ).digest()


def encode_common_seats(seats):
    if not isinstance(seats, list) or len(seats) != 4:
        raise ValueError('expected four ordered common seats')
    operators, bonds = [], []
    encoded = bytearray()
    for seat in seats:
        fields(seat, 'operator transactionId index')
        operator = digest(seat['operator'], 64)
        bond = digest(seat['transactionId'], 64) + struct.pack('<I', uint(seat['index'], 32))
        operators.append(operator)
        bonds.append(bond)
        encoded.extend(operator + bond)
    if operators != sorted(set(operators)) or len(set(bonds)) != 4:
        raise ValueError('noncanonical operator order or repeated bond')
    return encoded


def body_for(proposal, old_exec_release, *, genesis=GENESIS, predecessor=PREDECESSOR):
    fields(proposal, 'ruleset stableAnchor validFromDaa deadlineExclusiveDaa suite seats rounds serviceFromDaa '
           'serviceUntilExclusive evidenceUntilExclusive exposureSompi maxCandidates')
    start, end, service, until, evidence, exposure = (
        uint(proposal[name]) for name in ('validFromDaa', 'deadlineExclusiveDaa', 'serviceFromDaa',
                                          'serviceUntilExclusive', 'evidenceUntilExclusive', 'exposureSompi'))
    maximum = uint(proposal['maxCandidates'], 32)
    if not old_exec_release <= start < end <= service < until <= evidence or not exposure or maximum < 4:
        raise ValueError('invalid recovery, duty, evidence, exposure or candidate bounds')
    config = proposal['ruleset']
    ruleset = recovery_ruleset(config)
    if config['commonRolesActivationDaa'] != config['initialRecoveryActivationDaa']:
        raise ValueError('common roles and initial recovery must share the same activation DAA')
    if start < config['initialRecoveryActivationDaa']:
        raise ValueError('recovery window starts before an activation boundary')
    seats = proposal['seats']
    encoded = encode_common_seats(seats)
    roster = hash_bytes('MISAKA/TB1/common-duty/first-cohort/v2', encoded)
    suite = digest(proposal['suite'], 64)
    plan = bytearray(suite + roster)
    rounds = proposal['rounds']
    fields(rounds, 'EXEC PANEL ROLE')
    for purpose in ('EXEC', 'PANEL', 'ROLE'):
        row = rounds[purpose]
        fields(row, 'vssAndFreezeBlue releaseFromDaa deadlineExclusiveDaa freezePolicy')
        cuts = row['vssAndFreezeBlue']
        if not isinstance(cuts, list) or len(cuts) != 6 or [uint(x) for x in cuts] != sorted(set(cuts)):
            raise ValueError(f'invalid {purpose} blue coordinates')
        release, expiry = uint(row['releaseFromDaa']), uint(row['deadlineExclusiveDaa'])
        if not service < release < expiry <= until:
            raise ValueError(f'{purpose} release outside duty term')
        policy = digest(row['freezePolicy'], 64)
        if purpose == 'PANEL' and policy != hash_bytes('MISAKA/private/TB1/PANEL/stake-ticket/full-replay/v1', b'\0\0\0\1'):
            raise ValueError('PANEL must commit the one-seat G14 policy')
        plan.extend(struct.pack('<8Q', *cuts, release, expiry) + policy)
    ex, pa = rounds['EXEC'], rounds['PANEL']
    a, b = ex['vssAndFreezeBlue'], pa['vssAndFreezeBlue']
    if a[5] >= b[5] or ex['releaseFromDaa'] >= pa['releaseFromDaa'] or a[5] - max(a[4], b[4]) < 2:
        raise ValueError('EXEC/PANEL schedule lacks the required joint preparation interval')
    schedule = hash_bytes('MISAKA/TB1/common-duty/first-schedule/v2', plan)
    return (digest(genesis, 64) + ruleset + digest(predecessor, 64)
            + struct.pack('<Q', 1) + digest(proposal['stableAnchor'], 64) + struct.pack('<QQ', start, end)
            + plan + suite + schedule + struct.pack('<QQQQI', service, until, evidence, exposure, maximum) + encoded)


COMMON_KEY_BYTES = 2592
COMMON_KEY_BODY_BYTES = 64 * 3 + 68 + 1 + COMMON_KEY_BYTES + 3 * 64
COMMON_SIGNATURE_BYTES = 4627


HANDOVER_BYTES = 8 + 400 + 3 * (1 + COMMON_SIGNATURE_BYTES)
INITIAL_PROOF_STOCK = 8 + 1708 + 10520 + 1 + 4 * 4628 + 4 + 4 * 64 + 64
SHORT_FREEZE_BYTES = 8 + 6 * 64 + 1 + 3 * (1 + COMMON_SIGNATURE_BYTES)


STAGE_RESERVATION_BYTES = 2 * 64 + 2 * 8 + 3 * 9 * (2 * 8 + 6 * 8)


def initial_ledger_writes(recovery, key_body):
    """Borsh value bytes in the authenticated recovery and four CommonDutyKeys folds."""
    bond = 64 + 4
    source = bond + 64 + 2 * 8
    # Fresh common-service lot, with liability_until=None and held=true.
    lot = bond + 64 + 8 + 64 + 1 + 8 + 1 + 1 + 8
    fixed = dict(successorKeyCommitments=4 * 64, authority=64, recoveryReceipt=2 * 64 + 1452,
                 stageReservation=STAGE_RESERVATION_BYTES, activeIndex=4 + 64,
                 duty=4 * (64 + bond) + 3 * 8, dueRows=4 * (64 + 1),
                 bondSources=4 * source, lots=4 * lot, dutyPointers=4 * (bond + 8), heldBalances=4 * 8)
    per_binding = key_body + 64 + 8
    cases = {}
    for votes, size in [('threeVotes', 'minimum'), ('fourVotes', 'maximum')]:
        certificate = 4 + recovery[size]['payloadBytesPerRecord']
        activation = certificate + sum(fixed.values())
        cases[votes] = dict(certificate=certificate, recoveryValueBytes=activation,
                            throughFourBindingsValueBytes=activation + 4 * per_binding)
    return dict(fixedRecoveryValues=fixed, eachBindingValueBytes=per_binding, **cases,
                scope='First assignment and four distinct seats. New values written including replacements. '
                      'Excludes row keys, secondary indexes, UTXO, undo, snapshots and physical DB I/O.')


def paid_original_window(rounds, short_freeze):
    gap = rounds['PANEL']['vssAndFreezeBlue'][5] - rounds['EXEC']['vssAndFreezeBlue'][5]
    minimum_gap = 9 if short_freeze else 5
    return dict(closeBlueGap=gap, minimumBlueGap=minimum_gap, fitsEarliestOriginal=gap >= minimum_gap)


# Testnet-12 common duties at 24618, profile SHA256 39f25c9b…6522f9.
# Cross-checked against both native parameter sets in testnet12_tb1_shared.rs.
PUBLIC_T12_RECOVERY = '161f7c1b5b751f0fc0d71a5adbea46e3470aedd87c522c35c6bbcc6bee9bcb5e'

# RFC-0006 §9.2 reserves both sets for unsigned comparisons. Keep the
# identifiers shared with the preview and G1 tools, including on the legacy
# rolling path where a different opening could otherwise reuse them.
_SUITE_LABEL = b'AL-VSS/p521/4/1/ML-DSA-87/ML-KEM-768/AES-256-GCM/SHA3-512/SHAKE256'
PREVIEW_SUITE = hash_bytes('MISAKA/testnet-12/TB1/preview-only/suite/v1', _SUITE_LABEL).hex()
PREVIEW_EXEC = hash_bytes('MISAKA/testnet-12/TB1/preview-only/EXEC/v1', bytes.fromhex(PUBLIC_T12_RECOVERY)).hex()
G1_CONTEXT = bytes.fromhex(GENESIS + PUBLIC_T12_RECOVERY + ADOPTED_STAGE_POLICY_ID)
G1_SUITE = hash_bytes('MISAKA/TB1/testnet12/generation/suite/v1', G1_CONTEXT + _SUITE_LABEL).hex()
G1_EXEC = hash_bytes('MISAKA/TB1/testnet12/generation/EXEC/v1',
                     G1_CONTEXT + bytes.fromhex(G1_SUITE) + b'MOE3/FOW1/unique-ticket/short-freeze').hex()


# RC3 interop vectors, not an adoption record. The review at 95fd3b44bd
# binds the definitions to review SHA256 25ada7878f1e383d67974844c86aa519af2dce916d0039f6321217256ba0203d.
# Do not use either digest on a public first or successor request.
RC3_VECTOR_SUITE = ('a0aee0b39d88ec2a2841ae1c06612e4e2ffd98a07b8f2b06e05e617406351ff0'
                   '5c7388ca55f9a054b8e61eb8cea4cf84d6bfe1b4859a91a17f3b0f88dc127fe3')
RC3_VECTOR_EXEC = ('f16ba1a13c3d90169fa650d999e49bd74cdca9350874b10062af0d932844d2c9'
                   '1dcd71880eb4bad18c4245b53a524609463fdacc94cc194cac2d30b7739f6df1')


def check_public_export_policies(proposal, terms, opening):
    """Check the reviewed first plan and its committed successor before public export."""
    policies = {proposal['suite'], proposal['rounds']['EXEC']['freezePolicy'], terms['next_suite'], opening[64:128].hex()}
    if {p.lower() for p in policies}.intersection((
            PREVIEW_SUITE, PREVIEW_EXEC, G1_SUITE, G1_EXEC, RC3_VECTOR_SUITE, RC3_VECTOR_EXEC)):
        raise ValueError('public recovery export cannot use unsigned preview or G1 policies')


def public_paid_duty(ruleset):
    if recovery_ruleset(ruleset).hex() == PUBLIC_T12_RECOVERY:
        return dict(court_clock=dict(notice=3799), post_final=dict(notice_width_daa=3783))
    return None


def paid_final_window(rounds, duty):
    """Necessary funding bound, using the latest legal EXEC close (strictly before release)."""
    latest_close = uint(rounds['EXEC']['releaseFromDaa']) - 1
    panel_release = uint(rounds['PANEL']['releaseFromDaa'])
    width = uint(duty['court_clock']['notice']) - uint(duty['post_final']['notice_width_daa'])
    latest_final = latest_close + width
    if width <= 0 or latest_final < panel_release:
        raise ValueError(f'latest possible paid Final DAA {latest_final} precedes PANEL release {panel_release} '
                         f'or has no funded window (latest EXEC close {latest_close}, Final window {width})')
    return dict(latestExecCloseDaa=latest_close, latestPossibleFinalDaa=latest_final, panelReleaseDaa=panel_release)


def public_preparation_room(report, protected):
    """Necessary blue-window widths at the unavoidable ROLE DAA peak (native axes add)."""
    release = report['releaseBatchCarrierLoad']['fourHoldersFourDealers']
    authorization = carrier_load(1, HANDOVER_BYTES)
    columns = ('computeMass', 'transientMass')
    remaining = [TESTNET12_BLOCK_MASS - external - release[name] - authorization[name]
                 for name, external in zip(columns, protected)]
    stages = []
    for window in report['publicVssStageEnvelopes']:
        load = carrier_load(1, window['payloadBytesPerRecord'])
        capacity = max(0, min(room // load[name] for room, name in zip(remaining, columns)))
        count = window['maxDistinctRecords']
        minimum = (count + capacity - 1) // capacity if capacity else None
        width = window['throughBlue'] - window['afterBlue']
        stages.append(dict(purpose=window['purpose'], stage=window['stage'], widthBlue=width,
                           maximumCarriersPerBlock=capacity, minimumWidthBlue=minimum,
                           fitsIndividually=minimum is not None and width >= minimum))
    return dict(availableForBlueStages=dict(zip(columns, remaining)), stages=stages,
                scope='Upper limit before overlapping blue stages, retention and other assignments. '
                      'One selected block per blue unit at most. Not a signing policy or an inclusion guarantee.')


def public_transport_calendar(rounds, floors, protected):
    """Sum concurrent minimum public transport slices on each native clock."""
    blue, daa = [], []
    for purpose, schedule in rounds.items():
        cuts = schedule['vssAndFreezeBlue']
        rows = floors[purpose]
        for phase, name in enumerate(('complaint', 'correction', 'consistent', 'ready')):
            blue.append((cuts[phase]+1, cuts[phase+1]+1, purpose, name, rows[name]))
        for name in ('jointReady', 'candidateFreeze'):
            if name in rows:
                blue.append((cuts[4]+1, cuts[5]+1, purpose, name, rows[name]))
        # Phase 7 is one slice sized to its largest indivisible certificate.
        # Phase 6 is a separate simultaneous reservation.
        certificates = [rows[k] for k in ('certificateOrAssignment', 'shortFreezeCertificate', 'successorAuthorization') if k in rows]
        for name, load in [('releaseBatch', rows['releaseBatch']),
                           ('certificate', {col: max(row[col] for row in certificates) for col in ('computeMass', 'transientMass')})]:
            daa.append((schedule['releaseFromDaa'], schedule['deadlineExclusiveDaa'], purpose, name, load))

    def witness(windows, column):
        at, total = max(((start, sum(row[column] for lo, hi, _, _, row in windows if lo <= start < hi))
                         for start in sorted({lo for lo, *_ in windows})), key=lambda point: point[1])
        return dict(at=at, mass=total, stages=[f'{purpose}/{name}' for lo, hi, purpose, name, _ in windows if lo <= at < hi])

    result = {}
    for column, outside in zip(('computeMass', 'transientMass'), protected):
        b, d = witness(blue, column), witness(daa, column)
        need = b['mass'] + d['mass']
        result[column] = dict(bluePeak=b, daaPeak=d, required=need, headroom=TESTNET12_BLOCK_MASS-outside-need)
    return result


def ready_signature_bounds(report, *, minimum_frame=0):
    # One read_epoch_cut per purpose. A matching transaction can reach one
    # ML-DSA verification. Payload bytes alone cost at least 4 transient Mass each.
    checks = dict(EXEC=0, PANEL=0, ROLE=0)
    for stage in report['publicVssStageEnvelopes']:
        width = stage['throughBlue'] - stage['afterBlue']
        per_block = TESTNET12_BLOCK_MASS // (4 * (minimum_frame + stage['payloadBytesPerRecord']))
        checks[stage['purpose']] += width * per_block
    return checks


def joint_ready_replay_bounds(rounds, report, *, validated_t12=False):
    # Optional read-only comparison for the shipped public T12 profile.
    # Never apply the narrower envelope to an unsigned/unchecked input body.
    fixed_tx = 2 + 5 * 8 + 20 + 32
    # tx_validation_in_isolation requires an input on each non-coinbase.
    # Outpoint Hash64 + index, script length and sequence (mass/mod.rs).
    min_input = 64 + 4 + 8 + 8
    minimum = fixed_tx + min_input if validated_t12 else fixed_tx
    if validated_t12 and report != public_capacity_review(rounds, signature_bytes=COMMON_SIGNATURE_BYTES):
        raise ValueError('validated T12 bounds require exact common-duty carrier sizes')
    checks = ready_signature_bounds(report, minimum_frame=minimum if validated_t12 else 0)
    joint_checks = {purpose: checks[purpose] for purpose in ('EXEC', 'PANEL')}
    # read_epoch_cut loads each selected body in (exchange_cut, ready_cut].
    # EXEC and PANEL are separate scans even when their windows overlap.
    body_reads = {}
    for purpose in joint_checks:
        cuts = rounds[purpose]['vssAndFreezeBlue']
        body_reads[purpose] = cuts[4] - cuts[0]
    total_body_reads = sum(body_reads.values())
    # The joint marker precedes the EXEC freeze cut and its parent strictly
    # precedes the marker. Each ancestry step projects one parent and one score.
    earliest_ready = min(rounds[p]['vssAndFreezeBlue'][4] for p in body_reads)
    latest_parent = rounds['EXEC']['vssAndFreezeBlue'][5] - 2
    parent_reads = max(0, latest_parent - earliest_ready) + total_body_reads
    score_reads = parent_reads + 3 + total_body_reads  # joint parent, two Ready cuts and body score checks
    # Consensus charges four transient Mass per estimated non-coinbase byte.
    # Coinbase, headers and GHOSTDAG reads are outside this bound.
    non_coinbase_bytes_per_block = TESTNET12_BLOCK_MASS // 4
    # Public t12 (180 mergeset limit), conservatively including every declared
    # payout fan-out. Coinbase has no inputs and is exempt from transient Mass.
    mergeset = 180
    extra_payouts = 8 + 1 + 16 + 16 + 16
    coinbase_outputs = mergeset + 1 + extra_payouts + 64 + mergeset
    coinbase_payload = 204 + (1 + 1 + 4 + 64 + 8 * 64 + 2 + 4)
    # Same size convention as transaction_estimated_serialized_size in mass/mod.rs.
    # check_transaction_pq_output_classes applies to coinbase too. T12
    # permits ML-DSA P2PKH (69), the three sink forms (75), deferred
    # custody (77) and EvmDepositLock (108). Keep every output slot.
    script_limit = 108 if validated_t12 else 150
    coinbase_bytes = fixed_tx + coinbase_payload + coinbase_outputs * (8 + 2 + 8 + script_limit)

    # Logical encoding of Vec<Transaction> in Borsh. Transaction includes
    # mass and the cached 64-byte id. Each input costs three bytes less than
    # the Mass estimate, and each output costs four bytes less.
    fixed_borsh_tx = 2 + 3 * 4 + 8 + 20 + 8 + 8 + 64
    max_non_coinbase_count = non_coinbase_bytes_per_block // minimum
    overhead = fixed_borsh_tx - fixed_tx - (3 if validated_t12 else 0)
    non_coinbase_borsh = non_coinbase_bytes_per_block + max_non_coinbase_count * overhead
    coinbase_borsh = fixed_borsh_tx + coinbase_payload + coinbase_outputs * (8 + 2 + 4 + script_limit)
    tx_vector_borsh = 4 + non_coinbase_borsh + coinbase_borsh

    role = rounds['ROLE']['vssAndFreezeBlue']
    role_bodies = role[4] - role[0]
    # Both ROLE controls start at the supplied Ready cut. Each read traverses
    # one parent per body, checking the cut score and scores in both passes.
    role_read_bytes = role_bodies * (tx_vector_borsh + 64 + 2 * 8) + 8
    # ROLE result publication reopens one selected batch, then reconstructs
    # each qualified dealer once (4 holders, f=1, at most one erroneous row).
    holders, dealers, degree, errors = 4, 4, 1, 1
    width = degree + 2 * errors + 2
    unknowns = width - 1
    setup = holders * (degree + errors + 1 + errors)
    elimination = sum((width - pivot) * (holders - pivot) for pivot in range(unknowns))
    backsolve = unknowns * (unknowns - 1) // 2
    division = (degree + 1) * (errors + 1)
    # Support discovery, reconstructed support check and certificate seed verification.
    support = 3 * holders * (degree + 1)
    publication = dict(selectedBodies=role_bodies + 1,
                       projectedReadBytes=role_read_bytes + tx_vector_borsh + 64,
                       signatureChecksUpperBound=checks['ROLE'] + holders,
                       maxReleaseBatchBytes=release_batch_bytes(holders, dealers, COMMON_SIGNATURE_BYTES),
                       maxRecoveryMatrixCells=dealers * holders * width,
                       maxFieldMulAddCalls=dealers * (setup + elimination + backsolve + division + support),
                       maxFieldInverseCalls=dealers * unknowns)
    return dict(rolePublicationReplay=publication, roleReadyReplay=dict(selectedBodies=role_bodies, projectedReadBytes=role_read_bytes,
                                     signatureChecksUpperBound=checks['ROLE']),
                jointReadyHistoryReadBounds=dict(selectedBodiesByPurpose=body_reads, totalSelectedBodies=total_body_reads,
                                                maxParentLinks=parent_reads, maxBlueScores=score_reads,
                                                ancestryProjectedBytes=64 * parent_reads + 8 * score_reads,
                                                nonCoinbaseMassAccountedBytesPerBody=non_coinbase_bytes_per_block,
                                                totalNonCoinbaseMassAccountedBytes=total_body_reads * non_coinbase_bytes_per_block,
                                                coinbaseOutputLimit=coinbase_outputs, coinbasePayloadLimit=coinbase_payload,
                                                coinbaseEstimatedBytesPerBody=coinbase_bytes,
                                                totalTransactionEstimatedBytes=total_body_reads * (non_coinbase_bytes_per_block + coinbase_bytes),
                                                transactionVectorBorshBytesPerBody=tx_vector_borsh,
                                                totalTransactionVectorBorshBytes=total_body_reads * tx_vector_borsh),
                jointReadySignatureChecksPerHistoryReplay=dict(byPurpose=joint_checks, upperBound=sum(joint_checks.values())))


def joint_ready_reservation(profile, replay):
    """Coverage of the transaction and compact ancestry projections for a single replay."""
    history = replay['jointReadyHistoryReadBounds']
    projected = history['totalTransactionVectorBorshBytes'] + history['ancestryProjectedBytes']
    work, reserved = profile['phases']['EXEC'][5][2:4]
    return dict(projectedReadBytes=projected, reservedReadBytes=reserved,
                additionalBytesForProjectedBound=max(0, projected - reserved),
                signatureChecksUpperBound=replay['jointReadySignatureChecksPerHistoryReplay']['upperBound'],
                reservedWorkUnits=work)


def capacity_review(proposal, *, short_freeze=False, authenticated_handover=False, protected_mass=None):
    rounds = proposal['rounds']
    report = public_capacity_review(rounds, signature_bytes=COMMON_SIGNATURE_BYTES)
    blue_windows = [dict(stage=w['stage'], purpose=w['purpose'], start=w['afterBlue'] + 1, end=w['throughBlue'] + 1,
                         minimum=w['carrierLoadAtStageMinimum'], maximum=w['carrierLoadAtStageMaximum'])
                    for w in report['publicVssStageEnvelopes']]
    daa_windows = []
    batch = report['releaseBatchCarrierLoad']
    for purpose, schedule in rounds.items():
        window = dict(purpose=purpose, start=schedule['releaseFromDaa'], end=schedule['deadlineExclusiveDaa'])
        daa_windows.append(dict(window, stage='releaseBatch', minimum=batch['threeHoldersThreeDealers'],
                                maximum=batch['fourHoldersFourDealers']))
        if short_freeze:
            certificate = carrier_load(1, SHORT_FREEZE_BYTES)
            daa_windows.append(dict(window, stage='shortFreezeCertificate', minimum=certificate, maximum=certificate))
        if authenticated_handover and purpose == 'ROLE':
            control = carrier_load(1, HANDOVER_BYTES)
            daa_windows.append(dict(window, stage='successorAuthorization', minimum=control, maximum=control))
        # TB1CRA01 also carries two hashes, just as TB1CRT01 and TB1PCF01 do.
        ref = carrier_load(1, report['certificateReferencePayloadBytes'])
        daa_windows.append(dict(window, stage='roleAssignment' if purpose == 'ROLE' else 'certificateReference',
                                minimum=ref, maximum=ref))
    # TB1JRD02 is a separate funded transaction, after both Ready cuts and before the EXEC freeze.
    joint_start = max(rounds[p]['vssAndFreezeBlue'][4] for p in ('EXEC', 'PANEL')) + 1
    joint_end = rounds['EXEC']['vssAndFreezeBlue'][5]
    joint = carrier_load(1, 8 + 64)
    blue_windows.append(dict(stage='jointReady', purpose='EXEC+PANEL', start=joint_start, end=joint_end,
                             minimum=joint, maximum=joint))
    freeze_base = 8 + 64 + 164
    freeze_blue = rounds['ROLE']['vssAndFreezeBlue'][5]
    blue_windows.append(dict(stage='candidateFreeze', purpose='ROLE', start=freeze_blue, end=freeze_blue + 1,
                             minimum=carrier_load(1, freeze_base), maximum=carrier_load(1, freeze_base)))
    fixed = 8 + 1452 + (4 * 64 if authenticated_handover else 0) + 10520 + 1
    recovery = dict(purpose='initialCohort', stage='recovery', start=proposal['validFromDaa'],
                            end=proposal['deadlineExclusiveDaa'], minimum=carrier_load(1, fixed + 3 * 4628),
                            maximum=carrier_load(1, fixed + 4 * 4628))
    daa_windows.append(recovery)
    key_body = COMMON_KEY_BODY_BYTES
    setup = carrier_load(4, 8 + key_body + 2 * COMMON_SIGNATURE_BYTES + 3 * (COMMON_KEY_BYTES + COMMON_SIGNATURE_BYTES))
    # Common custody filenames are keyed by round, dealer and seat. On one
    # selected branch with four Ready dealers, retransmission reuses each file.
    # Delivery::read uses a 32-byte salt and a 16-byte authentication tag.
    def sealed(fields):
        return 32 + 66 * fields + 16
    ready_bytes = next(w["payloadBytesPerRecord"] for w in report["publicVssStageEnvelopes"] if w["stage"] == "ready")
    custody = {'ownPolynomial': (1, sealed(4)), 'incomingRows': (3, sealed(4)),
               'crossChecks': (12, sealed(2)), 'qualifiedShares': (4, sealed(1)),
               'reservedReadyBodies': (4, ready_bytes - COMMON_SIGNATURE_BYTES), 'signedReadyPackets': (4, ready_bytes)}
    per_seat_round = sum(n * width for n, width in custody.values())
    # A release file contains the signed message; transaction tags and row
    # lengths are only added later when several files form a public batch.
    release_packet = 4 + 3 * 64 + 2 * 4 + 4 * (4 + 66) + COMMON_SIGNATURE_BYTES
    exposed_journal = (8 + 64 + 4) + (4 * 64 + 2 * 8) + 64
    after_release = dict(custody)
    vote_exchange = {}
    vote = 1 + COMMON_SIGNATURE_BYTES
    # One application frame per directed sender/recipient pair on a successful pass.
    push = 4 + 2 + 64 + vote
    routes = 4 * 3
    if short_freeze:
        after_release.update(shortVoteReservation=(1, 8 + 64 + 385), shortVote=(4, vote),
                             shortCertificate=(1, SHORT_FREEZE_BYTES))
        vote_exchange['shortFreezeVoteExchange'] = dict(
            bytesPerSuccessfulPush=push, directedRoutesFourSeats=routes,
            logicalBytesOneRound=routes * push, logicalBytesThreeRounds=3 * routes * push,
            scope='One successful SFV1 vote per directed route per purpose. Excludes retransmissions and transport headers.')
    after_release.update(exposureJournal=(1, exposed_journal), signedRelease=(1, release_packet))
    shared = dict(marker=(1, 64), journalManifest=(1, 3 * 64 + 1 + COMMON_KEY_BYTES + (8 if short_freeze else 0)),
                  miningReleaseRequests=(2, 64), ownerBindingBody=(1, key_body))
    if authenticated_handover:
        # The predecessor journal is shared across this assignment's three purposes.
        # It stores the 8-byte tag, 64-byte lock ID and exact signed Borsh statement.
        statement = 13 * 64 + 2 * 8
        shared.update(handoverVoteJournal=(1, 8 + 64 + statement), handoverVotes=(4, vote),
                      handoverPacket=(1, HANDOVER_BYTES))
        # HCV1 header, sender and recipient, statement ID, then one seat's vote.
        vote_exchange['handoverVoteExchange'] = dict(
            bytesPerSuccessfulPush=push, directedRoutesFourSeats=routes,
            logicalBytesOnePushPerDirectedRoute=push * routes,
            scope='One normal handover with all four seats, counting each directed push once. '
                  'Polling can send the same vote again, including after reaching quorum. '
                  'Repeated pushes, partial transfers and transport headers are excluded. '
                  'This count estimates neither total traffic nor a bandwidth limit.')
    cold_cache = (12, COMMON_KEY_BYTES)
    def sizes(layout):
        return {kind: dict(count=n, bytesPerFile=width) for kind, (n, width) in layout.items()}
    def logical(layout):
        return sum(n * width for n, width in layout.values())
    retained = 3 * logical(after_release) + logical(shared)
    # successor_exchange writes one four-byte route prefix per TCP stream;
    # tb1-channel exchanges a KEM offer/ciphertext, two ML-DSA-87 signatures,
    # two confirmation MACs and one AEAD tag. Count each exchange once.
    handshake = 4 + 1184 + 1088 + 2 * COMMON_SIGNATURE_BYTES + 2 * 32 + 16
    dealer_exchange = handshake + 4 * 66
    cross_exchange = handshake + 2 * 66
    per_round = 12 * dealer_exchange + 48 * cross_exchange
    # Lower bound on the per-block slice: a control transaction cannot be
    # split between blocks, even when its window-average Mass would fit.
    floors = {}
    for stage in report['publicVssStageEnvelopes']:
        width = stage['throughBlue'] - stage['afterBlue']
        count = -(-stage['maxDistinctRecords'] // width)
        floors.setdefault(stage['purpose'], {})[stage['stage']] = carrier_load(count, stage['payloadBytesPerRecord'])
    for purpose in rounds:
        if short_freeze:
            floors[purpose]['shortFreezeCertificate'] = carrier_load(1, SHORT_FREEZE_BYTES)
        if authenticated_handover and purpose == 'ROLE':
            floors[purpose]['successorAuthorization'] = carrier_load(1, HANDOVER_BYTES)
        floors[purpose]['releaseBatch'] = batch['fourHoldersFourDealers']
        floors[purpose]['certificateOrAssignment'] = carrier_load(1, report['certificateReferencePayloadBytes'])
    floors['EXEC']['jointReady'] = joint
    floors['ROLE']['candidateFreeze'] = carrier_load(1, freeze_base)
    return dict(**(dict(publicPreparationRoom=public_preparation_room(report, protected_mass),
                        publicTransportCalendar=public_transport_calendar(rounds, floors, protected_mass))
                   if authenticated_handover and protected_mass is not None else {}),
                **joint_ready_replay_bounds(rounds, report),
                paidOriginalWindow=paid_original_window(rounds, short_freeze),
                signatureAlgorithm="ML-DSA-87", blueWindows=blue_windows, daaWindows=daa_windows, peakBlueWindowLoad=peak_interval_load(blue_windows),
                peakDaaWindowLoad=peak_interval_load(daa_windows), fourOperationalKeyBindings=setup,
                **(dict(initialLedgerWrites=initial_ledger_writes(recovery, key_body)) if authenticated_handover else {}),
                initialCarrierPacking=initial_carrier_packing(recovery, setup, protected_mass),
                **(dict(miningPublicationFees=mining_publication_fees(report)) if short_freeze else {}),
                minimumBlockSliceForStageMaximum=floors,
                privateExchange=dict(dealerRowsPerRound=12, crossChecksPerRound=48,
                    bytesPerDealerExchange=dealer_exchange, bytesPerCrossCheck=cross_exchange,
                    logicalBytesPerRound=per_round, logicalBytesThreeRounds=3 * per_round,
                    scope='Four participating seats, both stream directions, one successful transfer per directed route. '
                          'Excludes retries and network headers; these bytes consume no public carrier Mass.'),
                **vote_exchange,
                reservationLedger=dict(
                    assignmentKeyBytes=len(b'TB1/stage-capacity/v1/') + 64,
                    assignmentValueBytes=STAGE_RESERVATION_BYTES,
                    activeIndexKeyBytes=len(b'TB1/stage-capacity-active/v1'),
                    activeIndexLengthPrefixBytes=4, activeIndexBytesPerOpenAssignment=64,
                    scope='Encoded stage reservation rows only. One immutable row per accepted assignment and one '
                          'shared replaceable active index. Closing a duty removes its index entry at the next allocation; '
                          'the assignment row remains for historical qualification. Excludes table, database, snapshot '
                          'and undo overhead as well as holder custody.'),
                privateCustody=dict(filesPerSeatPerRound=sizes(custody),
                    logicalBytesPerSeatPerRound=per_seat_round, logicalBytesFourSeatsThreeRounds=12 * per_seat_round,
                    scope='One completed exchange per purpose, four Ready dealers, one branch. Excludes exposure journals, '
                          'release packets, filesystem allocation, indexes, snapshots, reorg and previous duties.'),
                releasedCustody=dict(filesPerSeatPerRound=sizes(after_release), sharedFilesPerSeat=sizes(shared),
                    coldChannelCachePerSeat=sizes(dict(channel=cold_cache))['channel'],
                    logicalBytesPerSeatExcludingCache=retained,
                    logicalBytesPerSeatWithColdCache=retained + logical(dict(channel=cold_cache)),
                    additionalAbortBytesPerExposedRound=64,
                    scope='One selected assignment after all three releases, four Ready dealers, local owner binding '
                          'and two mining requests. The authenticated profile includes the completed predecessor vote journal, '
                          'up to four retained votes and one assembled packet per seat. Channel keys are shared across assignments. Excludes keys held by '
                          'the operator, old duties, competing Ready ends, open Court cases, snapshots and allocation overhead.'),
                scope='Non-contextual Mass for distinct public control transactions under the one-input/one-change shape. '
                      'Minimum assumes a successful four-seat cohort with three qualified dealers and no complaints. '
                      'Maximum sums independent stage maxima; these need not all occur together. Window peaks count only '
                      'stages fully contained in each interval. Key bindings precede exchange and are priced separately. '
                      'Excludes private exchange, workload-specific EXEC/PANEL closes/registration, UTXO storage mass, '
                      'retained bytes, service work and pre-existing obligations. Blue scores can skip. No capacity is reserved.')


def handover_offsets(*, parent_carriage):
    """Earliest selected children after ROLE publication, assuming empty slots."""
    # The CLI sees a selected block's state through its child. bind-tb1-keys
    # needs the assignment; fund-tb1-epoch-start needs the certificate.
    # The native handover preview and ballots can read the fourth binding
    # at the current tip. Each of the four bindings uses a distinct block.
    observe = int(parent_carriage)
    certificate = observe + 4 + 1
    return certificate, certificate + observe + 1


def short_freeze_timing(samples, *, authenticated_handover=False, parent_carriage=False):
    """Replay depth and publication dependencies on a newest-first selected header sample."""
    from statistics import median

    rows = list(reversed(samples))
    elapsed = []
    confirmed = []
    inclusion = {}
    unavailable = 0
    for start, close in enumerate(rows):
        for i in range(start + 3, len(rows)):
            at = rows[i]
            if at[1] - close[1] >= 3 and at[2] - close[2] >= 1:
                confirmed.append(at[3] - close[3])
                if i + 1 < len(rows):
                    inclusion[start] = i + 1
                    elapsed.append(rows[i + 1][3] - close[3])
                else:
                    unavailable += 1
                break
        else:
            unavailable += 1

    def stats(values):
        usable = [value for value in values if value >= 0]
        return dict(samples=len(usable), minMs=min(usable), medianMs=median(usable), maxMs=max(usable)) if usable else None

    # Optimistic timing model: start the second close at the first certificate
    # slot. Actual EXEC publication, computation and candidate intake add work.
    paired = [rows[inclusion[mid]][3] - rows[start][3]
              for start, mid in inclusion.items() if mid in inclusion]
    # The release batch observes its parent certificate; publication observes a
    # batch already in selected history. Neither can share its predecessor's block.
    published = {start: cert + 2 for start, cert in inclusion.items() if cert + 2 < len(rows)}
    # The publication block itself must be strictly before deadlineExclusiveDaa.
    # These are offsets from an actual close, independent of the wall clock.
    daa_steps = [rows[end][2] - rows[start][2] for start, end in published.items()]
    blue_steps = [rows[end][1] - rows[start][1] for start, end in published.items()]
    one_publication = [rows[end][3] - rows[start][3] for start, end in published.items()]
    both_publications = [rows[published[mid]][3] - rows[start][3]
                         for start, mid in published.items() if mid in published]
    report = dict(publicationPolicy='TB1SFR01', selectedEdges=3, deltaBlue=3, deltaDaa=1,
                confirmationHeaderTime=stats(confirmed), withOneInclusionEdge=stats(elapsed),
                incompleteAtTip=unavailable,
                consecutiveExecPanel=dict(headerTime=stats(paired), withinTenMinutes=sum(0 <= t <= 600000 for t in paired),
                                          reversedHeaderTimes=sum(t < 0 for t in paired),
                                          incompleteAtTip=len(rows) - len(paired),
                                          assumption='Immediate second close at the first modeled inclusion edge.'),
                publicationSlots=dict(closeToPublication=stats(one_publication),
                                      observedDaaDeltaRange=[min(daa_steps), max(daa_steps)] if daa_steps else None,
                                      observedBlueDeltaRange=[min(blue_steps), max(blue_steps)] if blue_steps else None,
                                      exclusiveDaaOffsetCoveringSample=max(daa_steps) + 1 if daa_steps else None,
                                      pairedHeaderTime=stats(both_publications),
                                      pairedWithinTenMinutes=sum(0 <= t <= 600000 for t in both_publications),
                                      pairedReversedHeaderTimes=sum(t < 0 for t in both_publications),
                                      pairedIncompleteAtTip=len(rows) - len(both_publications),
                                      assumption='Certificate, batch and publication take consecutive selected blocks. '
                                                 'Model PANEL close at EXEC publication, omitting all intervening work.'),
                scope='Overlapping historical selected-chain cuts. Header-time differences include clock variation. '
                      'One extra edge models a carrier slot; quorum, inclusion, share release and deadlines are unverified.')

    if authenticated_handover:
        # ROLE publication creates the four successor duties. Each binding is
        # the sole lifecycle transaction of its block. TB1HCR01 reads all four
        # bindings from its selected parent, before the old ROLE deadline.
        certificate, activation = handover_offsets(parent_carriage=parent_carriage)
        windows = [(start, assigned, assigned + certificate) for start, assigned in published.items()
                   if assigned + certificate < len(rows)]
        def exclusive_offset(origins):
            return max((rows[end][2] - rows[origin][2] + 1 for origin, end in origins), default=None)
        report['ordinaryHandover'] = dict(
            roleFreezeToCertificate=stats([rows[end][3] - rows[start][3] for start, _, end in windows]),
            assignmentToCertificate=stats([rows[end][3] - rows[assigned][3] for _, assigned, end in windows]),
            exclusiveDaaOffsetFromFreeze=exclusive_offset((start, end) for start, _, end in windows),
            exclusiveDaaOffsetFromAssignment=exclusive_offset((assigned, end) for _, assigned, end in windows),
            incompleteAtTip=len(rows) - len(windows),
            assumption='Immediate four successor key registrations after ROLE assignment, then predecessor certificate. '
                       'Earliest inclusion only; excludes vote collection, other traffic and activation.')
        if parent_carriage:
            report['ordinaryHandover'].update(
                certificateEdgesFromAssignment=certificate, minimumActivationEdgesFromAssignment=activation,
                assumption='A child exposes ROLE assignment before four key registrations. Native ballots and '
                           'certificate preview read the fourth binding at tip. Another child exposes the '
                           'certificate before CLI activation. Excludes collection time, traffic and service waits.')
    return report


def registration_daa_range(samples, seats):
    """Observed DAA increments across one selected child per successor key."""
    increments = [newer[2] - older[2] for newer, older in zip(samples, samples[seats:])]
    if not increments:
        raise ValueError('insufficient selected headers to model successor key registrations')
    return [min(increments), max(increments)]


def vss_inclusion_windows(rounds, origin_blue, samples, phases):
    """Translate the proposed cuts over actual selected scores, preserving skipped blue positions."""
    from bisect import bisect_right
    blues = [row[1] for row in reversed(samples)]
    if not blues or any(a >= b for a, b in zip(blues, blues[1:])):
        raise ValueError('VSS projection requires strictly increasing selected blue scores')
    selected = set(blues)
    stages = []
    exact = set()
    for w in public_capacity_review(rounds, signature_bytes=COMMON_SIGNATURE_BYTES)['publicVssStageEnvelopes']:
        p, name = w['purpose'], w['stage']
        phase = ('complaint', 'correction', 'consistent', 'ready').index(name) + 1
        start, end = w['afterBlue']-origin_blue, w['throughBlue']-origin_blue
        if start < 0 or end <= start:
            return dict(available=False, reason='preparation already started or cuts are unordered')
        exact.update((start, end))  # All four transcript anchors and the exact Ready cutoff.
        load = carrier_load(1, w['payloadBytesPerRecord'])
        row = phases[p][phase]
        per_block = min(row[0] // load['computeMass'], row[1] // load['transientMass'], row[4] // w['payloadBytesPerRecord'])
        stages.append((start, end, per_block, w['maxDistinctRecords']))
    horizon = max(end for _, end, _, _ in stages)
    complete = exact_count = room_count = both = 0
    for base in blues:
        if base + horizon > blues[-1]:
            break
        complete += 1
        anchors = all(base + offset in selected for offset in exact)
        room = all((bisect_right(blues, base+end) - bisect_right(blues, base+start)) * per_block >= count
                   for start, end, per_block, count in stages)
        exact_count += anchors
        room_count += room
        both += anchors and room
    return dict(available=True, complete=complete, insufficientSuffix=len(blues)-complete,
                exactVssAnchors=exact_count, fullStageTransportRoom=room_count, both=both,
                horizonBlue=horizon, scope='Historical selected scores through Ready. Excludes DAA expiry, '
                'traffic, freeze and actual delivery; maximum canonical VSS records per stage.')


def joint_ready_projection(rounds, origin_blue, origin_daa, samples, *, panel_replay_ms=None, miner_execution_ms=0):
    """Replay the score and DAA gates of joint_epoch_ready on each complete selected prefix."""
    from bisect import bisect_right
    rows = list(reversed(samples))
    blues = [r[1] for r in rows]
    if not rows or any(a[1] >= b[1] or a[2] > b[2] for a,b in zip(rows, rows[1:])):
        raise ValueError('joint Ready projection requires ordered selected headers')
    daa_at_blue = {r[1]: r[2] for r in rows}
    ex, panel = rounds['EXEC'], rounds['PANEL']
    cuts = [r['vssAndFreezeBlue'][4] - origin_blue for r in (ex, panel)]
    close = ex['vssAndFreezeBlue'][5] - origin_blue
    if min(cuts) < 0:
        return dict(available=False, reason='a Ready cutoff precedes projection origin')
    lead = ex['releaseFromDaa'] - origin_daa
    complete = missing = no_candidate = late = on_time = 0
    missing_close = late_close = timely_close = 0
    room_ms = []
    late_panel = published_panel = incomplete_panel = expired_panel = 0
    publication_ms = []
    final_offsets = []
    final_elapsed = []
    exec_to_final_ms = []
    miner_too_late = 0
    if miner_execution_ms < 0:
        raise ValueError("negative Miner execution duration")
    if panel_replay_ms is not None and panel_replay_ms < 0:
        raise ValueError("negative Panel replay duration")
    panel_suffix = panel_missing = no_intake = 0
    panel_offset = panel['vssAndFreezeBlue'][5] - origin_blue
    minimum_leads = []
    for _, base, base_daa, _ in rows:
        if base + close > blues[-1]:
            break
        complete += 1
        if any(base + cut not in daa_at_blue for cut in cuts):
            missing += 1
            continue
        i = bisect_right(blues, base + max(cuts))
        if i == len(rows) or blues[i] >= base + close:
            no_candidate += 1
            continue
        # DAA may stay flat. Only the first strictly later selected candidate
        # can minimize DAA, and equality with releaseFromDaa is too late.
        needed = rows[i][2] - base_daa + 1
        minimum_leads.append(needed)
        if needed > lead:
            late += 1
        else:
            on_time += 1
            close_daa = daa_at_blue.get(base + close)
            if close_daa is None:
                missing_close += 1
            elif close_daa - base_daa >= lead:
                late_close += 1
            else:
                timely_close += 1
                target = base + panel_offset
                if target > blues[-1]:
                    panel_suffix += 1
                elif target not in daa_at_blue:
                    panel_missing += 1
                else:
                    room = original_intake_room(rows, bisect_right(blues, base + close) - 1,
                                                bisect_right(blues, target) - 1, base_daa + lead,
                                                base_daa + ex['deadlineExclusiveDaa'] - origin_daa)
                    if room is None:
                        no_intake += 1
                    else:
                        room_ms.append(room)
                        panel_ix = bisect_right(blues, target) - 1
                        release = base_daa + panel['releaseFromDaa'] - origin_daa
                        expiry = base_daa + panel['deadlineExclusiveDaa'] - origin_daa
                        if rows[panel_ix][2] >= release:
                            late_panel += 1
                        else:
                            pub = earliest_publication(rows, panel_ix, release, expiry, len(rows))
                            if pub is not None:
                                published_panel += 1
                                publication_ms.append(rows[pub][3] - rows[panel_ix][3])
                                if room < miner_execution_ms:
                                    miner_too_late += 1
                                elif panel_replay_ms is not None:
                                    index = earliest_paid_final(rows, pub, replay_ms=panel_replay_ms)
                                    if index is not None:
                                        final = rows[index]
                                        final_offsets.append(final[2] - close_daa)
                                        final_elapsed.append(final[3] - rows[panel_ix][3])
                                        exec_to_final_ms.append(final[3] - rows[bisect_right(blues, base + close) - 1][3])
                            elif rows[-1][2] < expiry:
                                incomplete_panel += 1
                            else:
                                expired_panel += 1
    return dict(available=True, complete=complete, insufficientSuffix=len(rows)-complete,
                missingReadyCut=missing, noCandidateBeforeClose=no_candidate, reachedReleaseDaa=late,
                originalIntake=dict(incompletePanelSuffix=panel_suffix, missingPanelCloseBlue=panel_missing,
                                    noOriginalSlot=no_intake, withSlot=len(room_ms),
                                    minHeaderRoomMs=min(room_ms, default=None),
                                    assumption='Earliest freeze, batch, certificate and parent-state observation; excludes Panel DAA, '
                                               'funding, registration expiry, traffic and signature/network delay.'),
                postFinalTiming=None if panel_replay_ms is None else dict(
                    panelReplayMs=panel_replay_ms, complete=len(final_offsets),
                    minerExecutionMs=miner_execution_ms, insufficientMinerRoom=miner_too_late,
                    insufficientSuffix=published_panel-miner_too_late-len(final_offsets),
                    minExecCloseToFinalDaa=min(final_offsets, default=None),
                    maxExecCloseToFinalDaa=max(final_offsets, default=None),
                    maxPanelCloseToFinalHeaderMs=max(final_elapsed, default=None),
                    minExecCloseToFinalHeaderMs=min(exec_to_final_ms, default=None),
                    withinTenMinutesOfExecClose=sum(ms <= 600_000 for ms in exec_to_final_ms),
                    assumptions='An eligible Original and G14 seat, replay starts at the child committing PANEL, '
                                'Final follows the child committing approval. No traffic, propagation, fee or execution guarantee.'),
                panelAfterIntakeSlot=dict(closeReachedReleaseDaa=late_panel, publishedInWindow=published_panel,
                                          insufficientSuffix=incomplete_panel, expired=expired_panel,
                                          maxCloseToPublicationHeaderMs=max(publication_ms, default=None)),
                execCloseAfterTimelyReady=dict(missingCloseBlue=missing_close, reachedReleaseDaa=late_close,
                                              withinScoreWindow=timely_close),
                candidateBeforeRelease=on_time, proposedReleaseDaaOffset=lead,
                minimumReleaseDaaOffsetCoveringEligibleSample=max(minimum_leads, default=None),
                scope='Both Ready cutoff headers and a prospective joint receipt. Excludes votes, '
                      'funding, actual inclusion, EXEC publication and prior VSS phase success.')


# A selected header authenticates its parent's state. The ordinary CLI
# sees the PANEL draw at publication+1 and the approval at approval+1.
# Neither observation can carry a response to itself. Equal DAA is legal.
PAID_FINAL_CHILDREN = 4


def earliest_paid_final(rows, publication, *, replay_ms=None, occupied=()):
    """Earliest ordinary CLI Final index, before applying the signed DAA cap.

    A local G14 or Final packet cannot displace an existing specialized
    transaction. Observation headers need no reserved packet slot. With
    replay_ms=None use only selected order, never synthetic timestamps.
    """
    if replay_ms is not None and replay_ms < 0:
        raise ValueError("negative Panel replay duration")
    if publication is None or publication + PAID_FINAL_CHILDREN >= len(rows):
        return None
    observed = publication + 1
    for approval in range(observed + 1, len(rows) - 2):
        if approval in occupied:
            continue
        if replay_ms is not None and rows[approval][3] - rows[observed][3] < replay_ms:
            continue
        # Delaying approval cannot produce an earlier free Final slot.
        return next((i for i in range(approval + 2, len(rows)) if i not in occupied), None)
    return None


def original_intake_room(rows, close, panel, release, expiry, *, occupied=(), local_packets=False):
    """RFC-0006 §6.1: a child authenticates EXEC before a later Original.

    LocalMad2::combined_selection cannot add a pinned EXEC or Original
    alongside unrelated lifecycle traffic. Ordinary RPC submission has a
    separate selector, so keep its timing upper bound distinct.
    """
    if local_packets and close in occupied:
        return None
    # A certificate at panel-2 leaves only its observing child before close.
    # That child cannot also carry the miner's response to its own header.
    publication = earliest_publication(rows, close, release, expiry, panel - 2, occupied=occupied)
    if publication is None:
        return None
    last = panel - 1
    if local_packets:
        while last > publication + 1 and last in occupied:
            last -= 1
        if last <= publication + 1:
            return None
    return rows[last][3] - rows[publication + 1][3]


def earliest_publication(rows, close, release, expiry, end, *, occupied=()):
    """Earliest ordinary TB1 worker publication, with an exclusive end index.

    The short-freeze carrier is checked at inclusion, but non-event holders
    reserve their votes only after observing release_from_daa on the selected
    head (common/release.rs). A candidate reaching that DAA cannot carry the
    resulting votes yet. Keep this separate from GC2 event-linked service.
    """
    for freeze in range(close + 4, end - 2):
        # Short-freeze is a singleton lifecycle carrier. The batch and
        # certificate are not singletons under the ordinary ROLE selector.
        if freeze in occupied:
            continue
        parent = rows[freeze - 1]
        if parent[1] - rows[close][1] < 3 or parent[2] - rows[close][2] < 1 or parent[2] < release:
            continue
        publication = freeze + 2
        return publication if rows[publication][2] < expiry else None
    return None


def initial_recovery_window(proposal, samples, private_round_bytes=None, *, parent_carriage=False):
    """Apply the native inclusive blue lead and exclusive DAA expiry to observed header increments."""
    tip, blue, daa, _ = samples[0]
    start, end = proposal['validFromDaa'], proposal['deadlineExclusiveDaa']
    # bind-tb1-keys reads the state committed by the selected header, which
    # first includes the recovery duty in the recovery block's selected child.
    binding_intervals = len(proposal['seats']) + int(parent_carriage)
    ceilings = {purpose: row['vssAndFreezeBlue'][0] - binding_intervals - 1 for purpose, row in proposal['rounds'].items()}
    latest = min(ceilings.values())
    # The worker needs all four owner bindings and provisions strictly before the first cut.
    # Each accepted binding needs its own selected block after the recovery.
    first_cut = min(row['vssAndFreezeBlue'][0] for row in proposal['rounds'].values())
    rows = list(reversed(samples))
    hit = missed = incomplete = 0
    keys_ready = keys_late = keys_incomplete = 0
    exchange_open = {purpose: 0 for purpose in proposal['rounds']}
    all_exchanges_open = 0
    transport = {purpose: dict(complete=0, incomplete=0, alreadyClosed=0, minimumIntervals=None)
                 for purpose in proposal['rounds']}
    for i, (_, origin_blue, origin_daa, _) in enumerate(rows[:-1]):
        for j in range(i + 1, len(rows)):
            _, candidate_blue, candidate_daa, _ = rows[j]
            at_blue = blue + candidate_blue - origin_blue
            at_daa = daa + candidate_daa - origin_daa
            if at_blue > latest or at_daa >= end:
                missed += 1
                keys_late += 1
                break
            if at_daa >= start:
                hit += 1
                # Four distinct selected children carry the four key bindings.
                # Include observed blue jumps even when a suffix ends early.
                final_index = j + binding_intervals
                observed_end = min(final_index, len(rows) - 1)
                last_blue = blue + rows[observed_end][1] - origin_blue
                last_daa = daa + rows[observed_end][2] - origin_daa
                # Each owner binding checks the selected duty's exclusive DAA at inclusion.
                # Even an incomplete suffix is too late once that boundary has been reached.
                if last_daa >= proposal['serviceUntilExclusive'] or last_blue + final_index - observed_end >= first_cut:
                    keys_late += 1
                elif final_index < len(rows):
                    keys_ready += 1
                    # Fresh custody begins only after all four openings are visible.
                    # The worker stops each private exchange at its releaseFromDaa.
                    open_purposes = [p for p, row in proposal['rounds'].items() if last_daa < row['releaseFromDaa']]
                    for purpose in open_purposes:
                        exchange_open[purpose] += 1
                    if private_round_bytes is not None:
                        for purpose, schedule in proposal['rounds'].items():
                            row = transport[purpose]
                            for stop in range(final_index, len(rows)):
                                projected_blue = blue + rows[stop][1] - origin_blue
                                projected_daa = daa + rows[stop][2] - origin_daa
                                if (projected_blue >= schedule['vssAndFreezeBlue'][0]
                                        or projected_daa >= schedule['releaseFromDaa']):
                                    intervals = stop - final_index
                                    if intervals == 0:
                                        row['alreadyClosed'] += 1
                                    else:
                                        row['complete'] += 1
                                        previous = row['minimumIntervals']
                                        row['minimumIntervals'] = intervals if previous is None else min(intervals, previous)
                                    break
                            else:
                                row['incomplete'] += 1
                    if len(open_purposes) == len(exchange_open):
                        all_exchanges_open += 1
                else:
                    keys_incomplete += 1
                break
        else:
            incomplete += 1
            keys_incomplete += 1
    if private_round_bytes is not None:
        for row in transport.values():
            count = row['minimumIntervals']
            row['bytesPerSelectedIntervalAtShortestWindow'] = (
                (private_round_bytes + count - 1) // count if count else None)
    return dict(observedTip=tip, observedBlue=blue, observedDaa=daa,
                validFromDaa=start, deadlineExclusiveDaa=end, latestInclusionBlueByPurpose=ceilings,
                windowClosedAtObservedTip=daa >= end or blue >= latest,
                latestRecoveryBlueForFreshCustody=latest,
                selectedIntervalsFromRecoveryToFourthBinding=binding_intervals,
                observedFourBindingDaaRange=(registration_daa_range(samples, binding_intervals)
                                             if len(samples) > binding_intervals else None),
                freshCustodyUnreachableFromTip=daa >= end or blue >= latest,
                **(dict(privateTransportAfterBindings=transport) if private_round_bytes is not None else {}),
                freshVssStart=dict(withAllPurposesOpen=all_exchanges_open, openByPurpose=exchange_open,
                                   evaluatedRegistrationWindows=keys_ready,
                                   scope='At the fourth binding, before any private exchange. Counts only fully observed registration windows.'),
                historicalSuffixes=dict(withPossibleNextInclusion=hit, passedWindow=missed, incomplete=incomplete),
                freshCustodySuffixes=dict(withFourRegistrationBlocks=keys_ready, missedWindow=keys_late,
                                         incomplete=keys_incomplete,
                                         assumption=('One selected child exposes the recovery duty to the CLI before four separate binding blocks.' if parent_carriage
                                                     else 'Four binding blocks immediately after recovery.')),
                scope='Selected header increments relative to this tip. Inclusion also requires the authorized '
                      'cohort, stable anchor, capacity, custody and actual signatures.')


def review_short_timing(proposal, samples, depths):
    """Unsigned initial recovery: every assignment-specific key opening still lies ahead."""
    from fractions import Fraction
    from math import ceil

    review = short_freeze_timing(samples)
    windows = timing_windows(samples)
    lag = max(depths['pruningDepth'], depths['observedBlueLag'])
    recovery_daa = max(samples[0][2], proposal['validFromDaa'])
    binding_deltas = registration_daa_range(samples, len(proposal['seats']))
    # Budget the largest observed four-child DAA increment before projecting
    # pruning maturity from the last registered key in each rate window.
    key_daa = recovery_daa + max(binding_deltas)
    rates = [Fraction(w['deltaDaa'], w['deltaBlue']) for w in windows]
    arrivals = [key_daa + ceil(lag * rate) for rate in rates]
    report = {}
    for purpose, schedule in proposal['rounds'].items():
        deadline = schedule['deadlineExclusiveDaa']
        margins = [deadline - max(daa, schedule['releaseFromDaa']) for daa in arrivals]
        report[purpose] = dict(deadlineExclusiveDaa=deadline, minRemainingDaa=min(margins),
                               maxRemainingDaa=max(margins), windowsWithTimeRemaining=sum(m > 0 for m in margins))
    review['cohortPreparation'] = dict(
        observedTip=samples[0][0], assumedRecoveryDaa=recovery_daa, observedFourBindingDaaRange=binding_deltas,
        projectedLastKeyDaa=key_daa, pruningLagBlue=lag,
        projectedMaturityDaa=[min(arrivals), max(arrivals)], windows=len(windows), rounds=report,
        scope='One preparation wait shared by this cohort. The next ROLE assignment has its own origins. '
              'Positive margins do not establish inclusion, native ancestry, or custody readiness.')
    return review


def review_public_timing(proposal, samples, depths):
    from fractions import Fraction
    from math import ceil

    review = timing_review(samples, proposal['rounds'], depths)
    lag = max(depths['pruningDepth'], depths['observedBlueLag'])
    windows = review['windows']
    durations = [Fraction(w['headerTimeDeltaMs'], w['deltaBlue']) * lag for w in windows
                 if w['headerTimeDeltaMs'] > 0]
    review['onePruningCatchupEstimate'] = dict(
        blue=lag, minimumHeaderMs=ceil(min(durations)) if durations else None,
        maximumHeaderMs=ceil(max(durations)) if durations else None,
        scope='One observed pruning lag projected using each positive header-time window. Excludes transport and inclusion.')
    rates = [Fraction(w['deltaDaa'], w['deltaBlue']) for w in windows]
    for purpose, schedule in proposal['rounds'].items():
        projection = review['estimateUsingHighestObservedDaaPerBlue'][purpose]
        freeze = schedule['vssAndFreezeBlue'][5]
        if freeze < samples[0][1]:
            projection['releaseReview'] = 'freeze already past; inspect its actual selected block'
            continue
        catchup_daa = samples[0][2] + ceil((freeze - samples[0][1] + lag) * max(rates))
        open_daa = max(catchup_daa, schedule['releaseFromDaa'])
        projection['estimatedRemainingDaaAfterStability'] = schedule['deadlineExclusiveDaa'] - open_daa
        projection['releaseReview'] = ('no projected publication window' if open_daa >= schedule['deadlineExclusiveDaa']
                                       else 'positive projected window; verify native ancestry and actual inclusion')
    # A feasible PANEL release window is useful only if a winning Original
    # could enter that PANEL close after EXEC publication.
    estimates = review['estimateUsingHighestObservedDaaPerBlue']
    panel_margin = review['execToNonemptyPanel']['estimatedExtraBlueForDeliveryInferenceAndInclusion']
    margins = {purpose: estimates[purpose].get('estimatedRemainingDaaAfterStability')
               for purpose in ('EXEC', 'PANEL')}
    conflicts = [purpose + ' release deadline' for purpose, margin in margins.items()
                 if margin is not None and margin <= 0]
    if panel_margin is not None and panel_margin < 0:
        conflicts.append('PANEL closes before the projected first Original')
    unknown = panel_margin is None or any(margin is None for margin in margins.values())
    review['paidClaimSchedule'] = dict(
        projection='conflict' if conflicts else 'unknown' if unknown else 'within observed timing bounds',
        conflicts=conflicts, blueMarginBeforePanelClose=panel_margin, daaMarginsAfterStability=margins)
    review['remainingDaaBeforeRecoveryExpiry'] = proposal['deadlineExclusiveDaa'] - samples[0][2]
    review['scope'] = 'Selected-header observations; no guarantee of future inclusion, exact blue cuts or finality.'
    return review


def replay_calendar_peak(modeled, proposal, successor, rolling):
    calendars = [calendar_capacity(modeled, *assignment_windows(modeled, p, 0, p['validFromDaa']),
                                   require_fit=False)['required'] for p in (proposal, successor)]
    for previous, following, oldest in ((proposal, successor, None), (successor, rolling, proposal)):
        report = certificate_overlap_capacity(modeled, previous, following, initial=oldest, require_fit=False)
        calendars.extend((report['required'], report['withPredecessorCaseStillOpen']['required']))
        if oldest is not None:
            calendars.append(report['withInitialAndPredecessorCasesStillOpen']['required'])
    return [max(column) for column in zip(*calendars, strict=True)]


def projected_replay_calendar(profile, proposal, successor, rolling, initial_bounds, successor_bounds):
    """Conservative per-replay projections, not measured costs or new admission rules."""
    # Each phase must cover either generation. Keep the adopted reservations
    # as floors. Only the local diagnostic copy is changed.
    phases = {p: [list(row) for row in rows] for p, rows in profile['phases'].items()}
    stages = {}
    for purpose, phase, key in (('EXEC', 5, 'jointReadyReservation'), ('ROLE', 5, 'roleReadyReplay'),
                                ('ROLE', 7, 'rolePublicationReplay')):
        def bounds(replay):
            return joint_ready_reservation(profile, replay) if purpose == 'EXEC' else replay[key]
        row = phases[purpose][phase]
        work, io = row[2:4]
        a, b = bounds(initial_bounds), bounds(successor_bounds)
        row[2] = max(work, a['signatureChecksUpperBound'], b['signatureChecksUpperBound'])
        row[3] = max(io, a['projectedReadBytes'], b['projectedReadBytes'])
        stages[key] = dict(purpose=purpose, phase=phase, reservedWorkUnits=work, reservedReadBytes=io,
                           additionalSignatureChecks=row[2]-work, additionalReadBytes=row[3]-io)
    work, io = replay_calendar_peak(dict(profile, phases=phases), proposal, successor, rolling)[2:4]
    return dict(stages=stages, peakWorkUnits=work, peakReadBytes=io,
                additionalPartitionWork=max(0, work-profile['partition'][2]),
                additionalPartitionBytes=max(0, io-profile['partition'][3]))


def review_role_continuation(proposal, terms, opening, profile=None, *, paid_duty=None, validated_t12=False,
                             parent_carriage=False):
    """Open CommonRoleTerms and the fixed Borsh ScheduleOpening for the first ordinary handover."""
    fields(terms, 'next_suite next_schedule service_from_daa service_until_exclusive evidence_until_exclusive exposure_sompi max_candidates')
    suite = digest(terms['next_suite'], 64)
    schedule = digest(terms['next_schedule'], 64)
    start, end, evidence, exposure = (uint(terms[k]) for k in (
        'service_from_daa', 'service_until_exclusive', 'evidence_until_exclusive', 'exposure_sompi'))
    maximum = uint(terms['max_candidates'], 32)
    if validated_t12:
        if recovery_ruleset(proposal.get('ruleset')).hex() != PUBLIC_T12_RECOVERY:
            raise ValueError('validated T12 body estimate requires the public recovery ruleset')
        reviewed_stage_policy(profile, ADOPTED_STAGE_POLICY_ID, maximum)
    body = suite + schedule + struct.pack('<QQQQI', start, end, evidence, exposure, maximum)
    policy = hash_bytes('MISAKA/TB1/common-role/terms/v1', body).hex()
    old = proposal['rounds']
    if policy != old['ROLE']['freezePolicy']:
        raise ValueError('ROLE freeze policy does not commit the supplied successor terms')
    if not (old['ROLE']['deadlineExclusiveDaa'] <= start < end <= evidence and exposure and maximum >= 4):
        raise ValueError('invalid successor ROLE service or liability window')
    if len(opening) != 400 or hash_bytes('MISAKA/TB1/common-role/rolling-schedule/v1', opening) != schedule:
        raise ValueError('successor terms do not commit the supplied 400-byte rolling schedule')
    blue_stride, daa_stride = struct.unpack_from('<QQ', opening, 384)
    cuts, releases = [], []
    rounds = {}
    for i, purpose in enumerate(('EXEC', 'PANEL', 'ROLE')):
        *blue, release, expiry = struct.unpack_from('<8Q', opening, 128*i)
        freeze = opening[128*i+64:128*(i+1)]
        if (any(a >= b for a,b in zip(blue, blue[1:])) or not start < release < expiry <= end
                or (purpose == 'ROLE') != (freeze == bytes(64))
                or (purpose == 'PANEL' and freeze.hex() != old['PANEL']['freezePolicy'])):
            raise ValueError(f'invalid successor {purpose} schedule opening')
        rounds[purpose] = dict(vssAndFreezeBlue=blue, releaseFromDaa=release, deadlineExclusiveDaa=expiry)
        cuts.append(blue)
        releases.append(release)
    if (not blue_stride or not daa_stride or end > start + daa_stride
            or max(c[-1] for c in cuts) >= min(c[0] for c in cuts) + blue_stride
            or max(c[-1] for c in cuts) + blue_stride >= 2**64 or evidence + daa_stride >= 2**64
            or cuts[0][-1] <= max(cuts[0][4], cuts[1][4]) + 1 or cuts[0][-1] >= cuts[1][-1]
            or releases[0] >= releases[1]):
        raise ValueError('successor schedule cannot roll forward with independent EXEC and PANEL cuts')
    first = max(start, *(r['deadlineExclusiveDaa'] for r in old.values()))
    if first >= min(releases) or min(c[0] for c in cuts) < 2:
        raise ValueError('no prospective handover before successor preparation')
    review = dict(rolePolicy=policy, scheduleCommitment=schedule.hex(), earliestHandoverDaa=first,
                  lastHandoverBlue=min(c[0] for c in cuts)-2)
    if paid_duty is None:
        paid_duty = public_paid_duty(proposal['ruleset'])
    if paid_duty is not None:
        review['initialFinalWindow'] = paid_final_window(old, paid_duty)
        review['rollingFinalWindow'] = paid_final_window(rounds, paid_duty)
    if profile is not None:
        review['paidOriginalWindow'] = paid_original_window(
            rounds, profile.get('publicationPolicy') in ('TB1SFR01', 'TB1HCR01'))
        successor = dict(rounds=rounds, validFromDaa=first, serviceUntilExclusive=end, evidenceUntilExclusive=evidence)
        check_public_carriers(profile, successor)
        review['singleAssignmentCapacity'] = single_assignment_capacity(profile, successor)
        if profile.get('publicationPolicy') == 'TB1HCR01':
            # Three confirmation edges, certificate, batch and ROLE publication,
            # four successor key bindings, predecessor certificate, activation,
            # then two blue positions before the first successor exchange cut.
            _, activation = handover_offsets(parent_carriage=parent_carriage)
            minimum_gap = 3 + 3 + activation + 2
            first_cut = min(c[0] for c in cuts)
            gaps = dict(initial=first_cut - old['ROLE']['vssAndFreezeBlue'][5],
                        rolling=first_cut + blue_stride - rounds['ROLE']['vssAndFreezeBlue'][5])
            for transition, gap in gaps.items():
                if gap < minimum_gap:
                    raise ValueError(f'{transition} ROLE handover needs at least {minimum_gap} blue positions '
                                     f'from ROLE freeze to successor preparation; got {gap}')
            replay = joint_ready_replay_bounds(rounds, public_capacity_review(rounds, signature_bytes=COMMON_SIGNATURE_BYTES),
                                               validated_t12=validated_t12)
            review['jointReadyReservation'] = joint_ready_reservation(profile, replay)
            review['roleReadyReplay'] = replay['roleReadyReplay']
            review['rolePublicationReplay'] = replay['rolePublicationReplay']
            review['roleHandoverBlueGaps'] = dict(**gaps, minimum=minimum_gap)
            review['certificateOverlapLowerBound'] = certificate_overlap_capacity(profile, proposal, successor)
            # The first ordinary generation may have different release windows
            # and retention from the initial recovery generation. Check the
            # signed rolling schedule against its own shifted successor.
            next_rounds = {
                purpose: dict(vssAndFreezeBlue=[cut + blue_stride for cut in row['vssAndFreezeBlue']],
                              releaseFromDaa=row['releaseFromDaa'] + daa_stride,
                              deadlineExclusiveDaa=row['deadlineExclusiveDaa'] + daa_stride)
                for purpose, row in rounds.items()
            }
            rolling = dict(rounds=next_rounds, evidenceUntilExclusive=evidence + daa_stride)
            review['rollingCertificateOverlapLowerBound'] = certificate_overlap_capacity(profile, successor, rolling, initial=proposal)
            # Both schedules commit to the same stage profile. Size its one EXEC
            # reservation for the larger replay, then check overlap on both axes.
            initial_replay = joint_ready_replay_bounds(old, public_capacity_review(old, signature_bytes=COMMON_SIGNATURE_BYTES),
                                                       validated_t12=validated_t12)
            needed = max(review['jointReadyReservation']['projectedReadBytes'],
                         joint_ready_reservation(profile, initial_replay)['projectedReadBytes'],
                         profile['phases']['EXEC'][5][3])
            stages = list(profile['phases']['EXEC'])
            stages[5] = list(stages[5])
            stages[5][3] = needed
            modeled = dict(profile, phases=dict(profile['phases'], EXEC=stages))
            # Preserve the historical EXEC-only comparison alongside the combined estimate.
            peak = replay_calendar_peak(modeled, proposal, successor, rolling)[3]
            review['projectedIoCalendar'] = dict(execPhase5Bytes=needed, peakReservedReadBytes=peak,
                                                additionalPartitionBytes=max(0, peak - profile['partition'][3]))
            review['projectedReplayCalendar'] = projected_replay_calendar(
                profile, proposal, successor, rolling, initial_replay, replay)
            review['rollingRetentionFloor'] = rolling_retention_floor(profile, rounds, evidence, daa_stride, blue_stride)
    return review


def bound_successor_keys(seats, materials):
    return _bound_successor_keys(seats, materials, b'testnet-12', GENESIS)


def _bound_successor_keys(seats, materials, net, genesis):
    """Hash the ordered public key files produced by prepare_common_role_keys."""
    if len(seats) != 4 or len(materials) != 4:
        raise ValueError('four successor keysets required')
    network = hashlib.blake2b(struct.pack('<Q', len(net)) + net + digest(genesis, 64),
                              key=b'misaka-palw/attempt-v2/network-domain/v1').digest()
    commitments = bytearray()
    used = set()
    for i, (seat, material) in enumerate(zip(seats, materials)):
        if material['algorithm'] != 'ML-DSA-87' or [c['purpose'] for c in material['channels']] != ['EXEC', 'PANEL', 'ROLE']:
            raise ValueError('invalid key suite or channel order')
        signing = digest(material['signingKeyHex'], COMMON_KEY_BYTES)
        channels = bytearray()
        for key, advertised in [(signing, material['endpointKey'])] + [
                (digest(c['publicKeyHex'], COMMON_KEY_BYTES), c['commitment']) for c in material['channels']]:
            value = hash_bytes('MISAKA/TB1/common-role/channel-key/v2', key)
            if not any(key) or key in used or value != digest(advertised, 64):
                raise ValueError('duplicate, empty or mismatched successor key')
            used.add(key)
            if key != signing:
                channels.extend(value)
        identity = (network + bytes([i]) + digest(seat['operator'], 64) +
                    digest(seat['transactionId'], 64) + struct.pack('<I', uint(seat['index'], 32)))
        commitments.extend(hash_bytes('MISAKA/TB1/successor-duty-keys/v1', identity + signing + channels))
    return bytes(commitments)


def successor_key_bindings(seats, materials):
    encode_common_seats(seats)
    roots = bound_successor_keys(seats, materials)
    return [dict(seat=i, **seat, keyCommitment=roots[64*i:64*(i+1)].hex())
            for i, seat in enumerate(seats)]


def paid_devnet_successor_key_bindings(seats, materials, manifest_genesis):
    """Use the genesis returned by the native devnet-1 manifest loader."""
    encode_common_seats(seats)
    if manifest_genesis == GENESIS:
        raise ValueError('public testnet genesis in paid Devnet request')
    roots = _bound_successor_keys(seats, materials, b'devnet-1', manifest_genesis)
    return [dict(seat=i, **seat, keyCommitment=roots[64*i:64*(i+1)].hex())
            for i, seat in enumerate(seats)]


def review_packet(body, manifest, witness):
    if witness:
        raise ValueError("all-bond recovery requires an empty roster witness")
    if len(body) != 1708:
        raise ValueError('new recovery packets require four successor key commitments')
    if len(manifest) != 10520:
        raise ValueError('invalid size for local node review')
    return body + manifest + witness


def check_recovery_template_slots(block):
    """A preview on the parent alone cannot see a competing lifecycle in the current template."""
    rows = block.get('transactions')
    if not isinstance(rows, list) or not rows:
        raise ValueError('missing recovery template transactions')
    for index, tx in enumerate(rows):
        subnet = tx.get('subnetworkId') if isinstance(tx, dict) else None
        if (not isinstance(subnet, str) or len(subnet) != 40 or bytes.fromhex(subnet).hex() != subnet
                or (index == 0) != (subnet == '01' + '00' * 19)):
            raise ValueError('invalid recovery template subnetwork or coinbase')
        if subnet == '4b' + '00' * 19:
            raise ValueError('competing lifecycle in recovery template, reacquire a fresh candidate')


def recovery_candidate(template, head, dag, expected=None):
    """Bind a synchronized template to the virtual view, including same-sink merges."""
    block = template['block']
    h = block['header']
    levels = h.get('parentsByLevel')
    parents = levels[0] if isinstance(levels, list) and levels else None
    virtual = dag.get('virtualParentHashes')
    if (template.get('isSynced') is not True or dag.get('sink') != head['hash']
            or not isinstance(parents, list) or not isinstance(virtual, list)
            or not all(isinstance(p, str) for p in parents + virtual)
            or head['hash'] not in parents or len(set(parents)) != len(parents)
            or sorted(parents) != sorted(virtual)
            or type(h.get('daaScore')) is not int or type(h.get('blueScore')) is not int
            or type(dag.get('virtualDaaScore')) is not int or dag['virtualDaaScore'] != h['daaScore']
            or h['daaScore'] < uint(head['daaScore']) or h['blueScore'] <= uint(head['blueScore'])):
        raise ValueError('recovery template differs from the pinned candidate or virtual view')
    root = h['palwStateRoot']
    digest(root, 64)
    current = dict(daa=uint(h['daaScore']), blue=uint(h['blueScore']), parents=sorted(parents), palwStateRoot=root)
    if expected is not None and (current != expected or type(expected['daa']) is not int or type(expected['blue']) is not int):
        raise ValueError('recovery template differs from the pinned candidate')
    check_recovery_template_slots(block)
    return current


def review_selected_assignment(rpc, body, manifest, witness, pay_address=None, *, network="testnet-12",
                               genesis=GENESIS, expected_candidate=None):
    if expected_candidate is not None and pay_address is None:
        raise ValueError('pinned common recovery preview requires a template')
    packet = review_packet(body, manifest, witness)
    dag = rpc.call('getBlockDagInfo')
    if dag['network'] != network or rpc.call('getPalwNodeStatus')['genesisHash'] != genesis:
        raise ValueError('expected the pinned network and genesis for common recovery preview')
    if rpc.call('getServerInfo')['isSynced'] is not True:
        raise ValueError('common recovery preview requires a synchronized node')
    tip = dag['sink']
    head = rpc.call('getBlock', {'hash': tip, 'includeTransactions': False})['block']['header']
    if head['hash'] != tip:
        raise ValueError('wrong common recovery preview header')
    clock = None
    template_root = None
    key = f'{tip}/{packet.hex()}'
    if pay_address is not None:
        args = dict(payAddress=pay_address, extraData=[])
        candidate = recovery_candidate(rpc.call('getBlockTemplate', args), head, dag, expected_candidate)
        clock = [candidate['daa'], candidate['blue']]
        template_root = candidate['palwStateRoot']
        key += f'/{clock[0]}/{clock[1]}'
    response = rpc.call('getPalwFenceSchedule', {
        'view': 'tb1-common-recovery-preview', 'key': key,
    })
    if response.get('available') is not True or response.get('found') is not True:
        raise ValueError('native common recovery preview unavailable')
    review = json.loads(response['viewJson'])
    assignment = hash_bytes(KEY_BOUND_RECOVERY_CONTEXT, body).hex()
    if (review['point'] != tip or uint(response['nowDaa']) != int(head['daaScore'])
            or (clock is not None and (review.get('candidateClock') != clock
                                       or any(type(v) is not int for v in review['candidateClock'])
                                       or review.get('committedRoot') != template_root))
            or review['assignment'] != assignment or review['commonRecoveryRuleset'] != body[64:96].hex()):
        raise ValueError('native recovery preview differs from the proposal or selected tip')
    # An unchanged tip does not imply the template is still available.
    # A new lifecycle may have taken the slot during the native preview.
    fresh = rpc.call('getBlockTemplate', args) if clock is not None else None
    latest = rpc.call('getBlockDagInfo')
    if latest.get('network') != network or latest.get('sink') != tip:
        raise ValueError('native recovery preview differs from the selected network or tip')
    if clock is not None:
        recovery_candidate(fresh, head, latest, candidate)
    result = dict(point=tip, daa=int(head['daaScore']), assignment=assignment,
                  commonRecoveryRuleset=review['commonRecoveryRuleset'])
    if clock is not None:
        result.update(candidateClock=clock, committedRoot=template_root, lifecycleSlotClear=True)
    return result


def verified_votes(body, manifest, votes, witness, approved, openssl):
    review_packet(body, manifest, witness)
    context = KEY_BOUND_RECOVERY_CONTEXT
    if hash_bytes(context, body).hex() != approved:
        raise ValueError('assignment differs from independently reviewed digest')
    if not 1 <= len(votes) <= 4:
        raise ValueError('one to four distinct original authority signatures required')
    verified = []
    for seat, signature in sorted(votes.items()):
        if seat not in range(4):
            raise ValueError('unknown original authority seat')
        offset = 64 + seat * 2592
        verify_detached(openssl, manifest[offset:offset + 2592], signature, body, context)
        verified.append((seat, signature))
    return verified


def assemble(body, manifest, votes, witness, approved, openssl, *, quorum_only=False):
    if not 3 <= len(votes) <= 4:
        raise ValueError('three or four distinct original authority signatures required')
    ordered = verified_votes(body, manifest, votes, witness, approved, openssl)
    if quorum_only:
        # The approved public fee covers three signatures. Verify every input before selecting the quorum.
        ordered = ordered[:3]
    return (b'TB1RCV03' + body + manifest + bytes([len(ordered)])
            + b''.join(bytes([seat]) + signature for seat, signature in ordered) + witness)


def main():
    import sys
    if sys.argv[1:2] == ["--unsigned-g1"]:
        # A separate parser keeps all legacy signing, output and RPC switches unavailable.
        sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ops"))
        try:
            import testnet12_tb1_generation_candidate as candidate
            return candidate.main(sys.argv[2:])
        finally:
            sys.path.pop(0)
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('manifest', type=Path, help='original bootstrap manifest JSON')
    p.add_argument('proposal', type=Path)
    p.add_argument('--paid-devnet', nargs=4, metavar=('VERIFIER', 'MANIFEST', 'SHA256', 'RELEASE_PROFILE'),
                   help='use the devnet-1 genesis and recovery terms checked by verify-paid-devnet')
    p.add_argument('--common-role-release-v2', nargs=2, metavar=('FILE', 'SHA256'),
                   help='apply the pinned ROLE release profile to isolated Devnet recovery review')
    output = p.add_mutually_exclusive_group()
    output.add_argument('--body-out', type=Path, help='write the exact bytes to sign')
    output.add_argument('--review-out', type=Path, help='write the complete public packet for each local common-authorize signer')
    output.add_argument('--carrier-out', type=Path, help='write the verified signature bundle with its supplied witness')
    output.add_argument('--check-signatures', action='store_true',
                        help='verify collected predecessor votes without producing a certificate')
    p.add_argument('--signature', action='append', default=[], metavar='ORIGINAL_SLOT=FILE')
    p.add_argument('--approved-assignment', help='assignment digest from independent review')
    p.add_argument('--validator-witness', type=Path, help='legacy option, accepts an empty file only')
    p.add_argument('--preview-rpc-port', type=int, help='ask the testnet-12 node to preview this exact unsigned TB1RCV03 request before exporting it')
    p.add_argument('--preview-pay-address', help='also verify immediate inclusion against a synchronized template for this testnet payout address')
    p.add_argument('--miner-execution-ms', type=int, default=0, help='minimum time between the header authenticating EXEC publication and Original inclusion for the conditional Final projection')
    p.add_argument('--panel-replay-ms', type=int, help='include a conditional earliest G14 approval and Final in the timing review using this replay duration')
    p.add_argument('--timing-rpc-port', type=int, help='compare the proposed cuts with selected testnet-12 history (961 headers for the active public TB1 profile, 512 for other authenticated handovers, otherwise 193)')
    p.add_argument('--successor-public-keys', type=Path, nargs=4, help='four public custody JSON files in signed seat order')
    p.add_argument('--protected-block-mass', type=int, nargs=2, metavar=('COMPUTE', 'TRANSIENT'),
                   help='check guaranteed simultaneous Court and ordinary Mass alongside the full TB1 partition; this does not predict template inclusion time')
    p.add_argument('--fleet-boundary', type=Path, help='saved initial recovery boundary observation from palw_fleet_pin.py')
    p.add_argument('--stage-policy', type=Path, help='compare the reviewed capacity table with the signed stagePolicyId')
    p.add_argument('--role-continuation', type=Path, nargs=2, metavar=('TERMS_JSON', 'SCHEDULE_BORSH'),
                   help='open the first ordinary ROLE freeze policy and its successor rolling schedule')
    p.add_argument('--openssl', default='openssl')
    args = p.parse_args()
    if args.miner_execution_ms < 0 or (args.miner_execution_ms and args.panel_replay_ms is None):
        p.error('--miner-execution-ms requires a nonnegative duration and --panel-replay-ms')
    if args.panel_replay_ms is not None and (args.panel_replay_ms < 0 or args.timing_rpc_port is None):
        p.error('--panel-replay-ms requires a nonnegative duration and --timing-rpc-port')
    if args.preview_pay_address and args.preview_rpc_port is None:
        p.error('--preview-pay-address requires --preview-rpc-port')
    exporting = args.body_out or args.review_out or args.carrier_out
    reviewing = exporting or args.check_signatures
    if args.protected_block_mass is not None and not args.stage_policy:
        p.error('--protected-block-mass requires --stage-policy')
    if reviewing and not args.stage_policy:
        p.error('--stage-policy is required to select the signed recovery format')
    if exporting:
        if args.protected_block_mass is None or min(args.protected_block_mass) <= 0:
            p.error('export requires --protected-block-mass with positive reserved Court and ordinary processing requirements in both columns')
    try:
        local = None
        expected_stage_policy = ADOPTED_STAGE_POLICY_ID
        network, genesis, predecessor = 'testnet-12', GENESIS, PREDECESSOR
        if args.common_role_release_v2 and not args.paid_devnet:
            raise ValueError('--common-role-release-v2 requires --paid-devnet')
        if args.paid_devnet:
            verifier, path, pin, economics = args.paid_devnet
            command = [verifier, 'devnet-1', path, pin, economics]
            if args.common_role_release_v2:
                command.extend(['--common-role-release-v2', *args.common_role_release_v2])
            result = subprocess.run(command, capture_output=True, text=True)
            if result.returncode:
                raise ValueError(f"Devnet profile validation failed: {result.stderr.strip()}")
            local = json.loads(result.stdout)
            if args.common_role_release_v2 and local.get('commonRoleReleaseV2', {}).get('inputSha256') != args.common_role_release_v2[1]:
                raise ValueError('Devnet verifier did not attest the requested ROLE release input')
            if local.get('shortCourtProfile') is True:
                expected_stage_policy = SHORT_DEVNET_STAGE_POLICY_ID
            if (local['network'] != 'devnet-1' or local['manifestSha256'] != pin
                    or local['genesis'] == GENESIS or local['predecessorPlan'] == PREDECESSOR
                    or local['capacityPolicy'] != expected_stage_policy):
                raise ValueError('unexpected paid Devnet recovery profile')
            network, genesis, predecessor = local['network'], local['genesis'], local['predecessorPlan']
        public = json.loads(args.manifest.read_bytes())
        manifest = bytes.fromhex(public['planBorshHex'])
        if (len(manifest) != 10520 or public['planId'] != predecessor or
                hash_bytes('MISAKA/private/TB1/isolated-bootstrap/v1', manifest).hex() != predecessor):
            raise ValueError('manifest differs from the pinned predecessor plan')
        proposal = json.loads(args.proposal.read_bytes())
        if local and proposal['ruleset'] != dict(baseConsensusParamsId=local['predecessorParamsId'],
                initialRecoveryActivationDaa=local['recoveryDaa'], commonRolesActivationDaa=local['recoveryDaa'],
                stagePolicyId=local['capacityPolicy']):
            raise ValueError('proposal differs from authenticated Devnet recovery terms')
        body = body_for(proposal, struct.unpack_from('<Q', manifest, 64 + 4 * 2592 + 6 * 8)[0],
                        genesis=genesis, predecessor=predecessor)
        duty_assignment = hash_bytes(COMMON_RECOVERY_CONTEXT, body).hex()
        witness = args.validator_witness.read_bytes() if args.validator_witness else b''
        if witness:
            raise ValueError("all-bond recovery requires an empty roster witness")
        boundary_review = None
        if args.fleet_boundary and local:
            observation = json.loads(args.fleet_boundary.read_bytes())
            checkpoint, nodes = observation['checkpoint'], observation['nodes']
            expected = dict(genesis=genesis, params=local['consensusParamsId'], schedule=local['consensusScheduleId'])
            if (len(nodes) != 4 or len({node['peer'] for node in nodes if node['peer']}) != 4
                    or any(row[k] != v for row in [checkpoint, *nodes] for k, v in expected.items())
                    or any(uint(node['virtualDaa']) < uint(checkpoint['daa']) for node in nodes)):
                raise ValueError('expected four selected-chain observations matching the authenticated Devnet')
            boundary_review = dict(initialRecoveryActivationDaa=local['recoveryDaa'], commonRolesActivationDaa=local['recoveryDaa'])
        elif args.fleet_boundary:
            from palw_fleet_pin import recovery_boundary
            observation = json.loads(args.fleet_boundary.read_bytes())
            boundary_review = recovery_boundary(observation)
            if observation.get('initialRecoveryBoundary') != boundary_review:
                raise ValueError('recorded boundary differs from the four observed virtual DAA scores')
            ruleset = proposal['ruleset']
            if ruleset['baseConsensusParamsId'] != observation['checkpoint']['params'] or any(
                ruleset[field] != boundary_review[field] for field in ('initialRecoveryActivationDaa', 'commonRolesActivationDaa')
            ):
                raise ValueError('signed recovery ruleset differs from the fixed fleet boundary or predecessor params')
        reviewed_policy = None
        if args.stage_policy:
            reviewed_policy = reviewed_stage_policy(json.loads(args.stage_policy.read_bytes()), proposal['ruleset']['stagePolicyId'])
            if exporting and reviewed_policy['stagePolicyId'] != expected_stage_policy:
                raise ValueError('new recovery artifacts require the authenticated stage capacity table for this profile')
            if exporting and not args.fleet_boundary:
                raise ValueError('new recovery artifacts require --fleet-boundary from the build authorization observation')
            check_public_carriers(reviewed_policy['profile'], proposal)
            reviewed_policy['externalBlockMass'] = external_mass_review(reviewed_policy['profile'], args.protected_block_mass)
            reviewed_policy['singleAssignmentCapacity'] = single_assignment_capacity(reviewed_policy['profile'], proposal)
        policy = reviewed_policy['profile'].get('publicationPolicy') if reviewed_policy else None
        short = policy in ('TB1SFR01', 'TB1HCR01')
        key_bound = policy == 'TB1HCR01'
        if reviewing and not key_bound:
            raise ValueError('new recovery artifacts require the TB1HCR01 successor key commitments')
        if bool(args.successor_public_keys) != key_bound:
            raise ValueError('the authenticated handover policy requires four public key files')
        context = KEY_BOUND_RECOVERY_CONTEXT if key_bound else COMMON_RECOVERY_CONTEXT
        seat_bindings = []
        if key_bound:
            materials = [json.loads(path.read_bytes()) for path in args.successor_public_keys]
            seat_bindings = (paid_devnet_successor_key_bindings(proposal['seats'], materials, genesis) if local else
                             successor_key_bindings(proposal['seats'], materials))
            body += b''.join(bytes.fromhex(seat['keyCommitment']) for seat in seat_bindings)
        assignment = hash_bytes(context, body).hex()
        loads = capacity_review(proposal, short_freeze=short, authenticated_handover=key_bound,
                                protected_mass=args.protected_block_mass)
        if key_bound:
            reviewed_policy['jointReadyReservation'] = joint_ready_reservation(reviewed_policy['profile'], loads)
        if key_bound and reviewing:
            packing = loads['initialCarrierPacking']
            # Public assembly carries exactly the funded quorum, including when four votes arrive.
            label = 'threeSignatures'
            if packing['minimumBlocks'][label] is None:
                raise ValueError(f"initial recovery or key binding cannot fit beside protected block Mass: "
                                 f"{packing['headroomAfterLargestCarrier'][label]}")
        if short and reviewing and not loads['paidOriginalWindow']['fitsEarliestOriginal']:
            minimum = loads['paidOriginalWindow']['minimumBlueGap']
            raise ValueError(f'short-freeze plan cannot include a paid Original before PANEL close (minimum blue gap {minimum})')
        timing = None
        if args.timing_rpc_port is not None:
            from contextlib import closing
            from misaka_wrpc_json import WsRpc
            with closing(WsRpc(port=args.timing_rpc_port, timeout=10)) as rpc:
                if local and rpc.call('getPalwNodeStatus')['genesisHash'] != genesis:
                    raise ValueError('timing node differs from the selected Devnet genesis')
                headers = 512 if key_bound else 193
                if key_bound and not local and public_paid_duty(proposal['ruleset']) is not None:
                    # The paid T12 trial has 584 Blue to Ready and 344 DAA through ROLE.
                    headers = 961
                samples = observe_timing(rpc, headers=headers, network=network)
                if not key_bound:
                    depths = publication_depths(rpc, samples[0])
                if key_bound:
                    timing = dict(publicationPolicy=policy, vssInclusionWindows=vss_inclusion_windows(
                                      proposal['rounds'], samples[0][1], samples, reviewed_policy['profile']['phases']),
                                  jointReady=joint_ready_projection(proposal['rounds'], samples[0][1], samples[0][2], samples,
                                                                   panel_replay_ms=args.panel_replay_ms, miner_execution_ms=args.miner_execution_ms),
                                  closeDepth=short_freeze_timing(samples, authenticated_handover=True,
                                                                 parent_carriage=not local),
                                  recoveryWindow=initial_recovery_window(proposal, samples, loads['privateExchange']['logicalBytesPerRound'], parent_carriage=True),
                                  cohortPreparation='owner key registration, handover inclusion and lead time must be verified')
                elif short:
                    timing = review_short_timing(proposal, samples, depths)
                elif reviewed_policy is not None:
                    timing = review_public_timing(proposal, samples, depths)
                else:
                    timing = dict(publicationPolicy='unverified', legacyProjection=review_public_timing(
                        proposal, samples, depths), shortFreezeProjection=review_short_timing(proposal, samples, depths))
        if key_bound and timing and timing['recoveryWindow']['freshCustodyUnreachableFromTip'] and reviewing:
            raise ValueError('insufficient remaining recovery DAA or selected blocks for parent-state visibility and four CLI key registrations before fresh VSS preparation')
        continuation = None
        if args.role_continuation:
            terms_path, schedule_path = args.role_continuation
            terms = json.loads(terms_path.read_bytes())
            paid_duty = None
            if local:
                paid_duty = (local['courtTiming'] if expected_stage_policy == SHORT_DEVNET_STAGE_POLICY_ID
                             else json.loads(Path(economics).read_bytes())['palw_common_duty'])
            opening = schedule_path.read_bytes()
            continuation = review_role_continuation(
                proposal, terms, opening,
                reviewed_policy['profile'] if reviewed_policy else None,
                paid_duty=paid_duty, parent_carriage=bool(exporting and not local))
            if exporting and not local:
                check_public_export_policies(proposal, terms, opening)
            if key_bound:
                maximum = terms['max_candidates']
                reviewed_stage_policy(reviewed_policy['profile'], proposal['ruleset']['stagePolicyId'], maximum)
                minima = public_evidence_bytes(maximum)
                continuation['publicEvidenceRetention'] = dict(maxCandidates=maximum, bytesByPurpose=minima,
                                                               bytesPerAssignment=sum(minima.values()))
            if key_bound and reviewing and not continuation['paidOriginalWindow']['fitsEarliestOriginal']:
                raise ValueError('successor rolling schedule cannot include a paid Original strictly before PANEL close')
        elif key_bound and reviewing:
            raise ValueError('preparing a recovery artifact requires --role-continuation terms and rolling schedule')
        native_preview = None
        if args.preview_rpc_port is not None:
            if not key_bound:
                raise ValueError('native preview requires a TB1HCR01 stage policy and the four successor public keys')
            from contextlib import closing
            from misaka_wrpc_json import WsRpc
            with closing(WsRpc(port=args.preview_rpc_port, timeout=30)) as rpc:
                native_preview = review_selected_assignment(rpc, body, manifest, witness, args.preview_pay_address,
                                                            network=network, genesis=genesis)
        vote_review = None
        if args.carrier_out or args.check_signatures:
            if not args.approved_assignment:
                raise ValueError('checking predecessor signatures requires --approved-assignment')
            votes = {}
            for item in args.signature:
                slot, sep, filename = item.partition('=')
                if not sep or slot not in ('0', '1', '2', '3') or int(slot) in votes:
                    raise ValueError('expected distinct original seats 0..3 as SLOT=FILE')
                votes[int(slot)] = Path(filename).read_bytes()
            if args.check_signatures:
                ordered = verified_votes(body, manifest, votes, witness, args.approved_assignment, args.openssl)
                seats = [seat for seat, _ in ordered]
                vote_review = dict(assignment=assignment, verifiedOriginalSeats=seats,
                                   additionalSeatsRequired=max(0, 3 - len(seats)))
            else:
                carrier = assemble(body, manifest, votes, witness, args.approved_assignment, args.openssl, quorum_only=True)
                seats = sorted(votes)
                vote_review = dict(assignment=assignment, verifiedOriginalSeats=seats,
                                   certificateOriginalSeats=seats[:3], additionalSeatsRequired=0)
                with args.carrier_out.open('xb') as dst:
                    dst.write(carrier)
        elif args.review_out:
            if args.signature or args.approved_assignment:
                raise ValueError('review requires an unsigned proposal')
            packet = review_packet(body, manifest, witness)
            with args.review_out.open('xb') as dst:
                dst.write(packet)
        elif args.signature or args.approved_assignment or args.validator_witness:
            raise ValueError('signature options require --carrier-out or --check-signatures')
        elif args.body_out:
            with args.body_out.open('xb') as dst:
                dst.write(body)
        print(json.dumps(dict(proposal=proposal, genesis=genesis, predecessor=predecessor, generation=1,
                              fleetBoundary=boundary_review, nativePreview=native_preview, signatureReview=vote_review, context=context if reviewed_policy else None, dutyAssignment=duty_assignment, signedRuleset=body[64:96].hex(),
                              assignment=assignment if reviewed_policy else None, bodyBytes=len(body) if reviewed_policy else None,
                              roleContinuation=continuation, successorKeyBindings=seat_bindings, publicCarrierMassReview=loads, reviewedStagePolicy=reviewed_policy, observedTiming=timing,
                              roster=body[312:376].hex(), schedule=body[824:888].hex(),
                              chainChecksPending=['activation and predecessor state', 'anchor stability',
                                                 'inclusion DAA and blue', 'funded bond eligibility and duty capacity']),
                         indent=2))
    except (ValueError, KeyError, OSError, TypeError) as error:
        p.error(str(error))


if __name__ == '__main__':
    main()
