"""Conservative first-Job carrier screen. No generation, signing or ledger writes.

Indices count selected edges from the recovery placement (or the first
selected parent at A for a T12 replacement). Court, ROLE and
other unavailable indices are supplied by the caller. The screen assumes
one exclusive carrier per assigned edge, including the three publication
edges. Passing it is neither a native reservation nor proof of inclusion.
"""
from itertools import pairwise

from testnet12_public_fence_preflight import require, uint
from testnet12_tb1_ready_room import LOADS


def screen(rows, cuts, rates, windows, *, occupied, protected, final_width, role_phases=(), stage_blocks=None,
           replacement_slots=None):
    """Use only the given fixed closes. Do not search for another origin."""
    names = ('EXEC', 'PANEL')
    require(rows and set(cuts) == set(windows) == set(names) and uint(final_width)
            and all(uint(row[1]) and uint(row[2]) and row[0] for row in rows)
            and len({rows[0][4], *(row[0] for row in rows)}) == len(rows)+1
            and all(a[0] == b[4] and a[1] < b[1] and a[2] <= b[2] for a,b in pairwise(rows)),
            'invalid selected history or incomplete plan')
    for name in names:
        seq = cuts[name]
        lo, hi = windows[name]
        require(len(seq) == 6 and all(uint(i) and 0 < i < len(rows) for i in seq)
                and all(a < b for a,b in pairwise(seq))
                and len(rates[name]) == 4 and all(uint(n) and n for n in rates[name])
                and uint(lo) and uint(hi) and lo < hi, 'invalid stage or release window')
    require(all(isinstance(group, (set, frozenset)) and all(uint(i) and i < len(rows) for i in group)
                for group in (occupied, protected)), 'invalid earlier reservation')
    if stage_blocks is not None:
        require(set(stage_blocks) == {'EXEC','PANEL','ROLE'} and
                all(len(seq) == 4 and all(isinstance(xs, (set, frozenset))
                    and all(uint(i) and i < len(rows) for i in xs) for xs in seq)
                    for seq in stage_blocks.values()), 'invalid VSS exclusions')
    def excluded(name, phase):
        return unavailable if stage_blocks is None else protected | stage_blocks[name][phase]

    # A ROLE phase is an existing obligation, not a requirement to wait for
    # the next committee. Only capacity in excess of that obligation may
    # be used. A truncated interval is not evidence of future spare room.
    unavailable = occupied | protected
    spare = {}
    phase_at = {}
    previous_stop = 0
    for phase, (first, stop, need) in enumerate(role_phases):
        require(all(uint(i) for i in (first,stop,need)) and first < stop and 0 < need <= stop-first,
                'invalid protected phase')
        require(phase < 4 and first >= previous_stop, 'overlapping ROLE phases')
        previous_stop = stop
        if first >= len(rows):
            continue
        end = min(stop, len(rows))
        blocked = excluded('ROLE', phase)
        slots = [i for i in range(first, end) if i not in blocked]
        phase_at.update(dict.fromkeys(slots, first))
        available = len(slots)
        if stop <= len(rows) and available < need:
            return dict(status='roleCapacity', purpose='ROLE', required=need, available=available,
                        first=first, last=stop-1, signingAuthorized=False, reserved=False)
        spare[first] = available - need if stop <= len(rows) else 0
    staged = {}

    def result(status, **fields):
        return dict(status=status, signingAuthorized=False, reserved=False, **fields)

    def free(i, blocked=unavailable):
        return i not in blocked and i not in staged and spare.get(phase_at.get(i), 1) > 0

    def place(i, label):
        if i in phase_at:
            spare[phase_at[i]] -= 1
        staged[i] = label

    def take(label, begin, end, need=1, blocked=unavailable):
        for i in range(begin, end):
            if free(i, blocked):
                place(i, label)
                need -= 1
                if not need:
                    return i
        return None

    a, p = (cuts[k][-1] for k in names)
    if a >= p:
        return result('closeOrder')
    # The T12 replacement registers four owners *before* its opening.
    # Its fixed schedule is supplied independently of carrier availability.
    # This conservative CLI path observes each receipt's child before the
    # next submission. The extra edges are not new consensus requirements.
    fixed = [(a, 'EXEC'), (p, 'PANEL')]
    if replacement_slots is None:
        fixed.insert(0, (0, 'recovery'))
    else:
        slots = replacement_slots
        require(isinstance(slots, tuple) and len(slots) == 5 and all(uint(i) and 0 < i < len(rows) for i in slots)
                and all(x < y for x, y in pairwise(slots)), 'expected four ordered registrations and one opening')
        start = min(cuts[k][0] for k in names)
        if (slots[0] < 2 or any(y - x < 2 for x, y in pairwise(slots)) or slots[-1] + 1 >= start
                or rows[slots[-1]][2] >= rows[0][2] + 16 or rows[slots[-1]][1] > rows[0][1] + 34
                or rows[start][2] < rows[0][2] + 16):
            return result('replacementWindow')
        for i, label in zip(slots, ('seat',)*4 + ('opening',), strict=True):
            if not free(i):
                return result('occupied', purpose=label, edge=i)
            place(i, label)
    for i, label in fixed:
        if not free(i):
            return result('occupied', purpose=label, edge=i)
        if i and rows[i][2] >= windows[label][0]:
            return result('lateClose', purpose=label, edge=i)
        place(i, label)
    if replacement_slots is None and take('key', 2, min(cuts[k][0] for k in names), 4) is None:
        return result('keyCapacity')

    # Allocate fixed-deadline VSS intervals across both lanes, never counting
    # any single carrier twice. Each phase uses (start, end].
    phases = sorted((end, start, name, j) for name in names
                    for j,(start,end) in enumerate(pairwise(cuts[name][:5])))
    for end,start,name,j in phases:
        rate = rates[name][j]
        need = (LOADS['independentMaxima'][j] + rate - 1) // rate
        before = len(staged)
        if take(name + str(j), start + 1, end + 1, need, excluded(name, j)) is None:
            return result('stageCapacity', purpose=name, phase=j, first=start+1, last=end,
                          required=need, available=len(staged)-before)
    ready = max(cuts[k][4] for k in names)
    joint_end = a - 1
    if replacement_slots is not None:
        while joint_end > ready + 1 and rows[joint_end-1][1] + 2 > rows[0][1] + 269:
            joint_end -= 1
    if take('JointReady', ready + 1, joint_end) is None:
        return result('jointCapacity')

    def publish(name, close, stop):
        release, expiry = windows[name]
        for i in range(close + 4, stop - 2):
            if rows[i+2][2] >= expiry:
                break
            if rows[i-1][2] < release or rows[i-1][2] <= rows[close][2]:
                continue
            batch = range(i, i+3)
            affected = [phase_at[j] for j in batch if j in phase_at]
            if all(free(j) for j in batch) and all(affected.count(k) <= spare[k] for k in affected):
                return take(name + 'Publication', i, i+3, 3)
        return None

    ex = publish('EXEC', a, p - 2)
    if ex is None:
        return result('execPublication')
    if take('Original', ex + 2, p - 1) is None:
        return result('originalCapacity')
    pub = publish('PANEL', p, len(rows))
    if pub is None:
        return result('panelPublication')
    approval = take('G14', pub + 2, len(rows))
    if approval is None:
        return result('approvalCapacity')
    final = take('Final', approval + 2, len(rows)-1)
    if final is None or rows[final][2] - rows[a][2] > final_width:
        return result('finalCapacity')
    return result('carrierRoomOnly', countedEdges=len(staged), finalChild=final+1)


