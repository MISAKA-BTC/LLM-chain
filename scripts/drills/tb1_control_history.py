"""Read-only W11 records on the selected path. Neither a grant nor a clock source."""
from hashlib import sha256
import json

from devnet_verification import unique
from paid_direct_genesis import CONTROL_END, CARRIAGE, EDGE_VERSIONS, PAID_VERSIONS, carriage_id, WIRE_SIZE, carriage_wire, direct_wire
from protected_claim_observation import hash64, require, unsigned

VIEW = 'tb1-control-acceptance-v1'
CONTROL = 11
NON_POSITION = (7, 10)
# pow_layer0::is_palw_attempt_algo_id. Current W12 recovery cannot meet
# the debit clock. Observing a real attempt never books a future one.
ATTEMPT = (6, 9)
CYCLE = ('vss', 'jointReady', 'execFreeze', 'execStable', 'execShares', 'execCertificate',
         'panelStable', 'panelShares', 'panelCertificate')
FOLLOW = ('minerFacts','g14','minimalSecond','supply','final')
PAID = ('job','claim') + FOLLOW
INITIAL = ('registration', 'start', 'lease')
NEXT = ('handover', 'nextLease', 'recovery')


SIGNATURE_BYTES = 4627
PROOF_BYTES = 8 + 3*(1+8+SIGNATURE_BYTES) + SIGNATURE_BYTES
# CycleLeaseV1::PAYLOAD_BYTES includes four owner and four worker signatures.
LEASE_PAYLOAD = 8 + 2 + 10*64 + (7+6+6)*8 + 8*SIGNATURE_BYTES
EMBEDDED = {'operator':2,'minerFacts':1,'g14':1,'minimalSecond':1,'job':3,'claim':6,'registration':7,'lease':8,'nextLease':8,'vss':1,'jointReady':1,
            'execShares':1,'panelShares':1,'execStable':3,'panelStable':3}


def members(purpose):
    return {'claim':4, 'execFreeze':2, 'supply':2, 'final':3}.get(purpose,1)


def minimum_signatures(purpose, count):
    # Producer, three time votes, at least one paid input per transaction.
    return 4 + count + EMBEDDED.get(purpose,0)


def check_charge(purpose, count, charge):
    """Common lower bounds for the journal and eight-node selected replay."""
    payload = LEASE_PAYLOAD if purpose in ('lease','nextLease') else 0
    require(unsigned(charge['feeSompi']) >= count and unsigned(charge['computeMass']) > 0
            and unsigned(charge['transientMass']) > 0 and unsigned(charge['storageMass']) >= 0
            and unsigned(charge['io']) > unsigned(charge['transport']) > PROOF_BYTES + payload
            and unsigned(charge['retained']) == PROOF_BYTES
            and unsigned(charge['signatures']) == unsigned(charge['verification'])
            >= minimum_signatures(purpose,count), 'unfunded control receipt')


def contract(wire, pin, profile, activation, seats):
    """Only the pinned wire can request the additional W11 history."""
    require(direct_wire(wire) and sha256(wire).hexdigest() == pin, 'different direct Genesis input')
    if len(wire) == WIRE_SIZE:
        return None
    suffix = wire[WIRE_SIZE:CONTROL_END]
    v, origin, step, limit, *values = CARRIAGE.unpack(suffix)
    order, (faults, quorum, skew, signing, propagation, verification) = values[:4], values[4:]
    rule = dict(version=v, originMs=origin, intervalMs=step, slotLimit=limit, order=order,
                faults=faults, quorum=quorum, skewMs=skew, signatureMs=signing,
                propagationMs=propagation, verificationMs=verification)
    require(carriage_wire(rule) == suffix and len(seats) == len(set(map(hash64, seats))) == 4,
            'invalid control Genesis calendar or first operators')
    return dict(rule, rulesId=carriage_id(suffix),
                profile=hash64(profile), activationDaa=unsigned(activation), operators=seats)


