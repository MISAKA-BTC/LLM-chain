"""Observe RFC-0012 §3.5 in a fresh paid rehearsal. No grant or signing authority."""
from testnet12_mad2_handoff import same
from testnet12_mad2_producer import EXEC_PRICE, EXEC_MAX_PRICES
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
    require(uint(daa) and daa >= 12 and digest64(point['sink']) and b['tipBlock'] == point['sink']
            and b['kind'] == 'palwModelAllocation' and b['engine'] is True and b['truncated'] is False
            and same(e['index'], (daa-12)//720) and uint(e['accruedSompi'])
            and same(b['nowDaa'], max(daa+1, point['virtual']))
            and b.get('firstLeadPool') is None, 'stale or different isolated allocation')
    pool = b.get('firstExecPool')
    summary = dict(daa=daa, block=point['sink'], epoch=e['index'], accrued=e['accruedSompi'],
                   active=daa>=at, signingAuthorized=False)
    if daa < at:
        require(pool is None and model is None, 'early first EXEC activation')
        return summary
    require(isinstance(pool,dict) and same(pool['epoch'], e['index']) and pool['truncated'] is False
            and same(pool['count'],len(pool['models']))
            and all(uint(pool[k]) for k in ('standbySompi','ordinaryAccruedSompi','deductedSompi','refundedSompi'))
            and pool['standbySompi'] <= EXEC_PRICE
            and pool['ordinaryAccruedSompi'] + pool['deductedSompi'] == e['accruedSompi']
            and pool['refundedSompi'] + pool['deductedSompi'] <= EXEC_PRICE*EXEC_MAX_PRICES,
            'missing first EXEC pool or double accounting')
    summary.update(standby=pool['standbySompi'], deducted=pool['deductedSompi'], ordinary=pool['ordinaryAccruedSompi'])
    if model is None:
        require(pool['planned']==[] and pool['models']==[] and pool['refundedSompi']==0
                and pool['standbySompi']==pool['deductedSompi'], 'unexpected pre-listing transfer')
        return summary
    require(digest64(model) and not b['allocationRollPending'], 'unknown model or pending epoch change')
    matches = [r for r in pool['models'] if r['model']==model]
    if proposal is not None:
        anchor, deadline = proposal
        plans = [r for r in pool['planned'] if r['model']==model]
        require(not matches and len(plans)==1 and plans[0]['anchor']==anchor
                and same(plans[0]['deadlineExclusiveDaa'], deadline)
                and uint(plans[0]['fundedSompi']) and plans[0]['fundedSompi']<=EXEC_PRICE,
                'missing or different pending first EXEC proposal')
        return dict(summary, status='planned', funded=plans[0]['fundedSompi'], budgetReady=False)
    require(len(matches)==1 and not any(r['model']==model for r in pool['planned']),
            'missing or duplicated opening')
    row = matches[0]
    ready = row['status']=='reserved'
    require(row['status'] in ('funding','waitingForJointReady','reserved')
            and row['budgetReady'] is ready and row['requiresSignedQuoteAndServiceChecks'] is True
            and same(row['rewardSompi'],EXEC_PRICE) and uint(row['fundedSompi'])
            and (row['fundedSompi'] < EXEC_PRICE if row['status']=='funding' else row['fundedSompi']==EXEC_PRICE)
            and (uint(row['expiresExclusiveEpoch']) and e['index']<row['expiresExclusiveEpoch']<=e['index']+2
                 if ready else row['expiresExclusiveEpoch'] is None), 'invalid first EXEC grant')
    return dict(summary, status=row['status'], funded=row['fundedSompi'], budgetReady=ready)
