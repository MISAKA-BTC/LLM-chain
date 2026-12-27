"""Read-only adapters for the private paid driver. No independent client or signer."""
from collections import Counter
from copy import deepcopy
from testnet12_tb1_edge_worker.paired_parent import setup_parent, matches_turns
from hashlib import blake2b, sha256
import re
import struct

import testnet12_tb1_edge_payments as payments
from testnet12_tb1_edge_model_gate import GROUPS
from testnet12_tb1_edge_paid_inputs import pin

PAGE = 'kernel-aux-page-v39/'
INDEX_BYTES_MAX_V39 = 128 << 20
ROUTE = b'kernel-route/v1'
AUX = b'misaka-palw/kernel-route/aux-root/v1'
STATE = b'misaka-palw/state-v2/state-root/v1'


def need(ok, reason):
    if not ok:
        raise ValueError(reason)


def digest(value):
    need(type(value) is str and re.fullmatch('[0-9a-f]{128}',value) and int(value,16), 'bad identifier')
    return value


def uint(n, bits=64):
    need(type(n) is int and 0 <= n < 1 << bits, 'invalid integer')
    return n


def wire(raw, maximum):
    if type(raw) is str:
        need(len(raw) <= maximum*2 and len(raw)%2 == 0 and re.fullmatch('[0-9a-f]*',raw), 'invalid byte string')
        return bytes.fromhex(raw)
    need(type(raw) in (list,bytes) and len(raw) <= maximum, 'oversize or unknown wire encoding')
    if type(raw) is list:
        need(all(type(x) is int and 0 <= x < 256 for x in raw), 'nonbyte')
    return bytes(raw)


def aux_root(state):
    """chain_state.rs::kernel_route_offset_of_preimage_v1, version 22."""
    at = 2 + 7*64
    need(state[:2] == b'\x16\x00' and len(state)>at and state[at] in (0,1), 'unknown state layout')
    if state[at]:
        need(len(state) >= at+13,'truncated epoch')
        at += 13 + 72*struct.unpack_from('<I',state,at+9)[0]
    else:
        at += 1
    at += 14*64
    phase = run = 0
    while not state.startswith(ROUTE,at):
        if phase == 0 and run <= 17 and state.startswith(b'tir_shard/v1',at):
            at += len(b'tir_shard/v1') + 128
            phase,run = 1,0
        elif ((phase == 0 and run <= 17) or (phase == 1 and not run)) and state.startswith(b'floor_state_v1',at):
            at += len(b'floor_state_v1')
            need(at < len(state) and state[at] in (0,1,2),'invalid floor mode')
            at += 1 + (8 if state[at] else 0)
            need(at < len(state) and state[at] in (0,1),'invalid last probe')
            at += 1 + 8*state[at]
            phase,run = 2,0
        else:
            need(run < (19 if phase == 0 else 2) and at+64 <= len(state),'kernel commitment absent')
            at += 64
            run += 1
    at += len(ROUTE)+64
    need(at+64 <= len(state),'truncated kernel commitment')
    return state[at:at+64]