def path(peer, start, tip, guard):
    """Follow all RPC pages up to the pinned tip. The supervisor owns the time bound."""
    blocks = [hash64(start)]
    seen = {start}
    hash64(tip)
    while blocks[-1] != tip:
        guard()
        reply = peer.call('getVirtualChainFromBlock', dict(startHash=blocks[-1], includeAcceptedTransactionIds=False))
        added = reply['addedChainBlockHashes']
        require(reply['removedChainBlockHashes'] == [] and type(added) is list and added,
                'missing page or reorg in selected path')
        for block in added:
            require(hash64(block) not in seen, 'duplicate selected block')
            seen.add(block)
            blocks.append(block)
            if block == tip:
                break
    return blocks


def read_receipt(peer, pin, tip, child):
    reply = peer.call('getPalwFenceSchedule', dict(view=VIEW, key=tip+'/'+child))
    require(reply['available'] is True and reply['found'] is True, 'missing selected control receipt')
    raw = reply['viewJson']
    require(type(raw) is str and len(raw.encode()) <= 512*1024, 'oversized control receipt')
    doc = json.loads(raw, object_pairs_hook=unique)
    require(doc['kind'] == VIEW and unsigned(doc['version']) == 1 and doc['readOnly'] is True
            and doc['found'] is True and doc['selectedBlock'] == tip and doc['genesis'] == pin['genesis']
            and doc['importEpoch'] == str(unsigned(pin['importEpoch'])) and doc['accepting'] == child,
            'different control receipt scope')
    return doc['state']


def _header(peer, block, parent, rule, *, original=None):
    record = peer.call('getBlock', dict(hash=block, includeTransactions=False))['block']
    h, v = record['header'], record['verboseData']
    algo = unsigned(h['powAlgoId'], 8)
    require(h['hash'] == v['hash'] == block and v['isChainBlock'] is True and v['isHeaderOnly'] is False
            and v['selectedParentHash'] == parent and algo not in NON_POSITION, 'missing selected position')
    row = dict(algo=algo, daa=unsigned(h['daaScore']), blue=unsigned(h['blueScore']),
               stamp=unsigned(h['timestamp']))
    if unsigned(h['version'], 16) == 3:
        gc2 = h['gc2Extension']
        require(gc2['contractId'] == rule['profile'] and gc2['securityParent'] == parent,
                'different GC2 SecurityParent or profile')
        row['gc2'] = True
    else:
        require('gc2Extension' not in h and algo != CONTROL, 'control without GC2')
    if original is not None:
        ids = v['transactionIds']
        require((algo in ATTEMPT or (rule.get('version') in PAID_VERSIONS and algo==CONTROL and len(ids)==5))
                and row.get('gc2') is True and type(ids) is list and len(ids)>=2
                and ids[0]!=original and ids[1:].count(hash64(original))==1,
                'missing ordinary W12 Original transaction')
    if algo == CONTROL:
        ids = v['transactionIds']
        require(type(ids) is list and (len(ids) in (2, 3) or rule['version'] in PAID_VERSIONS and len(ids) in (4,5))
                and len(set(map(hash64, ids))) == len(ids),
                'missing or duplicated paid control transactions')
        row.update(root=hash64(h['palwStateRoot']), transactions=ids[1:])
    return row


class Reader:
    """One reader per peer. Reuse only immutable links still in the same selected prefix."""
    def __init__(self, pin, rule):
        self.pin, self.rule = pin.copy(), rule
        self.blocks = []
        self.headers = []
        self.receipts = {}

    def collect(self, peer, pin, tip, blocks, guard, *, activations=(), originals=None):
        require(pin == self.pin and blocks[0] == pin['genesis'] and blocks[-1] == tip,
                'different control reader or import epoch')
        # A changed child invalidates its parent's receipt too. Keep only
        # the common prefix. A header alone never proves acceptance.
        shared = 0
        for old, new in zip(self.blocks, blocks):
            if old != new:
                break
            shared += 1
        self.receipts = {i:s for i,s in self.receipts.items() if i+1 < shared}
        self.blocks = blocks.copy()
        del self.headers[max(0, shared-1):]
        for i in range(len(self.headers)+1, len(blocks)):
            guard()
            self.headers.append(_header(peer, blocks[i], blocks[i-1], self.rule))
        for i, row in enumerate(self.headers[:-1], 1):
            if row['algo'] == CONTROL and i not in self.receipts:
                guard()
                self.receipts[i] = read_receipt(peer, pin, tip, blocks[i+1])
        # Ordinary blocks may activate a duty too. Retain their actual
        # header timestamps without treating them as control receipts.
        stamps = {b:h['stamp'] for b,h in zip(blocks[1:],self.headers,strict=True) if b in activations}
        require(set(stamps)==set(activations), 'missing selected activation header')
        result = dict(prefix=blocks, algorithms=[h['algo'] for h in self.headers], activationStamps=stamps,
                    controls=[dict(edge=i, header=self.headers[i-1], child=self.headers[i],
                                   state=self.receipts[i]) for i in sorted(self.receipts)])
        if originals is not None:
            result['originals'] = {}
            for block, tx in originals.items():
                guard()
                i = blocks.index(block)
                require(0<i<len(blocks)-1 and _header(peer,block,blocks[i-1],self.rule,original=tx)==self.headers[i-1],
                        'changed W12 Original carrier')
                result['originals'][block] = tx
        return result


