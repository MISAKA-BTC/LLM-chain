"""Screen isolated paid slots on a recorded selected path. Never authorize a launch."""

from struct import unpack

from tb1_common_recovery_request import earliest_publication
from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_review import successor_trace
from testnet12_tb1_isolated_rules import follow_bytes


def check_successor_floors(offsets, services, max_shift):
    """Fresh isolated trials only. A previous result strictly precedes edge zero.

    Each selected child increases Blue by at least one. Do not depend on the
    result arriving early, nor allow the scheduler to choose a shift in hindsight.
    This is a sufficient bound on Blue, independent of actual DAA and admission.
    """
    from testnet12_tb1_edge_booking import template
    from itertools import accumulate
    require(type(max_shift) is int and 0 <= max_shift <= 15 and len(offsets) == len(services) == 3,
            'wrong successor floor profile')
    for name, cuts, lane in zip(('EXEC', 'PANEL', 'ROLE'), offsets, services, strict=True):
        template(lane)
        edges = [*accumulate(lane['phase_edges'], initial=lane['start_edges']), lane['first_freeze']]
        require(len(cuts) == 6 and all(type(n) is int and n > 0 for n in cuts)
                and all(b > a for a,b in zip(cuts, cuts[1:])), 'invalid successor Blue offsets')
        for phase, (offset, edge) in enumerate(zip(cuts, edges, strict=True)):
            require(offset + max_shift <= 1 + edge,
                    f'{name} Blue floor depends on early predecessor result at boundary {phase}')


def check_paid_successor(offsets, services, max_shift):
    """Preflight only for fresh, unsplit, paid MSKPDW09 (legacy MSKPDV09) sessions.

    In the 316-DAA profile, unsplit ROLE release and certificate reserve
    38,673 + 32,493 compute together. Of 100,000 at most 28,834 remains
    for public VSS. Even two cheapest stages need 2 * 22,973. The native
    book still checks actual headroom and all retained obligations.
    """
    check_successor_floors(offsets, services, max_shift)
    # The accepting child is zero. Each phase occupies (previous, end].
    spans = sorted((lane['start_edges'], lane['start_edges'] + sum(lane['phase_edges']), name)
                   for name, lane in zip(('EXEC', 'PANEL', 'ROLE'), services, strict=True))
    for (_, end, left), (start, _, right) in zip(spans, spans[1:]):
        require(end <= start, f'{left}/{right} VSS overlap at successor edge {start+1}')


def timing(rows, rules, services, result_blue, service_from, shift, *, busy, cho_daa, clock, post):
    """rows[0] is the direct accepting child, with edge zero at that child."""
    lanes = successor_trace(rows, rows[0][0], rules, services, result_blue, service_from, shift, busy=busy)
    result = dict(signingAuthorized=False, launchAuthorized=False, lanes=lanes)
    if any(lane['status'] != 'timingOnly' for lane in lanes.values()):
        return dict(result, status='noFreeze')
    raw = follow_bytes(rules['follow_plan'])
    tag, limit, *words = unpack('<8s37Q', raw)
    require(tag == b'TB1FPL01' and service_from <= cho_daa <= rows[0][2], 'invalid handover')
    phase = cho_daa + rows[0][2] - 2 * service_from
    if phase > limit:
        return dict(result, status='lateHandover')
    width = clock['notice'] - post['notice_width_daa']
    require(width > 0 and post.get('deferred_award') is None, 'ordinary Final window required')

    def slot(index, after):
        lo, hi, length = words[index*12:index*12+3]
        require(0 < lo <= hi and length > 0, 'invalid slot')
        first = max(lo, hi-phase)
        return next((n for n in range(max(first, after), min(first+length, len(rows)-1))
                     if n not in busy), None)

    def publication(close, index):
        start, end = rules['daa_after_start'][index]
        return earliest_publication(rows, close, service_from+start, service_from+end, len(rows), occupied=busy)

    execution, panel = (lanes[k]['freezeEdge'] for k in ('EXEC', 'PANEL'))
    end = rows[execution][2] + width
    result.update(lastFinalDaa=end, phase=phase)
    if rows[panel][2] > end:
        return dict(result, status='lateFinal')
    ep, pp = publication(execution, 0), publication(panel, 1)
    if ep is None or pp is None:
        return dict(result, status='noPublication')
    original = slot(0, ep+2)
    if original is None or original+2 > panel:
        return dict(result, status='noOriginal')
    reply = slot(1, pp+2)
    if reply is None:
        return dict(result, status='noG14')
    final = slot(2, reply+2)
    if final is None or rows[final][2] > end:
        return dict(result, status='lateFinal')
    return dict(result, status='timingOnly', original=original, reply=reply, final=final,
                slackDaa=end-rows[final][2])


