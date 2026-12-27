"""Exact paid cuts in the existing eight-peer pass. Never sends or edits a worker packet."""

import testnet12_tb1_trial_fleet as fleet
from testnet12_public_fence_preflight import require, digest64, uint

EXEC = frozenset(('TB1EXC01', 'FOW1MP01', 'TB1PAY01'))
PANEL = frozenset(('TB1PNC01',))
CLOSE = {'EXEC':'TB1EXC01', 'PANEL':'TB1PNC01', 'Original':'TB1ORG01', 'G14':'TB1RPL01', 'Final':'FOW1FN01'}
PAID = fleet.PAID_TAGS
AWARD = ['MOE3PAY1', 'MOE2REF2', 'TB1QFW01']


def cut_at(before, rounds):
    """Only a reviewed assignment may hold an edge. Other edges keep the original driver."""
    due = []
    for purpose in ('EXEC', 'PANEL', 'ROLE'):
        plan = rounds[purpose]
        close = plan['vssAndFreezeBlue'][5]
        require(uint(close) and uint(plan['releaseFromDaa']) and uint(plan['deadlineExclusiveDaa'])
                and plan['releaseFromDaa'] < plan['deadlineExclusiveDaa'], 'invalid signed close')
        if before['blue'] + 1 == close:
            require(before['virtual'] < plan['releaseFromDaa'], 'candidate crosses release boundary')
            due.append(purpose)
    require(len(due) <= 1, 'competing exact closes')
    return due[0] if due and due[0] != 'ROLE' else None


def initial_job_reference(raw, claim, exec_block):
    """The initial isolated Job has slot zero and a single reservation across all stages."""
    require((raw[:8] == b'MOE2REF2' and len(raw) > 240 or raw[:8] == b'MOE2REF1' and len(raw) == 240)
            and raw[8:72].hex() == claim and raw[104:168].hex() == exec_block
            and raw[168:176] == bytes(8) and digest64(raw[176:240].hex()),
            'claim, EXEC, initial slot or reservation mismatch')
    return raw[8:240]


def packet_rows(stage, purpose, point, genesis, exec_close, job_ref, *, producer=None):
    """Recompute IDs and witnesses from the existing CLI SignedStage in memory."""
    required = {'genesis', 'pinned_block', 'source_parent', 'transactions'}
    terms = {'G14':'g14_approval', 'Final':'public_final'}.get(purpose)
    if terms:
        required.add(terms)
    require(required <= stage.keys() <= required | {'common_panel_close', 'expected_producer_peer'}
            and stage['genesis'] == genesis and stage['pinned_block'] == point['sink']
            and stage['source_parent'] == point['parent'] and point['sink'] != point['parent'],
            'wrong paid worker generation, parent or stage')
    if purpose == 'Award':
        require(producer and stage.get('expected_producer_peer') == producer
                and set(stage) == required | {'expected_producer_peer'}
                and point['algo'] in (6, 9) and point['transactions'] == 1,
                'wrong producer, source or award metadata')
    if purpose == 'PANEL':
        require(digest64(exec_close) and stage.get('common_panel_close') == exec_close,
                'PANEL is not bound to the accepted EXEC')
    else:
        require(stage.get('common_panel_close') is None, 'foreign paid purpose')
    rows = {}
    tags = []
    spent = set()
    for tx in stage['transactions']:
        txid = fleet.carrier.transaction_hash(tx, identifier=True)
        witness = fleet.carrier.transaction_hash(tx)
        verbose = tx.get('verboseData') or dict(transactionId=txid, hash=witness)
        row = fleet._transaction(dict(tx, verboseData=verbose), tags=PAID)
        require(txid not in rows and len(row['inputs']) == 1 and spent.isdisjoint(row['inputs']),
                'duplicate paid transaction or fee input')
        spent.update(row['inputs'])
        rows[txid] = row
        tags.append(row['tag'])
    first = AWARD[0] if purpose == 'Award' else CLOSE[purpose]
    require(tags and tags[0] == first and tags.count(tags[0]) == 1
            and all(k.split(':')[0] not in rows for k in spent), 'incomplete or dependent worker close')
    ref = None
    if purpose == 'Award':
        require(tags == AWARD and stage['transactions'][0]['payload'] == b'MOE3PAY1'.hex(),
                'unexpected award carrier group')
        raw = fleet.carrier.raw(stage['transactions'][1]['payload'])
        ref = raw[8:240]
        require(len(raw) > 240 and len(ref) == 232 and ref == job_ref and raw[104:168].hex() == exec_close,
                'award differs from accepted Original')
    elif purpose == 'EXEC':
        require(set(tags) <= EXEC and 'FOW1MP01' in tags, 'incomplete worker EXEC')
    elif purpose == 'PANEL':
        require(tags == ['TB1PNC01'], 'unexpected PANEL group')
    else:
        if purpose == 'Original':
            require(tags[:3] == ['TB1ORG01','MOE2REF2','FOW1PR01'] and tags[3:] in ([],['G14SUP02']),
                    'unexpected Original group')
        else:
            base = [CLOSE[purpose],'MOE2REF1']
            require((tags in (base,base+['G14LOT01'])) if purpose == 'G14' else tags == base+['TB1QFW01'],
                    'unexpected reviewed G14 or Final group')
        raw = fleet.carrier.raw(stage['transactions'][1]['payload'])
        require((len(raw)>240 if purpose=='Original' else len(raw)==240) and raw[104:168].hex()==exec_close,
                'foreign paid job reference')
        require(digest64(raw[8:72].hex()) and digest64(raw[176:240].hex()), 'missing paid claim or reservation')
        ref = raw[8:240]
        if terms:
            t = stage[terms]
            require(set(t) == {'claim','marker','deadlineExclusive'} and ref == job_ref and t['claim'] == raw[8:72].hex() and digest64(t['marker'])
                    and uint(t['deadlineExclusive']) and point['virtual'] < t['deadlineExclusive'],
                    'changed claim or expired paid stage')
    return rows, ref