def slot(rule, state, previous, *, initial):
    k, first, end = (unsigned(state[key]) for key in ('slot','firstSlot','endSlot'))
    start = rule['originMs'] + k*rule['intervalMs']
    close = start + rule['intervalMs']
    mask = unsigned(state['activeMask'], 4)
    who = unsigned(state['seat'], 2)
    stamp = unsigned(state['stampMs'])
    skew = rule['skewMs']
    processing = 2*rule['signatureMs'] + 3*rule['propagationMs'] + 2*rule['verificationMs']
    require(previous < k and first <= k < end <= rule['slotLimit']
            and mask.bit_count() >= rule['quorum'] and mask & (1 << who)
            and who == rule['order'][(k-first) % 4] and hash64(state['operator'])
            and (not initial or state['operator'] == rule['operators'][who])
            and start+skew <= stamp < close-skew-processing
            and stamp < unsigned(state['deadlineMs']) < (1<<64)-1, 'ineligible control slot or signer')
    votes = state['timeVotes']
    require(type(votes) is list and len(votes) == rule['quorum']
            and [v['seat'] for v in votes] == sorted({unsigned(v['seat'], 2) for v in votes}),
            'missing or unordered control quorum')
    for vote in votes:
        t = unsigned(vote['timeMs'])
        require(mask & (1 << vote['seat']) and start <= t < close and t < state['deadlineMs']
                and stamp-skew <= t <= stamp+skew+rule['propagationMs'], 'vote outside original slot')
    return k


class Consumption:
    """Each receipt, physical slot, logical action, fee invoice and TX is unique.

    The native grant can cover many actions. Reusing the grant reference
    under its original term does not spend any of those actions twice.
    """
    def __init__(self):
        self.originals, self.fees, self.receipts, self.txs = set(), set(), set(), set()
        self.owners = {}

    def add(self, state, owner):
        original, fee, receipt, reservation = (hash64(state[k]) for k in
                                              ('original','fees','validationReceipt','reservation'))
        packet = state['transactions']
        require(type(packet) is list and packet and len(set(map(hash64, packet))) == len(packet)
                and self.txs.isdisjoint(packet) and original not in self.originals
                and fee not in self.fees and receipt not in self.receipts and hash64(state['authority'])
                and self.owners.get(reservation, owner) == owner, 'missing, empty or reused native original')
        self.owners[reservation] = owner
        self.originals.add(original)
        self.fees.add(fee)
        self.receipts.add(receipt)
        self.txs.update(packet)


def _after_activation(rule, stamp):
    # carriage_block::duty::range starts rotation after the selected
    # activation slot. A pre-origin activation leaves slot zero intact.
    require(unsigned(stamp)>0, 'missing activation timestamp')
    if stamp < rule['originMs']:
        return 0
    first = 1 + (stamp-rule['originMs'])//rule['intervalMs']
    require(first < rule['slotLimit'], 'no eligible slot after activation')
    return first


