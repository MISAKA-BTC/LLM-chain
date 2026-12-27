"""Read-only time diagnostics for private jobs with independently selected profiles. No I/O.

The caller authenticates the contract, selected records and parent first. None of
these results constitutes authorization, a consensus decision or a retry rule.
"""
from dataclasses import dataclass
from .paired_candidate import COMMIT as SOURCE



MAX = (1 << 64) - 1
# Each entry gives a lower bound on Blue distance from the preceding event.
# A certificate needs an observing child before the worker can use it. A
# complete G14 group also needs its own observing child before Final inclusion.
GAPS = dict(EXEC=0, ExecCertificate=6, Original=2, PANEL=2, ShortFreeze=4,
            Release=1, Certificate=1, G14=2, Final=2)
STAGES = tuple(GAPS)
RECEIPT = 'FinalReceipt'


@dataclass(frozen=True)
class Review:
    status: str
    reason: str
    open_daa: int
    last_final_daa: int
    final_blue_floor: int
    final_daa_floor: int
    remaining_edges: int
    receipt_blue_floor: int


def _need(ok, reason):
    if not ok:
        raise ValueError(reason)


def _uint(value):
    _need(type(value) is int and 0 <= value <= MAX, 'invalid unsigned clock')
    return value


def _id(value):
    _need(type(value) is str and len(value) == 128 and value != '0'*128
          and all(c in '0123456789abcdef' for c in value), 'invalid selected block')
    return value


def _schedule(native, clock, post, generation, rounds, *, initial):
    build = native['build']
    rules = native['tb1Generation']['rules']
    _need(native['network'] == 'devnet-1' and build['sourceCommit'] == SOURCE
          and build['privateIntegrationClock'] is True and build['privateIntegrationConfig'] is True
          and native['shortCourtProfile'] is False and native['deferredAwardProfile'] is False
          and rules['receipt_calendar'] is True and rules['genesis'] == _id(native['genesis'])
          and rules['daa_after_start'] == [[156,162],[162,170],[284,316]]
          and all(type(v) is int for pair in rules['daa_after_start'] for v in pair)
          and _uint(native['fullDaa']) == 16 and _uint(native['recoveryDaa']) == 40
          and _uint(clock['from_daa']) == _uint(post['from_daa']) == 40
          and 0 < _uint(post['notice_width_daa']) < _uint(clock['notice'])
          and clock['notice'] - post['notice_width_daa'] == 16
          and post.get('deferred_award') is None and _uint(generation) in ((1,) if initial else (5,6)),
          'wrong private generation or calendar')
    start = 141 + (generation - 1)*316
    windows = rules['daa_after_start']
    if initial:
        from .first_window import active_at
        _need(active_at(native) == 142, 'wrong initial activation')
        windows = ((136,143),(144,152),(284,316))
    for name, (lo, hi) in zip(('EXEC','PANEL','ROLE'), windows, strict=True):
        row = rounds[name]
        _need((_uint(row['releaseFromDaa']), _uint(row['deadlineExclusiveDaa'])) == (start+lo,start+hi),
              'different accepted generation schedule')
    exec_blue, panel_blue = (_uint(rounds[k]['vssAndFreezeBlue'][5]) for k in ('EXEC','PANEL'))
    if initial:
        _need((exec_blue,panel_blue,_uint(rounds['ROLE']['vssAndFreezeBlue'][5])) == (551,568,846),
              'wrong first freeze')
    else:
        _need(exec_blue > 0 and panel_blue == exec_blue+16, 'different 316 close spacing')
    return start, exec_blue, panel_blue


def review(**inputs):
    return _review(initial=False, **inputs)


def review_first(**inputs):
    return _review(initial=True, **inputs)


