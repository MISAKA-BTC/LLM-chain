"""Read-only W11 records on the selected path. Neither a grant nor a clock source."""
from hashlib import sha256, sha3_512
import json

from devnet_verification import unique
from paid_direct_genesis import CARRIAGE, CARRIAGE_DOMAIN, WIRE_SIZE, carriage_wire, direct_wire
from protected_claim_observation import hash64, require, unsigned

VIEW = 'tb1-control-acceptance-v1'
CONTROL = 11
NON_POSITION = (7, 10)
CYCLE = ('vss', 'jointReady', 'execFreeze', 'execStable', 'execShares', 'execCertificate',
         'panelStable', 'panelShares', 'panelCertificate')
INITIAL = ('registration', 'start', 'lease')
NEXT = ('handover', 'nextLease', 'recovery')


def contract(wire, pin, profile, activation, seats):
    """Only the pinned wire can request the additional W11 history."""
    require(direct_wire(wire) and sha256(wire).hexdigest() == pin, 'different direct Genesis input')
    if len(wire) == WIRE_SIZE:
        return None
    suffix = wire[WIRE_SIZE:]
    v, origin, step, limit, *values = CARRIAGE.unpack(suffix)
    order, (faults, quorum, skew, signing, propagation, verification) = values[:4], values[4:]
    rule = dict(version=v, originMs=origin, intervalMs=step, slotLimit=limit, order=order,
                faults=faults, quorum=quorum, skewMs=skew, signatureMs=signing,
                propagationMs=propagation, verificationMs=verification)
    require(carriage_wire(rule) == suffix and len(seats) == len(set(map(hash64, seats))) == 4,
            'invalid control Genesis calendar or first operators')
    return dict(rule, rulesId=sha3_512(CARRIAGE_DOMAIN + suffix).hexdigest(),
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


def _header(peer, block, parent, rule):
    record = peer.call('getBlock', dict(hash=block, includeTransactions=False))['block']
    h, v = record['header'], record['verboseData']
    algo = unsigned(h['powAlgoId'], 8)
    require(h['hash'] == v['hash'] == block and v['isChainBlock'] is True and v['isHeaderOnly'] is False
            and v['selectedParentHash'] == parent and algo not in NON_POSITION, 'missing selected position')
    row = dict(algo=algo, daa=unsigned(h['daaScore']), blue=unsigned(h['blueScore']))
    if unsigned(h['version'], 16) == 3:
        gc2 = h['gc2Extension']
        require(gc2['contractId'] == rule['profile'] and gc2['securityParent'] == parent,
                'different GC2 SecurityParent or profile')
        row['gc2'] = True
    else:
        require('gc2Extension' not in h and algo != CONTROL, 'control without GC2')
    if algo == CONTROL:
        ids = v['transactionIds']
        require(type(ids) is list and len(ids) in (2, 3) and len(set(map(hash64, ids))) == len(ids),
                'missing or duplicated paid control transactions')
        row.update(stamp=unsigned(h['timestamp']), root=hash64(h['palwStateRoot']), transactions=ids[1:])
    return row


class Reader:
    """One reader per peer. Reuse only immutable links still in the same selected prefix."""
    def __init__(self, pin, rule):
        self.pin, self.rule = pin.copy(), rule
        self.blocks = []
        self.headers = []
        self.receipts = {}

    def collect(self, peer, pin, tip, blocks, guard):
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
        return dict(prefix=blocks, algorithms=[h['algo'] for h in self.headers],
                    controls=[dict(edge=i, header=self.headers[i-1], child=self.headers[i],
                                   state=self.receipts[i]) for i in sorted(self.receipts)])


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


def verify(scope, body, head, finals):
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
    ordinary = {f[k] for f in finals for k in ('jobBlock','finalBlock')}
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
    lease_block = body['cycles'][0]['lease']['acceptedBlock']
    last = -1
    for row in trace['controls']:
        i, h, child, s = row['edge'], row['header'], row['child'], row['state']
        require(h['algo'] == CONTROL and child['algo'] == algorithms[i] and h['gc2'] is child['gc2'] is True
                and s['rulesId'] == rule['rulesId'] and s['carrier'] == path[i] and path[i] not in ordinary
                and s['accepting'] == path[i+1] and s['parent'] == path[i-1]
                and hash64(s['parentStateRoot']) == h['root'] and s['stampMs'] == h['stamp']
                and s['transactions'] == h['transactions']
                and rule['activationDaa'] <= unsigned(s['daa']) == h['daa'] <= unsigned(s['acceptingDaa'])
                == child['daa'] < unsigned(s['deadlineDaa']) < (1<<64)-1
                and unsigned(s['blue']) == h['blue'] <= unsigned(s['acceptingBlue']) == child['blue']
                and unsigned(s['acceptingClockMs']) < s['deadlineMs'], 'different control header, parent or deadline')
        purpose = s['purpose']
        initial = hash64(s['term']) == head['assignment']
        require(purpose in INITIAL+CYCLE+NEXT and (purpose not in INITIAL or initial)
                and (hash64(s['round']) if purpose in CYCLE else s['round'] is None)
                and len(s['transactions']) == (2 if purpose == 'execFreeze' else 1)
                and (purpose != 'registration' or i < start_edge)
                and (purpose != 'start' or (path[i] == head['parent'] and s['transactions'] == [head['startTransaction']]
                                            and s['reservation'] == head['reservations']))
                and (path[i] != head['parent'] or purpose == 'start')
                and (path[i] != lease_block or purpose == 'lease'), 'wrong dedicated purpose, term or start')
        binding = (purpose,s['round'])
        require(anchors.get(path[i],binding) == binding and reverse.get(binding,path[i]) == path[i],
                'different selected freeze or independent release')
        if s['round'] in rounds:
            require(initial and (purpose in ('vss','jointReady') or purpose.startswith(rounds[s['round']])),
                    'control belongs to a different term or purpose')
        if purpose in ('lease','nextLease'):
            require(s['activeMask'] == 15, 'missing service seat before Lease')
        # Match carriage_block::budget::meter. Fees are charged per transaction,
        # storage mass is contextual, and retained header bytes are not TX mass.
        charge = s['spent']
        embedded = {'registration':7,'lease':8,'nextLease':8,'vss':1,'jointReady':1,
                    'execShares':1,'panelShares':1,'execStable':3,'panelStable':3}
        count = len(s['transactions'])
        require(unsigned(charge['feeSompi']) >= count and unsigned(charge['computeMass']) > 0
                and unsigned(charge['transientMass']) > 0 and unsigned(charge['storageMass']) >= 0
                and unsigned(charge['io']) > unsigned(charge['transport']) > unsigned(charge['retained'])
                == 8 + 3*(1+8+4627) + 4627
                and unsigned(charge['signatures']) == unsigned(charge['verification'])
                >= 4 + count + embedded.get(purpose,0), 'unfunded control receipt')
        last = slot(rule, s, last, initial=initial)
        spent.add(s, s['term'])