def check_control_calendar(version, rows, cycles):
    """Rebuild the absolute mask from selected receipts, never from local time."""
    if version != 6:
        require(all('controlCalendar' not in row['state'] for row in rows),
                'reserved control mixed into a fixed calendar')
        return
    jobs = {}
    for cycle in cycles:
        for offer in cycle['offers']:
            block = hash64(offer['accepted']['block'])
            require(block not in jobs, 'conflicting calendar owner')
            jobs[block] = (hash64(offer['id']), unsigned(int(cycle['sequence']))*600,
                           unsigned(int(cycle['cycleStartMs'])),
                           tuple(hash64(r['round']) for r in cycle['ready']['rounds']))
    owners = {}
    origin = None
    last = -1
    last_stamp = 0
    previous = None
    for row in rows:
        s = row['state']
        calendar = s.get('controlCalendar')
        require(type(calendar) is dict and set(calendar)=={'originMs','elapsedMs','turn','owner','nextTimestampMs','added','acceptingRound'},
                'missing selected control calendar')
        if origin is None:
            origin = unsigned(calendar['originMs'])
        elapsed = unsigned(calendar['elapsedMs'])
        now = unsigned(origin+elapsed)
        stamp = unsigned(s['stampMs'])
        require(origin==unsigned(calendar['originMs']) and now>=last_stamp, 'different schedule clock')
        base = elapsed//8000*8
        mid = base+4
        turn = mid if mid in owners and elapsed>=mid*1000 else base
        after = mid if turn==base and mid in owners else base+8
        floor = unsigned(origin+(after+1)*1000)
        require(last<turn==unsigned(calendar['turn']) and floor==unsigned(calendar['nextTimestampMs'])
                and stamp>=floor and stamp>now, 'reused or premature control turn')
        if turn in owners:
            owner, rounds, purpose = owners[turn]
            require(hash64(calendar['owner'])==owner, 'different owner')
            if calendar['acceptingRound'] is not None:
                require(previous and previous['carrier']==s['parent'] and previous['accepting']==s['carrier']
                        and previous['round']==hash64(calendar['acceptingRound'])==rounds[purpose]
                        and previous['purpose'] in (('execFreeze','execStable','execShares','execCertificate'),
                                                    ('panelStable','panelShares','panelCertificate'))[purpose],
                        'missing actual predecessor of reserved child')
            else:
                require(hash64(s['round'])==rounds[purpose] and
                        s['purpose'] in (('execFreeze','execStable','execShares','execCertificate'),
                                         ('panelStable','panelShares','panelCertificate'))[purpose],
                        'control used by a different obligation')
        else:
            require(calendar['owner'] is None and calendar['acceptingRound'] is None, 'unexpected control owner')
        added = calendar['added']
        if s['purpose']=='job':
            require(s['carrier'] in jobs and type(added) is dict, 'missing native Job reservation')
            offer, start, start_ms, rounds = jobs[s['carrier']]
            slots = added['slots']
            require(hash64(added['offer'])==offer and unsigned(added['cycleStartSlot'])==start
                    and start>=600 and start_ms==origin+start*1000 and len(rounds)==2
                    and type(slots) is list and 0<len(slots)<=12
                    and slots==sorted(set(map(unsigned,slots))), 'different Job reservation')
            for slot in slots:
                delta = slot-start
                require(slot%8==4 and (-30<=delta<=30 or 240<=delta<=270)
                        and slot not in owners and origin+(slot-4)*1000>stamp,
                        'overlapping or retroactive Job reservation')
                owners[slot] = (offer,rounds,int(delta>=240))
        else:
            require(added is None,'unexpected control reservation')
        last, last_stamp, previous = turn, stamp, s