class PaidCuts:
    """One independent Job per armed assignment. Callers retain normal worker, funds and deadline guards."""
    def __init__(self, fleet8, generation, *, stage_at, review, attach=False):
        require(uint(generation) and generation > 0 and fleet8.after['deferredAwardProfile'] is False
                and fleet8.after['shortCourtProfile'] is False and len(fleet8.peers) == 8,
                'expected non-deferred eight-node trial')
        self.f, self.generation, self.assignment = fleet8, generation, None
        self.live, self.done = {}, set()
        self.job_ref = None
        require(not attach, 'paired dispatcher required')
        self.stage_at, self.review = stage_at, review
        self.rows, self.edges = {}, {}
        self.exec_close = None
        self.attempted = set()
        # The five signed service cuts retain their original clock history.
        # Track economic award edges independently of that history.
        self.award_edges = {}
        self.award_block = None


    @property
    def complete(self):
        return self.done == CLOSE.keys()

    def accepted(self, receipt, child):
        entry = self.edges.get(receipt['includedBlock']) or self.award_edges.get(receipt['includedBlock'])
        if not entry:
            return
        purpose, members, block, ref = entry
        require(child['parent'] == block['sink'] and child['blue'] > block['blue'] and child['daa'] >= block['daa']
                and receipt['matchingSyncedPeers'] == 8 and receipt['resendAuthorized'] is False,
                'unconfirmed paid child')
        actual = {r['transactionId']: r for r in receipt['transactions']}
        require(len(actual) == len(receipt['transactions']) and members.keys() <= set(receipt['included'])
                and all(k in actual and actual[k]['state'] == 'Accepted' and actual[k]['signedHash'] == v['signedHash']
                        and actual[k]['receipt']['acceptingBlock'] == child['sink']
                        and actual[k]['receipt']['sources'] == [block['sink']] for k,v in members.items()),
                'paid group acceptance pending')
        if purpose=='Award':
            require(self.complete and self.award_block is None, 'repeated award or missing Final')
            self.award_block=block['sink']
        else:
            self.done.add(purpose)
        if purpose == 'Original':
            self.job_ref = ref
        if purpose == 'EXEC':
            self.exec_close = block['sink']