def _review(*, initial, native, clock, post, generation, rounds, point, header, stage, history,
           registration=None, draw_deadline=None, hard_end=None, reservation_expiry=None,
           packet_deadline=None):
    """Inspect a proposed next edge, or reconcile an already included Final.

    history contains exactly the prior, independently matched selected stages.
    For FinalReceipt include Final there, supply its direct child as point and
    header=None. For all other stages header is the actual next template header.
    """
    start, exec_blue, panel_blue = _schedule(native, clock, post, generation, rounds, initial=initial)
    receipt = stage == RECEIPT
    _need(stage in STAGES or receipt, 'unknown stage')
    _need(type(history) is dict, 'selected history required')
    prior = STAGES if receipt else STAGES[:STAGES.index(stage)]
    _need(set(history) == set(prior), 'missing prerequisite or speculative history')
    tip = _id(point['sink'])
    parent = _id(point['parent'])
    tip_blue, tip_daa, virtual = (_uint(point[k]) for k in ('blue','daa','virtual'))
    _need(tip != parent and tip_daa <= virtual, 'unusable parent clock')
    if receipt:
        _need(header is None, 'receipt uses actual inclusion and direct child')
        blue, daa = _uint(history['Final']['blue']), _uint(history['Final']['daa'])
    else:
        blue, daa = _uint(header['blueScore']), _uint(header['daaScore'])
        _need(header['parentsByLevel'][0] == [tip] and blue == tip_blue+1 and daa == virtual,
              'different parent or template clock')

    if registration is None:
        _need(stage == 'EXEC', 'signed opening required after EXEC')
        opened = daa
    else:
        _need(_uint(registration['slot']) == (0 if initial else generation-5) and registration['gc2_terms'] is None
              and registration['deferred_award'] is None and registration.get('fast_final') is None
              and registration['ticket_qualified_panel'] is True,
              'foreign slot or registration profile')
        opened = _uint(registration['open_daa'])
        terms = registration['post_final']
        _need(_uint(terms['last_final_daa']) == opened+16
              and _uint(terms['notice_width_daa']) == post['notice_width_daa']
              and opened+16 < _uint(registration['deadline_exclusive_daa']),
              'signed Final or registration terms changed')
        if stage == 'EXEC':
            _need(opened == daa, 'stale ordinary EXEC quotation')
    last = _uint(opened+16)

    # Historical service clocks are checked at their own candidate, not at
    # today's observation. Missing stamps are never replaced with estimates.
    limits = {name:MAX for name in STAGES}
    release = rounds['PANEL']['releaseFromDaa']
    end = rounds['PANEL']['deadlineExclusiveDaa']
    limits.update(EXEC=rounds['EXEC']['releaseFromDaa'], ExecCertificate=rounds['EXEC']['deadlineExclusiveDaa'],
                  PANEL=release, ShortFreeze=end, Release=end, Certificate=end)
    if registration is not None:
        for name in ('EXEC','Original','PANEL','G14'):
            limits[name] = min(limits[name],registration['deadline_exclusive_daa'])
    if stage in ('G14','Final',RECEIPT):
        _need(draw_deadline is not None and hard_end is not None, 'missing G14 duty clocks')
    if draw_deadline is not None:
        limits['Certificate'] = min(limits['Certificate'], _uint(draw_deadline))
        limits['G14'] = min(limits['G14'], draw_deadline)
    if hard_end is not None:
        limits['G14'] = min(limits['G14'], _uint(hard_end))
    if stage in ('Final',RECEIPT):
        _need(reservation_expiry is not None, 'missing Final reservation')
    if reservation_expiry is not None:
        limits['Final'] = _uint(reservation_expiry)
    if packet_deadline is not None:
        _need(stage in ('G14','Final'), 'unexpected packet deadline')
        _uint(packet_deadline)

    lows = {'EXEC':157 if initial else start, 'ExecCertificate':rounds['EXEC']['releaseFromDaa'],
            'ShortFreeze':release, 'Release':release, 'Certificate':release}
    exact = {'EXEC':exec_blue, 'PANEL':panel_blue}
    ids = set()
    previous_blue = previous_daa = 0
    for name in prior:
        row = history[name]
        block = _id(row['sink'])
        b, d = _uint(row['blue']), _uint(row['daa'])
        _need(block not in ids and (block != tip or b == tip_blue) and (block != parent or b+1 == tip_blue)
              and b >= previous_blue+GAPS[name] and b == exact.get(name,b)
              and max(previous_daa,lows.get(name,0)) <= d < limits[name]
              and (name != 'EXEC' or opened <= d)
              and (name != 'Final' or d <= last), 'inconsistent selected '+name)
        ids.add(block)
        previous_blue,previous_daa = b,d
    if prior:
        _need(previous_blue <= tip_blue and previous_daa <= tip_daa
              and (history[prior[-1]]['sink'] == tip) == (previous_blue == tip_blue)
              and (previous_blue != tip_blue or previous_daa == tip_daa)
              and (previous_blue+1 != tip_blue or history[prior[-1]]['sink'] == parent),
              'selected prefix differs from the supplied parent')
    if receipt:
        _need(parent == history['Final']['sink'] and tip_blue == blue+1, 'wrong Final observing child')
        return Review('receipt-clock-fits','Final included within its original clock',opened,last,blue,daa,0,tip_blue)

    # Blue gaps are not DAA costs. Propagate only known schedule lower bounds.
    # A future exact close may force extra waiting, but cannot move later.
    b, d = blue, daa
    rejection = None
    if prior and blue < previous_blue + GAPS[stage]:
        rejection = 'missing stability or observing edge'
        b = _uint(previous_blue + GAPS[stage])
    if stage in ('G14','Final') and packet_deadline is not None and daa >= packet_deadline:
        rejection = 'packet deadline reached'
    for name in STAGES[STAGES.index(stage):]:
        if name != stage:
            b = _uint(b + GAPS[name])
            if name in exact:
                if b > exact[name]:
                    rejection = rejection or 'insufficient edges before '+name
                b = max(b,exact[name])
            d = max(d,lows.get(name,0))
        elif blue != exact.get(name,blue) or d < lows.get(name,0):
            rejection = rejection or 'wrong close or service not open'
        if d >= limits[name]:
            rejection = rejection or name+' exclusive deadline reached'
    observed_receipt = _uint(b+1)
    if stage != 'EXEC' and (tip_daa > last or release > last):
        status,reason = 'parent-exhausted','no future Final under this selected registration'
    elif rejection or d > last:
        status,reason = 'candidate-rejected',rejection or 'earliest possible Final exceeds signed limit'
    elif stage == 'Final':
        status,reason = 'final-clock-fits','candidate within time limits only'
    else:
        status,reason = 'pending','future selected clocks and receipts required'
    return Review(status,reason,opened,last,b,d,b-blue,observed_receipt)