def verify(scope, body, head, finals, grant):
    rule = scope.get('carriage')
    require(('carriage' in body) == ('carriage' in scope), 'missing or unexpected control history')
    if rule is None:
        require('carriage' not in scope, 'invalid control history scope')
        return
    trace = body['carriage']
    path = trace['prefix']
    algorithms = trace['algorithms']
    require(type(path) is list and path and type(algorithms) is list
            and path[0] == scope['genesis'] and path[-len(body['blocks']):] == body['blocks']
            and len(set(map(hash64, path))) == len(path) == len(algorithms)+1
            and all(unsigned(a,8) not in NON_POSITION for a in algorithms), 'different W11 selected prefix')
    expected = [i for i,a in enumerate(algorithms[:-1],1) if a == CONTROL]
    require([unsigned(r['edge']) for r in trace['controls']] == expected, 'missing or reordered control receipt')
    check_control_calendar(rule['version'],trace['controls'],body['cycles'])
    paid = rule['version'] in PAID_VERSIONS
    allowed = ATTEMPT + ((CONTROL,) if paid else ())
    if rule['version'] in EDGE_VERSIONS:
        originals = {f['originalPayment']['source']['block']:f['originalPayment']['transaction'] for f in finals}
        require(len(originals)==len(finals) and trace.get('originals')==originals
                and all(algorithms[path.index(block)-1] in allowed for block in originals),
                'different W12 Original debit carrier')
    ordinary = {f[k] for f in finals for k in ('jobBlock','finalBlock')}
    paid_anchors = {}
    paid_subjects = {}
    if paid:
        for c in body['cycles']:
            for offer in c['offers']:
                block = hash64(offer['accepted']['block'])
                require(block not in paid_anchors, 'duplicate Job block')
                paid_anchors[block] = ('job',hash64(c['ready']['rounds'][0]['round']))
        for f in finals:
            block = f['originalPayment']['source']['block']
            require(block not in paid_anchors and paid_anchors.get(f['jobBlock'])==('job',f['execRound']),
                    'unbound paid cycle or overlapping Original')
            paid_anchors[block] = ('claim',f['execRound'])
            subject = hash64(f['claim'])
            require(subject not in paid_subjects, 'duplicated paid claim')
            paid_subjects[subject] = f
            require(f['finalBlock'] not in paid_anchors,'overlapping Final')
            paid_anchors[f['finalBlock']] = ('final',f['panelRound'])
    cycle_actions = CYCLE + (PAID if paid else ())
    anchors = {}
    rounds = {}
    for f in finals:
        claim = body['claims'][f['claim']]
        ordinary.update((claim['original']['block'],claim['dualApproval']['accepted']['block']))
        for prefix in ('exec','panel'):
            ref = f[prefix+'Round']
            rounds[ref] = prefix
            anchors[f[prefix+'Release']] = (prefix+'Certificate',ref)
        anchors[claim['original']['executionAnchor']] = ('execFreeze',f['execRound'])
    require(len(anchors) == 3*len(finals) and set(anchors).isdisjoint(ordinary),
            'overlapping freeze, publication or ordinary paid position')
    reverse = {pair:block for block,pair in anchors.items()}
    spent = Consumption()
    start_edge = path.index(head['parent'])
    lease = body['cycles'][0]['lease']
    lease_block = lease['acceptedBlock']
    require(all(c['lease']==lease for c in body['cycles'])
            and lease_block in path[start_edge+1:-1], 'inconsistent first resident activation')
    coverage = lease['coverageUntilMs']
    require(type(coverage) is str and 0<len(coverage)<=20 and coverage.isascii() and coverage.isdecimal()
            and str(unsigned(int(coverage))) == coverage, 'invalid native coverage')
    until = min(int(coverage)-rule['originMs'],rule['slotLimit']*rule['intervalMs'])
    stamps = trace['activationStamps']
    require(set(stamps)=={head['parent'],lease_block}, 'different selected activation blocks')
    lease_edge = path.index(lease_block)
    last = -1
    observed_roles = set()
    initial_actions = INITIAL + (('operator',) if paid else ())
    operators = 0
    for row in trace['controls']:
        i, h, child, s = row['edge'], row['header'], row['child'], row['state']
        purpose = s['purpose']
        if purpose == 'operator':
            operators += 1
            require(paid and operators <= 3 and i < start_edge, 'late or excess initial enrollment')
        if purpose in FOLLOW:
            subject = hash64(s['nativeClaim'])
            require(paid and subject in paid_subjects, 'unbound paid follow-up Claim')
            f = paid_subjects[subject]
            claim = body['claims'][subject]
            dual = claim['dualApproval']
            start, panel, reviewed, end = map(path.index, (claim['original']['block'], f['panelRelease'],
                    dual['accepted']['block'], f['finalBlock']))
            require(start < panel < reviewed < end and s['round'] == f['panelRound'],
                    'wrong paid follow-up round or order')
            if purpose in ('g14','minimalSecond'):
                role = (subject,purpose)
                require(panel < i <= reviewed and role not in observed_roles
                        and hash64(s['replayApproval']) == dual['approvalIds'][int(purpose=='minimalSecond')],
                        'wrong or duplicated selected replay approval')
                observed_roles.add(role)
            else:
                require(s.get('replayApproval') is None and
                        ((purpose=='minerFacts' and start < i < panel) or
                         (purpose=='supply' and reviewed < i < end) or
                         (purpose=='final' and i==end)), 'wrong paid native stage')
            if purpose != 'final':
                require(path[i] not in paid_anchors, 'overlapping paid carrier')
                paid_anchors[path[i]] = (purpose,f['panelRound'])
        require(h['algo'] == CONTROL and child['algo'] == algorithms[i] and h['gc2'] is child['gc2'] is True
                and s['rulesId'] == rule['rulesId'] and s['carrier'] == path[i] and (path[i] not in ordinary or path[i] in paid_anchors)
                and s['accepting'] == path[i+1] and s['parent'] == path[i-1]
                and hash64(s['parentStateRoot']) == h['root'] and s['stampMs'] == h['stamp']
                and s['transactions'] == h['transactions']
                and rule['activationDaa'] <= unsigned(s['daa']) == h['daa'] <= unsigned(s['acceptingDaa'])
                == child['daa'] < unsigned(s['deadlineDaa']) < (1<<64)-1
                and unsigned(s['blue']) == h['blue'] <= unsigned(s['acceptingBlue']) == child['blue']
                and unsigned(s['acceptingClockMs']) < s['deadlineMs'], 'different control header, parent or deadline')
        purpose = s['purpose']
        initial = hash64(s['term']) == head['assignment']
        require(purpose in initial_actions+cycle_actions+NEXT and (purpose not in initial_actions or initial)
                and (hash64(s['round']) if purpose in cycle_actions else s['round'] is None)
                and len(s['transactions']) == members(purpose)
                and (purpose != 'registration' or i < start_edge)
                and (purpose != 'start' or (path[i] == head['parent'] and s['transactions'] == [head['startTransaction']]
                                            and s['reservation'] == head['reservations']))
                and (path[i] != head['parent'] or purpose == 'start')
                and (path[i] != lease_block or purpose == 'lease'), 'wrong dedicated purpose, term or start')
        binding = (purpose,s['round'])
        if purpose in PAID or path[i] in paid_anchors:
            require(paid and paid_anchors.get(path[i])==binding and initial and s['authority']==lease['id']
                    and (purpose!='claim' or originals[path[i]] in s['transactions']),
                    'unbound paid control action or debit')
        require(anchors.get(path[i],binding) == binding and reverse.get(binding,path[i]) == path[i],
                'different selected freeze or independent release')
        if s['round'] in rounds:
            require(initial and (purpose in ('vss','jointReady')+PAID or purpose.startswith(rounds[s['round']])),
                    'control belongs to a different term or purpose')
        if path[i] in stamps:
            require(unsigned(stamps[path[i]])==h['stamp'], 'activation header timestamp differs')
        if purpose in initial_actions:
            require(unsigned(s['activeMask'],4)==15 and unsigned(s['endSlot'])==rule['slotLimit'],
                    'incomplete initial committee or different calendar')
            if purpose == 'lease':
                require(i>start_edge and s['authority']==hash64(grant['initialAuthority'])
                        and s['reservation']==head['reservations']
                        and unsigned(s['firstSlot'])==_after_activation(rule,stamps[head['parent']]),
                        'wrong first lease authority or rotation')
            else:
                require(s['authority']==head['configuration'] and unsigned(s['firstSlot'])==0,
                        'wrong Genesis authority or rotation')
        if purpose=='nextLease':
            require(s['activeMask'] == 15, 'missing service seat before Lease')
        if purpose in cycle_actions and (s['round'] in rounds or s['authority']==lease['id']):
            require(i>lease_edge and initial and s['authority']==lease['id']
                    and s['reservation']==hash64(lease['capacityReservation'])
                    and unsigned(s['firstSlot'])==_after_activation(rule,stamps[lease_block])
                    and unsigned(s['endSlot'])==(until+rule['intervalMs']-1)//rule['intervalMs'],
                    'wrong resident lease, reservation or rotation')
        check_charge(purpose, len(s['transactions']), s['spent'])
        last = slot(rule, s, last, initial=initial)
        spent.add(s, s['term'])