def authenticated(call, point, header):
    """Consume a complete ordered native v39 stream for the root committed by sink."""
    sink = digest(point['sink'])
    root = digest(point['parentRoot'])
    need(header['hash'] == sink and header['palwStateRoot'] == root
         and header['parentsByLevel'][0] == point['parents'] == [digest(point['parent'])]
         and sink != point['parent'] and uint(header['blueScore']) == uint(point['blue'])
         and uint(header['daaScore']) == uint(point['daa']) <= uint(point['virtual'])
         and uint(header['timestamp']) == uint(point['timestamp']), 'foreign committed parent or envelope')
    cursor, previous, total, state = '-', None, None, None
    count = extent = index_bytes = 0
    result = {}
    while True:
        page = call('getPalwStateProof',dict(blockHash=sink,collection=PAGE+cursor))
        label = page['collection']
        need(page['available'] is True and page['reason'] == '' and page['blockHash'] == sink
             and page['header'] == header and type(label) is str and len(label) <= 8230
             and label.startswith(PAGE),'missing or detached auxiliary page')
        length,done,last = label[len(PAGE):].split('/')
        need(re.fullmatch('[1-9][0-9]{0,5}',length) and int(length) <= 262144 and done in ('0','1'),
             'bad auxiliary page marker')
        preimage = wire(page['statePreimage'],4<<20)
        if state is None:
            need(blake2b(preimage,key=STATE).hexdigest() == root,'unanchored parent state')
            expected = aux_root(preimage)
            state, total = preimage, int(length)
            acc = blake2b(key=AUX)
            acc.update(struct.pack('<Q',total))
        need(preimage == state and int(length) == total and type(page['rows']) is list
             and 1 <= len(page['rows']) <= 1024,'incomplete or changed page')
        size = 0
        for row in page['rows']:
            k = wire(row['key'],4101)
            need(len(k) >= 5 and len(k)-5 == int.from_bytes(k[1:5],'little'),'invalid auxiliary key')
            value = wire(row['value'],(32<<20)-size-4-len(k))
            size += len(k)+4+len(value)
            count += 1
            # verify_native_aux_stream_v39 charges the unframed key for every table.
            index_bytes += len(k) - 5 + 160
            need(index_bytes <= INDEX_BYTES_MAX_V39, 'v39 auxiliary index budget exceeded')
            order = k[0], k[5:]
            need((previous is None or previous < order) and count <= total
                 and extent+size <= 8<<30,'unordered, duplicate or oversized table')
            previous = order
            acc.update(k)
            acc.update(struct.pack('<I',len(value)))
            acc.update(value)
            if k[0] == 212:
                result[k[5:]] = value
        extent += size
        cursor = bytes([previous[0]]).hex()+previous[1].hex()
        need(last == cursor and (done == '1') == (count == total),'incomplete stream or wrong cursor')
        if done == '1':
            need(result and acc.digest() == expected,'missing Court table or auxiliary root mismatch')
            return result


def token(name):
    tid, sep, n = name.partition(':')
    need(sep and re.fullmatch('0|[1-9][0-9]{0,9}',n),'bad outpoint token')
    return digest(tid),uint(int(n),32)


def outpoint(row):
    return digest(row['transactionId']),uint(row['index'],32)


def out(k):
    return dict(transactionId=k[0],index=k[1])


def inventory(owners, expected, protected, genesis):
    need(len(owners) == 128 and all(type(i) is int for i in owners.values())
         and Counter(owners.values()) == Counter({i:16 for i in range(8)})
         and set(expected) == set(range(8)), 'incomplete ROLE ownership')
    current = {token(name):i for name,i in owners.items()}
    initial = {}
    for i in range(8):
        terms, policy, prefix = expected[i]
        need(terms['genesis'] == policy['genesis'] == genesis
             and prefix[128:] == digest(terms['operation_policy'])+digest(terms['duty_policy'])
             and uint(policy['maximum_actions']) == 490, 'foreign ROLE authority')
        rows = [outpoint(x) for x in policy['authorized_sources']]
        need(len(rows) == 16 and len({t for t,j in rows}) == 1 and sorted(j for t,j in rows) == list(range(16))
             and initial.keys().isdisjoint(rows), 'wrong split or duplicate ROLE root')
        initial.update(dict.fromkeys(rows,i))
    from testnet12_tb1_edge_paid_inputs import protected_roots
    need(len(protected) == len(set(map(tuple,protected))) == 174, 'repeated protected split')
    protected_roots(protected,None)
    need(sorted(initial) == sorted((t,i) for t,i in protected if i<16)
         and all(current.get(k,i) == i for k,i in initial.items()), 'changed split authority')
    return initial,current


def _names(root):
    prefixes = ('autonomous-reservation-', 'tb1-source-v1-', 'tb1-child-')
    return {p.name for p in root.iterdir() if p.name.startswith(prefixes)
            or (p.name.startswith('funded-action-') and p.name.endswith(('.signed','.intent')))}