def first_paid_window(geometry, submitted_daa, openings, *, guard_daa):
    """Diagnostic only. Each window is (generation, start, latest EXEC close).

    Mirrors assignment_promotion_epoch for a known submission. No assumption
    that capital, actual service reservations or a worker are available.
    """
    origin, width, seasoning = (geometry[k] for k in
        ('allocationFromDaa', 'allocationEpochDaa', 'seasoningEpochs'))
    limit = 2**64 - 1
    def valid(x):
        return type(x) is int and 0 <= x <= limit
    require(all(valid(x) for x in (origin, width, seasoning, submitted_daa, guard_daa))
            and width > 0 and submitted_daa >= origin, 'invalid allocation calendar')
    epoch = (submitted_daa - origin) // width
    promotion = origin + (epoch + 1 + seasoning) * width
    ready = promotion + guard_daa
    require(valid(ready), 'unreachable preparation boundary')
    chosen = None
    previous = None
    for generation, start, close in openings:
        require(all(valid(x) for x in (generation, start, close)) and generation > 0 and start < close
                and (previous is None or (generation == previous[0]+1 and start > previous[1])),
                'invalid service window sequence')
        previous = generation, close
        if chosen is None and max(start, ready) < close:
            chosen = generation
    return dict(promotionDaa=promotion, prepareFromDaa=ready, firstPossibleGeneration=chosen,
                launchAuthorized=False, signingAuthorized=False)


def wall_projection(samples, *, prepare_daa, terminal_daa, setup_ms, drive_ms, saved_ms=0, recorded_prepare_daa=None):
    """Estimate wall time from one continuous drive, without projecting authority.

    Assume the observed selected DAA rate persists. Only savings from work
    already included before the first sample can be subtracted, once.
    """
    def count(n):
        return type(n) is int and n >= 0

    require(all(count(v) for v in (prepare_daa, terminal_daa, setup_ms, drive_ms, saved_ms))
            and 0 < prepare_daa < terminal_daa and 0 < setup_ms < drive_ms and len(samples) >= 2,
            'invalid forecast inputs')
    recorded = prepare_daa if recorded_prepare_daa is None else recorded_prepare_daa
    require(count(recorded) and recorded>0, 'invalid observed preparation target')
    first, last = samples[0], samples[-1]
    require(first['steps'] == 0 and first['fromTip'] == first['tip']
            and saved_ms <= first['elapsedMs'], 'missing preparation baseline')
    prev = None
    for row in samples:
        require(row['diagnosticOnly'] is True and row['qualification'] is False
                and row['prepareDaa'] == recorded
                and all(count(row[k]) for k in ('elapsedMs','daa','steps','deltaDaa','intervalMs')),
                'wrong timing evidence')
        if prev is not None:
            require(row['fromTip'] == prev['tip'] and row['tip'] != prev['tip']
                    and row['steps'] > 0 and row['intervalMs'] > 0
                    and row['elapsedMs'] == prev['elapsedMs'] + row['intervalMs']
                    and row['daa'] == prev['daa'] + row['deltaDaa'], 'discontinuous sample')
        prev = row
    elapsed = last['elapsedMs'] - first['elapsedMs']
    progress = last['daa'] - first['daa']

    def milestone(daa, limit):
        if last['daa'] >= daa:
            return dict(status='daaObserved', estimateMs=None)
        if progress == 0:
            return dict(status='noProgress', estimateMs=None)
        eta = last['elapsedMs'] - saved_ms + ((daa-last['daa'])*elapsed + progress-1)//progress
        return dict(status='budgetRisk' if eta >= limit else 'estimateOnly', estimateMs=eta)

    result = dict(prepare=milestone(prepare_daa,setup_ms), terminal=milestone(terminal_daa,drive_ms),
                lastDaa=last['daa'], savedMs=saved_ms, launchAuthorized=False, signingAuthorized=False,
                qualification=False)
    if recorded_prepare_daa is not None:
        result.update(recordedPrepareDaa=recorded, targetPrepareDaa=prepare_daa, targetTerminalDaa=terminal_daa,
                      observedElapsedMs=elapsed,observedAdvanceDaa=progress)
    return result
