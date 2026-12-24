"""Screen isolated paid slots on a recorded selected path. Never authorize a launch."""

from struct import unpack

from tb1_common_recovery_request import earliest_publication
from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_review import successor_trace
from testnet12_tb1_isolated_rules import follow_bytes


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