def records(root, mandate, read, previous, selected_daa):
    """Inspect only public reservation records and opaque signed transactions."""
    terms, policy, prefix = mandate
    op = terms['operation_policy']
    seen = _names(root)
    count = sum(x.startswith('autonomous-reservation-') for x in seen)
    need(len(previous) <= count <= policy['maximum_actions'], 'lost or excess holder reservations')
    wanted, stamps, rows = set(), [], []
    for n in range(count):
        tag = f'{op}-{n}'
        name = 'autonomous-reservation-'+tag
        raw = read(root/name,305)
        need(len(raw)==305 and raw[128:132] == b'\x01\0\0\0' and raw[200] == 0,
             'bad native reservation')
        action = digest(raw[:64].hex())
        digest(raw[64:128].hex())
        digest(raw[225:289].hex())
        source = digest(raw[132:196].hex()),int.from_bytes(raw[196:200],'little')
        fee,amount,length = struct.unpack_from('<QQQ',raw,201)
        epoch,daa = struct.unpack_from('<QQ',raw,289)
        need(epoch == 0 and terms['not_before_daa'] <= daa < terms['expires_daa'] and daa <= selected_daa
             and 0 < fee <= policy['maximum_fee_per_action_sompi'] and fee < amount
             and 78 <= length <= 16<<20, 'foreign or excessive reservation')
        source_file = 'tb1-source-v1-'+tag
        child_file = 'tb1-child-'+action
        intent_file = 'funded-action-'+action+'.intent'
        signed_file = 'funded-action-'+action+'.signed'
        wanted.update((name,source_file,child_file,intent_file,signed_file))
        pin = read(root/source_file,140)
        child = read(root/child_file,320)
        intent = read(root/intent_file,64)
        signed = read(root/signed_file,length+64)
        need(pin == raw[:64]+raw[132:200]+raw[209:217] and len(child)==320
             and child[:192].hex()==prefix and digest(child[192:256].hex()) and child[256:]==raw[:64]
             and intent == raw[64:128] and len(signed)==length+64
             and blake2b(signed[64:]).digest() == signed[:64]
             and signed[66:70]==b'\x01\0\0\0' and signed[70:138]==raw[132:200],
             'wrong source, child, intent or signed holder record')
        stamp = sha256(raw+pin+child+intent+signed[:64]).digest()
        need(n >= len(previous) or previous[n]==stamp,'changed native reservation')
        stamps.append(stamp)
        rows.append((source,(digest(signed[-64:].hex()),0),action))
    need(seen == wanted == _names(root),'orphaned, pending or unaccounted holder record')
    return rows,stamps


def role_sources(initial, current, batches):
    """All authorized roots and their known outputs remain unavailable to paid jobs."""
    need(set(batches) == set(range(8)), 'missing reservation inventory')
    known, used, actions = dict(initial),set(),set()
    for i, rows in batches.items():
        for source,change,action in rows:
            need(known.get(source) == i and change not in known and action not in actions and source not in used,
                 'repeated or foreign holder reservation')
            known[change] = i
            used.add(source)
            actions.add(action)
    need(all(known.get(k)==i for k,i in current.items()), 'unexplained live ROLE change')
    return set(known)


def ancestry(plan,ids,records,receipts,report):
    """Verify the entire ordered chain, including the final retained change."""
    need(len(set(ids)) == len(ids) == len(plan['chain']['requirements']) == 49
         and len(receipts)==49 and receipts==report['receipts'] and report['status']=='CONFIRMED'
         and pin(plan)==report['planSha256'], 'unsealed payment set')
    source = outpoint(plan['root']['outpoint'])
    held, paid, wallet_inputs = {source},set(),set()
    for i,(entry,receipt,output) in enumerate(zip(records,receipts,report['confirmed']['outputs'],strict=True)):
        tid = digest(receipt['transactionId'])
        row = plan['chain']['requirements'][i]
        need(row['label'] == receipt['label'] and entry['label'] == row['label']
             and outpoint(entry['quote']['exactOutpoint']) == source and entry['journalId'] == ids[i]
             and outpoint(output) == (tid,0) and (tid,0) not in (paid | held) and (tid,1) not in held
             and receipt['label'] == output['label'], 'inconsistent wallet ancestry')
        wallet_inputs.add(source)
        source = (tid,1)
        held.add(source)
        paid.add((tid,0))
    need(outpoint(report['remaining']['outpoint']) == source,
         'missing final change')
    return held, paid, wallet_inputs, source


