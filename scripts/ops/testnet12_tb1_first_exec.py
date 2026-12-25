"""Observe RFC-0012 §3.5 in a fresh paid rehearsal. No grant or signing authority."""
from testnet12_mad2_handoff import same
from testnet12_mad2_producer import EXEC_PRICE, _check_exec_pool
from testnet12_public_fence_preflight import require, uint, digest64
from testnet12_tb1_isolated_rules import generation_bytes
from hashlib import sha256


def active_at(native):
    generation = native.get('tb1Generation', {})
    if 'firstExecV4Daa' not in generation:
        return None
    require(native['network'] == 'devnet-1' and native['build']['privateIntegrationClock'] is True
            and native['build']['privateIntegrationConfig'] is True and native['shortCourtProfile'] is False
            and native['genesis'] == generation['rules']['genesis']
            and sha256(generation_bytes(generation)).hexdigest() == generation['inputSha256'],
            'different isolated EXEC generation or source')
    return generation['firstExecV4Daa']


def observe_proposal(native, point, replies, *, model, anchor, deadline):
    """A pending first proposal must exist before the isolated parent signs YES."""
    require(digest64(model) and digest64(anchor) and uint(deadline)
            and deadline > max(point['daa']+1, point['virtual']), 'expired or invalid proposal')
    return _observe(native, point, replies, model=model, proposal=(anchor,deadline))


def observe(native, point, replies, *, model=None):
    return _observe(native, point, replies, model=model, proposal=None)


def _observe(native, point, replies, *, model, proposal):
    """Use selected DAA, never next-template DAA. Caller brackets the same selected parent."""
    at = active_at(native)
    require(at is not None and len(replies) == (4 if model is None else 8)
            and all(same(r, replies[0]) for r in replies), 'private allocation observers differ')
    b = replies[0]
    e, daa = b['epoch'], point['daa']
    require(uint(at) and at >= 12 and uint(daa) and daa >= 12 and uint(point['virtual']) and point['virtual'] >= daa and digest64(point['sink']) and b['tipBlock'] == point['sink']
            and b['kind'] == 'palwModelAllocation' and b['engine'] is True and b['truncated'] is False
            and same(e['index'], (daa-12)//720) and uint(e['accruedSompi'])
            and same(b['nowDaa'], max(daa+1, point['virtual']))
            and b.get('firstLeadPool') is None and type(b['allocationRollPending']) is bool
            and b['allocationRollPending'] == ((b['nowDaa']-12)//720 != e['index'])
            and isinstance(b['models'],list) and same(b['modelCount'],len(b['models']))
            and all(digest64(r['model']) for r in b['models'])
            and len({r['model'] for r in b['models']}) == len(b['models']), 'stale or different isolated allocation')
    pool = b.get('firstExecPool')
    summary = dict(daa=daa, block=point['sink'], epoch=e['index'], accrued=e['accruedSompi'],
                   active=daa>=at, signingAuthorized=False)
    first_epoch = (at-12)//720
    _, grants, plans = _check_exec_pool(b, first_epoch=first_epoch)
    if daa < at:
        require(pool is None and model is None, 'early first EXEC activation')
        return summary
    require(isinstance(pool,dict), 'missing first EXEC pool')
    # No earlier epoch can contribute carry-in at activation. Already
    # consumed or expired funds need not be visible as a live reservation.
    if e['index'] == first_epoch:
        held = sum(g['fundedSompi'] or 0 for g in grants.values())
        planned = sum(p['fundedSompi'] for p in plans.values())
        require(held + planned + pool['standbySompi'] <= pool['deductedSompi'],
                'first EXEC commitments exceed activation epoch deduction')
    summary.update(standby=pool['standbySompi'], deducted=pool['deductedSompi'], ordinary=pool['ordinaryAccruedSompi'])
    if model is None:
        require(pool['planned']==[] and pool['models']==[] and pool['refundedSompi']==0
                and pool['standbySompi']==pool['deductedSompi'], 'unexpected pre-listing transfer')
        return summary
    require(digest64(model) and not b['allocationRollPending'], 'unknown model or pending epoch change')
    if proposal is not None:
        anchor, deadline = proposal
        plan = plans.get(model)
        require(plan is not None and plan['anchor']==anchor and same(plan['deadlineExclusiveDaa'],deadline),
                'missing or different pending first EXEC proposal')
        return dict(summary, status='planned', funded=plan['fundedSompi'], budgetReady=False)
    row = grants.get(model)
    require(row is not None and row['status'] in ('funding','waitingForJointReady','reserved')
            and row['budgetReady'] is (row['status']=='reserved'), 'invalid first EXEC grant')
    ready = row['budgetReady']
    return dict(summary, status=row['status'], funded=row['fundedSompi'], budgetReady=ready)