def compare(capture, *, masses=None):
    """Compare edge counts on one pinned history; never translate a signed contract."""
    from collections import Counter
    from testnet12_tb1_first_window import _checked_trace, FINAL_WIDTH, POLICY
    from testnet12_mad2_first_preflight import document
    from testnet12_tb1_history import ADOPTED_STAGE_POLICY_ID, reviewed_stage_policy
    from testnet12_tb1_ready_room import stage_rates
    from testnet12_tb1_g1_adoption import INITIAL, WINDOWS

    rows = _checked_trace(capture)
    require(len(rows) <= 10_000_000 // 900, 'excessive history for first-Job screen')
    policy = document(POLICY.read_bytes())
    reviewed_stage_policy(policy, ADOPTED_STAGE_POLICY_ID, 3300)
    names = ('EXEC','PANEL','ROLE')
    rates = {k:stage_rates(policy['phases'][k]) for k in names}
    # Hypothesis only: treat the six offsets as counts of real parent edges.
    # Include the first concurrent ROLE phase in the common observation horizon.
    cuts = dict(zip(names[:2], INITIAL[:2], strict=True))
    begin, end = INITIAL[2][:2]
    count = (LOADS['independentMaxima'][0] + rates['ROLE'][0] - 1) // rates['ROLE'][0]
    result = {}
    modes = ['ignoreHeaderOccupancy', 'exclusiveHeaders']
    if masses is not None:
        from testnet12_tb1_carrier_audit import LIMIT
        require(len(masses) == len(rows) and all(len(m) == 3 and all(map(uint,m)) for m in masses),
                'unbound mass observations')
        blocked = {k:[{i for i,m in enumerate(masses) if rows[i][6] != 8 or
                       any(m[j] + envelope[j] > LIMIT for j in (0,1))}
                      for envelope in policy['phases'][k][1:5]] for k in names}
        modes.append('exclusiveControlsWithStageMass')
    for mode in modes:
        outcomes = Counter()
        for start in range(len(rows) - end):
            path = rows[start:start+end+1]
            occupied = {i for i,x in enumerate(path) if x[5] > 1 or x[6] != 8} if mode != 'ignoreHeaderOccupancy' else set()
            slots = None
            if mode == 'exclusiveControlsWithStageMass':
                slots = {k:[{j for j in range(len(path)) if start+j in xs}
                            for xs in groups] for k,groups in blocked.items()}
            windows = {k:(path[0][2]+a, path[0][2]+b) for k,(a,b) in zip(names[:2], WINDOWS[:2], strict=True)}
            r = screen(path, cuts, rates, windows, occupied=occupied, protected=set(),
                       role_phases=((begin+1, end+1, count),), final_width=FINAL_WIDTH, stage_blocks=slots)
            outcomes[r['status']] += 1
        result[mode] = dict(outcomes)
    require(len(rows) > end, 'not enough observations for shared ROLE phase')
    return dict(hypotheticalEdgesOnly=True, signingAuthorized=False, reserved=False,
                origins=len(rows)-end, outcomes=result)


if __name__ == '__main__':
    import argparse
    from hashlib import sha256
    import json
    from pathlib import Path
    from testnet12_mad2_first_preflight import document

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('capture', type=Path)
    parser.add_argument('--sha256', required=True)
    args = parser.parse_args()
    raw = args.capture.read_bytes()
    require(sha256(raw).hexdigest() == args.sha256, 'changed selected capture')
    print(json.dumps(dict(source=args.sha256, **compare(document(raw))), indent=2))