def completed(prep):
    """Cross-check only the other writers. Do not mark the worker's own 42 grants as competitors."""
    pay, groups = payments, GROUPS
    w, lane, report = prep.wallet, prep.lane, prep.report
    ids = prep.book.log.inventory()
    need(ids == w.inventory and len(w.sealed) <= len(w.records) <= len(ids) <= len(w.sealed)+1
         and len(ids) <= 49, 'inconsistent independent dispatch ledger')
    if report is None:
        # During Wallet.issue/reserve the current wallet input belongs to the
        # caller. Its dispatch log, retained quote and acceptance are verified
        # by Payments, not an independent second reservation against itself.
        need(not prep.bound and prep.market is None and not lane.sealed, 'lost funding checkpoint')
        return set()
    f = pay.f
    need(w.phase == 'DONE' and report['status'] == 'CONFIRMED' and f.pin(report) == prep.report_pin
         and report['planSha256'] == prep.capture.expected and len(ids) == len(w.sealed) == 49
         and w.sealed == report['receipts'] and report == pay._read(w.root/'confirmed.json')
         and len(report['confirmed']['outputs']) == 49, 'changed wallet originals')
    held, paid, wallet_inputs, source = ancestry(prep.capture.plan,ids,w.records,w.sealed,report)
    need(lane.source == f'{source[0]}:1', 'wrong final change')
    if prep.bound:
        # All model originals are sealed before the worker handoff.
        market = prep.market
        need(lane.sealed and lane.active is None and len(lane.stages)==54 and len(lane.originals)==56
             and market.report_pin == prep.report_pin and market.session is prep.hook.gate
             and set(market.pins) == set(market.session.records) == set(groups)
             and not market.session.failed and market.session.active is None, 'incomplete model reservations')
        model = set()
        for stage,roles in groups.items():
            originals = market.originals(stage)
            need(originals.keys()==roles.keys() and market.session.records[stage]['originals']==originals,
                 'missing or changed model original')
            for role,item in originals.items():
                tid = digest(item['transactionId'])
                src = outpoint(market.coins[role])
                row = lane.originals[tid]
                need(src in paid and src not in model and token(lane.outputs[role])==src
                     and row['inputs']==[lane.outputs[role]] and row['signedHash']==item['signedHash']
                     and (tid,0) not in paid | held, 'reused or mismatched model payment')
                model.add(src)
                held.add((tid,0))
        need(len(model)==7 and len(paid-model)==42 and len(lane.spent)==56
             and set(map(token,lane.spent)) == wallet_inputs | model,
             'incomplete bootstrap spend inventory')
        held.update(model)
    return held


def reservation_view(prep, source, held):
    # The zero-authority source is guarded independently by confirmed.review.
    # It must never be an input of this wallet or another local reservation.
    split = prep.capture.args[0]['plan']['candidates'][4]['split']
    tx = split['transaction']
    need('sourceOwner' in split and len(tx['outputs']) == 27
         and source == (digest(tx['verboseData']['transactionId']),26)
         and source != outpoint(prep.capture.plan['root']['outpoint'])
         and source not in held, 'foreign or spendable source')
    return [out(k) for k in sorted(held if prep.report is None else held | {source})]


