"""A05. Compare eight current Claim and Court reads with a retained selected edge.

Caller authenticates the checkpoint and the signed fees independently. This
reader does not sign, authorize, or infer payment from a Final.
"""

from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_edge_model_gate import same
from testnet12_tb1_trial_progress import sample


def observe(peer, native, peers, index, claim):
    """Use the same selected ledger before and after both RPC calls."""
    from testnet12_reopen_claims import _view
    require(digest64(claim), 'invalid claim')
    before = sample(peer, native, peers, index)
    epoch, synced, point, stable = before
    require(stable and synced and uint(epoch) and epoch == 0, 'moved or imported')
    now = max(point['virtual'], point['daa'] + 1)
    detail = peer.call('getPalwClaimDetail', dict(claimHex=claim))
    court = peer.call('getPalwCourtState', dict(claimHex=claim, sessionHex=''))
    carrier = peer.call('getBlock', dict(hash=point['parent'], includeTransactions=True))['block']
    require(same(before, sample(peer, native, peers, index)), 'moved during claim read')
    missing = {}
    detail = _view(detail, 'palwClaimDetail', now, missing, 'detail')
    court = _view(court, 'palwCourtState', now, missing, 'court')
    require(not missing and carrier['header']['hash'] == point['parent'], 'missing claim, Court or parent')
    return dict(peer=peers[index], genesis=native['genesis'], epoch=epoch, point=point, detail=detail,
                court=court, transactions=carrier['transactions'])


def check(rows, peers, genesis, claim, step, body):
    """Exact accepted child, including fee-bearing parent transactions."""
    require(len(rows) == len(peers) == len(set(peers)) == 8 and [r['peer'] for r in rows] == peers
            and digest64(claim) and digest64(genesis), 'invalid fleet')
    first = rows[0]
    common = {k: v for k, v in first.items() if k != 'peer'}
    require(all(same(dict(common, peer=r['peer']), r) for r in rows)
            and first['genesis'] == genesis and same(first['epoch'], 0), 'different claim observations')
    p, d, c = first['point'], first['detail'], first['court']
    a = d['claim']
    require(step['stage'] in ('Original', 'Final') and digest64(step['child']) and digest64(step['included'])
            and p['sink'] == step['child'] == d['tipBlock'] and p['parent'] == step['included']
            and p['parents'] == [p['parent']] and p['blue'] == step['blue'] + 1 and uint(p['blue'])
            and uint(p['daa']) and uint(p['virtual']) and uint(d['tipDaa']) and uint(step['daa'])
            and p['daa'] == d['tipDaa'] == step['daa'] and p['virtual'] >= p['daa']
            and c.get('selectedBlock', p['sink']) == p['sink'], 'wrong selected edge')
    require(body['selected']['sink'] == p['parent'] == body['block']['header']['hash']
            and same(body['block']['transactions'], first['transactions']), 'different parent transactions')
    now = max(p['virtual'], p['daa'] + 1)
    require(d['kind'] == 'palwClaimDetail' and c['kind'] == 'palwCourtState'
            and c['claimHeld'] is True and a['claimId'] == claim == c['claimId']
            and a['phase'] == c['phase'] and uint(d['nowDaa']) and uint(c['nowDaa'])
            and d['nowDaa'] == c['nowDaa'] == now, 'different Claim and Court')
    for name in ('courtClocks', 'dispute', 'courtSessions', 'daSessions', 'accusationPending'):
        require(same(d[name], c[name]), 'different ' + name)
    clock = d['courtClocks']
    require(all(uint(clock[k]) for k in ('acceptedDaa', 'hardDeadlineDaa', 'reserveHardDeadlineDaa',
                                         'traceRetentionDaa')) and uint(a['acceptedDaa'])
            and a['acceptedDaa'] == clock['acceptedDaa'] <= p['daa']
            and clock['hardDeadlineDaa'] >= clock['acceptedDaa']
            and same(a['openCourts'], 0) and same(c['openCourts'], 0)
            and c['accusationPending'] is False and c['courtSessions'] == [] and c['daSessions'] == []
            and same(c['dispute'], dict(record=False, holds=False)), 'unresolved Court or unknown deadline')
    if step['stage'] == 'Original':
        require(a['phase'] != 'final' and a['acceptedDaa'] == p['daa']
                and a['acceptedBlock'] == p['parent'], 'wrong Original')
    else:
        require(a['phase'] == 'final' and uint(a['phaseDaa']) and a['phaseDaa'] == p['daa'], 'wrong Final')
    return dict(claim=claim, genesis=genesis, original=a['acceptedBlock'], clocks=clock,
                producer=a['executorBond'], model=a['classId'])


def compare(original, final):
    require(same(original, final), 'changed Original terms')
    return dict(original, matchingPeers=8, settlementVerified=False, publicReproduction=False)


def observe_winner(peer, native, peers, index, claim):
    """FOW1 has its own Court contract even when the legacy claim is absent."""
    require(digest64(claim), 'missing FOW1 claim')
    before = sample(peer, native, peers, index)
    court = peer.call('getPalwCourtState', dict(claimHex=claim, sessionHex=''))
    award = peer.call('getPalwFenceSchedule', dict(view='moe3-award', key=claim))
    require(same(before, sample(peer, native, peers, index)), 'moved during winner read')
    return [list(before), court, award]