class SelectedInputs:
    """One observer per paired drive, sealed after any incomplete snapshot."""

    def __init__(self,prep):
        self.prep = prep
        self.drive = d = prep.drive
        self.parent = setup_parent(d)
        self.peers = tuple(d.fleet.peers)
        self.ids = tuple(d.fleet.ids)
        self.genesis = digest(d.fleet.after['genesis'])
        self.premine = digest(d.fleet.after['premineTxid'])
        self.pin = prep.capture.expected
        self.expected = deepcopy(prep.originals.expected)
        self.roots = tuple(prep.originals.roots)
        need(not prep.bound and not self.parent.used and self.parent.drive is d
             and self.parent.watch is prep.watch and prep.watch.root==d.root==self.parent.root
             and self.roots == tuple(d.root/f'holder-{i}' for i in range(8))
             and len(self.peers)==len(set(map(id,self.peers)))==len(self.ids)==len(set(self.ids))==8
             and list(self.ids)==self.parent.reg['peers']==prep.capture.plan['peers'],
             'foreign private drive')
        self.files = dict(prep.originals.files)
        self.history = {i:[] for i in self.expected}
        self.owner = prep.role_owners
        self.failed = False

    def _check(self,p):
        d,prep = self.drive,self.prep
        self.parent.live()
        f = d.fleet
        need(setup_parent(d) is self.parent and prep.drive is d and prep.watch is self.parent.watch
             and prep.rounds is d.rounds and prep.resources.selected_inputs is self
             and prep.capture.fleet is f and prep.capture.expected==self.pin==pin(prep.capture.plan)
             and prep.capture.plan['identity']['genesis']==self.genesis
             and self.owner is prep.role_owners is prep.lane.owners is d.balances.owners
             and prep.originals.expected==self.expected and tuple(prep.originals.roots)==self.roots
             and f.after==prep.capture.native and f.after['genesis']==self.genesis and matches_turns(d)
             and tuple(f.ids)==self.ids and len(f.peers)==8
             and all(a is b for a,b in zip(f.peers,self.peers,strict=True))
             and list(f.epochs)==[0]*8 and d.rounds.point==p==f.fleet(synced=True),
             'changed authority or selection')

    def get_aux(self,point):
        need(not self.failed,'selected inputs sealed')
        self.failed = True
        p = deepcopy(point)
        self._check(p)
        def one(peer):
            reply = peer.call('getBlock',dict(hash=p['sink'],includeTransactions=False))['block']
            v = reply['verboseData']
            need(v['hash']==p['sink'] and v['isChainBlock'] is True and v['selectedParentHash']==p['parent'],
                 'wrong parent witness')
            return reply['header']
        rows = self.drive.fleet._all(lambda peer: (id(peer),one(peer)))
        headers = [h for _,h in rows]
        need([who for who,_ in rows]==list(map(id,self.peers)) and all(h==headers[0] for h in headers), 'inconsistent pinned header')
        # One stream, authenticated against the exact inner root agreed by all eight peers.
        aux = authenticated(self.peers[0].call,p,headers[0])
        self._check(p)
        current = self.drive.rounds.committee['currentGeneration']
        need(aux.get(b'TB1COA01'+bytes.fromhex(digest(current['assignment']))) ==
             bytes.fromhex(digest(current['authority'])), 'current authority missing from committed parent')
        self.failed = False
        return aux

    def other_reservations(self,point):
        need(not self.failed,'selected inputs sealed')
        self.failed = True
        p = deepcopy(point)
        self._check(p)
        prep,pay = self.prep,payments
        initial,current = inventory(self.owner,self.expected,prep.capture.plan['protected'],self.genesis)
        need(all(pay._bytes(path,len(raw))==raw for path,raw in self.files.items()), 'changed holder authority')
        names = [_names(root) for root in self.roots]
        batches, stamps = {},{}
        for i,root in enumerate(self.roots):
            batches[i],stamps[i] = records(root,self.expected[i],pay._bytes,self.history[i],p['virtual'])
        roles = role_sources(initial,current,batches)
        others = completed(prep)
        balances = self.drive.balances
        sponsors = {token(x) for x in balances.sponsor.protected}
        source = token(balances.source_key)
        need(balances.owners is self.owner and len(sponsors)>=46 and balances.source_key in balances.unspent
             and set(map(tuple,prep.capture.plan['protected']))==set(initial)|{token(x) for x in balances.sponsor.origins}
             and source not in sponsors|roles|others and not sponsors & (roles|others),'source or sponsor reused')
        roles.update(sponsors)
        bonds = {(self.premine,i) for i in range(8)}
        need(not roles & others and not bonds & (roles|others), 'shared protected origin')
        if prep.report is not None:
            need(roles.isdisjoint(map(outpoint,prep.report['confirmed']['outputs'])),
                 'paid grant in a ROLE reservation')
        need(all(_names(root)==names[i] for i,root in enumerate(self.roots)), 'reservation changed during read')
        self._check(p)
        result = reservation_view(prep,source,roles|others|bonds)
        self.history = stamps
        self.failed = False
        return result