def post_final_notice(root, anchor, bodies):
    """Read the non-deferred profile and the Final inclusion header from the verified session."""
    from mac_paid_devnet_genesis import RELEASE_PROFILE_SHA256
    from testnet12_tb1_post_final import decode, final_clocks, read, sha
    raw = read(root/'economics.json', private=True)
    native = read(root/'after.json', private=True)
    require(sha(raw) == RELEASE_PROFILE_SHA256 and sha(native) == anchor['inputs']['after.json'],
            'changed Court profile')
    cfg = decode(native)
    require(cfg['genesis'] == anchor['accepted']['genesis'] and cfg['deferredAwardProfile'] is False
            and cfg['shortCourtProfile'] is False, 'expected full non-deferred Court profile')
    duty = decode(raw)['palw_common_duty']
    return dict(**final_clocks(anchor['accepted'], bodies), noticeWidthDaa=duty['post_final']['notice_width_daa'],
                reservedDaa=duty['court_clock']['notice'])


def check_winner(capture, peers, proof, point, *, post=None):
    """Check one pinned pre-award cut against an authenticated selected prefix."""
    from testnet12_tb1_trial_progress import decode
    rows = capture['rows']
    require(len(rows) == len(peers) == len(set(peers)) == 8 and same(peers, capture['peers'])
            and all(same(row, rows[0]) for row in rows), 'different winner observations')
    mark, court, award = rows[0]
    claim = proof['claim']
    require(digest64(claim) and digest64(proof['genesis']) and capture['genesis'] == proof['genesis']
            and capture['claim'] == claim and same(mark, [0, True, point, True])
            and digest64(point['sink']) and uint(point['daa']) and uint(point['virtual'])
            and point['daa'] <= point['virtual'], 'different winner identity or cut')
    now = max(point['virtual'], point['daa']+1)
    for reply in (court, award):
        require(reply['available'] is True and reply['found'] is True and same(reply['nowDaa'], now),
                'missing or stale winner view')
    c, a = (decode(v['viewJson'].encode()) for v in (court, award))
    require(c['kind'] == 'palwCourtState' and a['kind'] == 'palwMoe3Award'
            and c['claimId'] == claim == a['claim'] and c['selectedBlock'] == point['sink'] == a['selectedBlock']
            and same(c['nowDaa'], now) and c['claimHeld'] is False and c['courtClocks'] is None
            and same(c['openCourts'], 0) and c['accusationPending'] is False and c['phase'] is None
            and same(c['dispute'], dict(record=False, holds=False))
            and c['courtSessions'] == [] and c['daSessions'] == [], 'wrong FOW1 cut or active dispute')
    contract = c['winnerCourtContract']
    applied, signed = contract['appliedClock'], contract['signedClock']
    original = proof['accepted']['Original']
    accepted = applied['acceptedDaa']
    require(same(contract['version'], 1) and contract['serviceReadError'] is None
            and digest64(contract['originalBlock']) and contract['originalBlock'] == original['parent']
            and digest64(contract['closeBlock']) and contract['closeBlock'] == proof['accepted']['EXEC']['parent']
            and uint(accepted) and uint(original['acceptingDaa']) and uint(contract['originalDeadlineExclusive'])
            and accepted <= original['acceptingDaa'] <= point['daa']
            and accepted < contract['originalDeadlineExclusive'], 'wrong winner contract')
    # RFC-0009: non-deferred PostFinal narrows only the notice deadline.
    edge = proof['accepted'].get('Final')
    at_final = edge is not None and edge['acceptingBlock'] == point['sink']
    require(at_final == (post is not None), 'missing or misplaced PostFinal terms')
    reserved = dict(applied)
    for clock in ('notice', 'hard', 'liability', 'material'):
        duration, end = signed[clock+'Daa'], applied[clock+'UntilInclusive']
        require(uint(duration) and uint(end) and uint(accepted + duration), 'invalid winner deadline')
        expected = accepted + duration
        if post is not None and clock == 'notice':
            final, width = post['finalDaa'], post['noticeWidthDaa']
            require(same(post['reservedDaa'], duration) and uint(final) and uint(width) and 0 < width < duration
                    and same(point['parent'], edge['parent']) and same(post['acceptingDaa'], point['daa'])
                    and same(edge['acceptingDaa'], point['daa']) and accepted <= final <= point['daa']
                    and final + width <= expected, 'unbound or excessive PostFinal notice')
            reserved['noticeUntilInclusive'] = expected
            expected = final + width
        require(end == expected, 'changed winner deadline')
    return dict(claim=claim, genesis=proof['genesis'], original=contract['originalBlock'],
                close=contract['closeBlock'], deadlineExclusive=contract['originalDeadlineExclusive'],
                appliedClock=applied, reservedClock=reserved, signedClock=signed, matchingPeers=8,
                receiptPresent=a['receipt'] is not None, settlementVerified=False)
