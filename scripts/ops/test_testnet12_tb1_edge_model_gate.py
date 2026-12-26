"""Local synthetic wire and view fixtures. No wallet, RPC, file writes or real signatures."""
from copy import deepcopy
from hashlib import sha3_512, sha256
import json
from pathlib import Path
import struct
import sys
import unittest

import testnet12_tb1_edge_model_gate as gate
import testnet12_selected_carrier as carrier


def h(v):
    return sha3_512(str(v).encode()).hexdigest()


PEERS = [f'local-{i}' for i in range(8)]
GEN, BOND = h('fresh'), h('premine')
MODEL = gate.SMOL
OPEN = dict(artifactRoot=gate.INVENTORY, registrationRef=h('reg'), descriptor=h('desc'),
            kernelContract=h('kernel'), generation=1)
AUTH = dict(version=1, policy=h('policy'), rosterMarker=h('marker'))
AMOUNT = 1000
PROFILE = dict(network='devnet-1', genesis=GEN, premineTxid=BOND, manifestSha256=h('manifest')[:64],
               consensusParamsId=h('params')[:64], consensusScheduleId=h('schedule')[:64],
               build=dict(sourceCommit=gate.PIN, privateIntegrationClock=True), shortCourtProfile=False,
               tb1Generation=dict(rules=dict(genesis=GEN, receipt_calendar=True, activation_daa=141, daa_after_start=[[156,162],[162,170],[284,316]])))
PLAN = dict(jobs=[dict(watchWindow=dict(latestExecCloseDaa=1560))],genesis=GEN, manifestSha256=PROFILE['manifestSha256'], consensusParams=PROFILE['consensusParamsId'],
            consensusSchedule=PROFILE['consensusScheduleId'], model=dict(classId=MODEL, capitalSompi=AMOUNT))


def fixture_report():
    roles = [name for group in gate.GROUPS.values() for name in group] + [str(i) for i in range(42)]
    outputs = [dict(transactionId=h(role), index=0, purpose=role, label=role, sourceLabel=role) for role in roles]
    report = dict(status='CONFIRMED', confirmed=dict(outputs=outputs, genesis=GEN, nodes=PEERS[:4], block=h(308)),
                  receipts=[dict(label=r, transactionId=h(r)) for r in roles])
    return report, sha256(json.dumps(report, sort_keys=True, separators=(',', ':')).encode()).hexdigest()


def make():
    report, pin = fixture_report()
    return gate.EarlyModel(funded_point=point(308),native=PROFILE, plan=PLAN, peers=PEERS, opening=OPEN, report=report, report_pin=pin,
                           minimum=dict(weight=2, availableSompi=20, availableBlockUnits=4))


def point(b):
    return dict(blue=b, daa=b//2, virtual=(b+1)//2, sink=h(b), parent=h(b-1))


def views(p, n):
    common = dict(version=1, nowDaa=gate.candidate(p))
    a = dict(common, kind='palwMad2Admission', selectedBlock=p['sink'], selectedDaa=p['daa'],
             commonAdmissionActive=True, authorityEnrolled=n >= 2, authority=dict(AUTH, block=h(311)) if n >= 2 else None)
    row = dict(model=MODEL, stopped=False, burnPaused=False, registeredTirInventoryRoot=gate.INVENTORY,
               containerBinding=dict(containerRoot=gate.CONTAINER, boundDaa=154) if n else None,
               effectiveAdmissionYes=True if n >= 4 else None)
    if n == 3:
        row.update(latestProposal=dict(state='VOTING', generation=1, deadlineExclusive=300, anchor=h(313)),
                   pendingAdmissionOpening=OPEN, pendingAdmissionAuthority=a['authority'])
    if n >= 4:
        row.update(miningAuthorized=True, authorized=True, effectiveAdmissionAnchor=h(313),
                   effectiveAdmissionBlock=h(315), effectiveAdmissionMarker=h('yes'), effectiveAdmissionOpening=OPEN,
                   effectiveAdmissionAuthority=a['authority'], marketExists=True, marketMigrationPending=False)
    if n == 6:
        row.update(selectedAllocationEpoch=2, nextAllocationBoundaryDaa=2172,
                   selectedEpochAllocation=dict(epoch=2, epochStartDaa=1452, availableSompi=20,
                                                availableBlockUnits=4, weight='2'))
    a['model'] = row
    target = [dict(model=MODEL, amountSompi=AMOUNT)]
    c = dict(common, kind='palwCapitalAssignment', tipBlock=p['sink'], bondActive=True, bond=BOND+':0',
             fence=dict(status='active', allocationFromDaa=12, allocationEpoch=(common['nowDaa']-12)//720),
             assigned=n >= 5, pending=target if n == 5 else None, effective=target if n == 6 else [] if n == 5 else None,
             pendingSinceEpoch=0 if n >= 5 else None, sequence=1 if n >= 5 else None,
             pendingPromotionDaa=1452 if n == 5 else None, pendingPromotionEpoch=2 if n == 5 else None)
    m = dict(common, kind='palwMoe3Market', selectedBlock=p['sink'], model=MODEL, stopped=False,
             authorized=n >= 4, market={} if n >= 4 else None, wholeMarketMigrationPending=False)
    return {peer:deepcopy(dict(model=a, capital=c, market=m)) for peer in PEERS}


def packets(stage):
    out = dict(gate.GROUPS[stage])
    if stage == 'enroll':
        out['committeeBondConsent'] += b''.join(bytes.fromhex(BOND)+struct.pack('<I', i)+bytes(2*2592+4627)
                                                 for i in range(4, 8))
    if stage == 'proposal':
        out['proposalCarrier1'] += bytes(64)+bytes.fromhex(MODEL+gate.INVENTORY)+struct.pack('<Q', 300)
    if stage == 'vote':
        out['quorumCarrier'] += (struct.pack('>QI', 0, 1)+bytes(4*2592)+bytes.fromhex(h(313))+bytes([1])
                                 + b''.join(struct.pack('>I', i)+bytes(4627) for i in range(3)))
    if stage == 'capital':
        out['capitalAssignmentCarrier'] += (bytes.fromhex(BOND)+struct.pack('<II', 0, 1)+bytes.fromhex(MODEL)
                                            +struct.pack('<QQI', AMOUNT, 1, 4627)+bytes(4627))
    return out


def append(history, blue, group=None):
    def tx(role, payload):
        row = dict(version=0, subnetworkId=('4b' if role else '01')+'00'*19, gas=0, mass=0, lockTime=0,
                   inputs=[dict(previousOutpoint=dict(transactionId=h(role), index=0), signatureScript='00',
                                sequence=0, sigOpCount=1)] if role else [], outputs=[dict(value=1, scriptPublicKey='000001')],
                   payload=payload.hex())
        row['verboseData'] = dict(transactionId=carrier.transaction_hash(row, identifier=True),
                                  hash=carrier.transaction_hash(row), blockHash=h(blue))
        return row
    txs = [tx(None, struct.pack('<Q', blue))] + [tx(role, value) for role, value in (group or {}).items()]
    ids = [t['verboseData']['transactionId'] for t in txs]
    prev = history['blocks'][-1] if history['blocks'] else None
    root = h('initial')
    if prev:
        accepted = prev['verboseData']['transactionIds']
        history['acceptedTransactionIds'].append(dict(acceptingBlockHash=h(blue), acceptedTransactionIds=accepted))
        root = carrier.chained(prev['header']['acceptedIdMerkleRoot'], accepted)
    header = dict(hash=h(blue), blueScore=blue, daaScore=blue//2, acceptedIdMerkleRoot=root,
                  hashMerkleRoot=carrier.root([bytes.fromhex(t['verboseData']['hash']) for t in txs], carrier.BODY).hex())
    meta = dict(hash=h(blue), selectedParentHash=prev['header']['hash'] if prev else h(blue-1),
                isChainBlock=True, transactionIds=ids)
    history['blocks'].append(dict(header=header, verboseData=meta, transactions=txs))
    return {role:dict(transactionId=t['verboseData']['transactionId'], signedHash=t['verboseData']['hash'])
            for role, t in zip(group or {}, txs[1:], strict=True)}


def setup():
    session = make()
    history = dict(blocks=[], acceptedTransactionIds=[])
    append(history, 308)
    for i, stage in enumerate(gate.GROUPS):
        b = 308+i*2
        terms = dict(enroll=AUTH, proposal=dict(deadlineExclusive=300),
                     vote=dict(deadlineExclusive=300, yes=True, anchor=h(313), decisionMarker=h('yes'))).get(stage, {})
        ids = append(history, b+1, packets(stage))
        session.pin(point(b), views(point(b), i), stage=stage, originals=ids, terms=terms)
        append(history, b+2)
        session.accepted(point(b+2), history, views(point(b+2), i+1))
    # Compress unrelated empty history here. The separate ROLE audit covers all intermediate cuts.
    append(history, 2907)
    append(history, 2908)
    return session, history


class ModelTests(unittest.TestCase):
    def test_existing_genesis_market_stops_at_enrollment_before_proposal(self):
        profile = deepcopy(PROFILE)
        profile['tb1Generation']['firstExecV4Daa'] = 142
        with self.assertRaisesRegex(ValueError, 'MSKPDV09'):
            gate.check_deferred_listing(profile)
        profile['deferredListing'] = dict(model=MODEL,artifact=gate.INVENTORY)
        gate.check_deferred_listing(profile)
        session = make()
        session.native = profile
        session.authority = dict(AUTH, block=h(311))
        p = point(312)
        snapshot = views(p,2)
        for v in snapshot.values():
            v['model']['model'].update(marketExists=False,marketMigrationPending=False)
            v['market'].update(wholeMarketMigrated=False)
        session._views(p,snapshot,2)
        for v in snapshot.values():
            v['model']['model'].update(marketExists=True)
            v['market'].update(market={},wholeMarketMigrated=True)
        with self.assertRaisesRegex(ValueError,'already opened'):
            session._views(p,snapshot,2)

    def test_first_virtual_cut_and_pinned_funding(self):
        p = dict(point(308), daa=153)
        session = make()
        session.pin(p, views(p, 0), stage='binding',
                    originals={'modelBinding':dict(transactionId=h('id'), signedHash=h('sig'))}, terms={})
        report, pin = fixture_report()
        report['confirmed']['outputs'][0]['index'] = 1
        with self.assertRaises(ValueError):
            gate.funded_sources(report, pin, GEN, PEERS)

    def test_first_assignment_to_g5(self):
        session, history = setup()
        p = point(2908)
        out = session.effective(p, history, views(p, 6))
        self.assertEqual(set(out), {'model', 'capital'})
        self.assertEqual(out['capital']['effective'], [dict(model=MODEL, amountSompi=AMOUNT)])
        self.assertEqual(len(session.records), 5)

    def test_parent_live_shape_and_peer_pin(self):
        session, history = setup()
        p = point(2908)
        docs = views(p, 6)

        class Peer:
            def __init__(self, name):
                self.name = name

            def call(self, method, params):
                if method != 'getPalwFenceSchedule':
                    raise AssertionError('unexpected call')
                key = {'mad2-admission':'model','capital-assignment':'capital','moe3-market':'market'}[params['view']]
                if params['key'] != (BOND+':0' if key == 'capital' else MODEL):
                    raise AssertionError('wrong view key')
                doc = docs[self.name][key]
                return dict(available=True, found=True, nowDaa=doc['nowDaa'], viewJson=json.dumps(doc))

        class Fleet:
            ids = PEERS
            after = PROFILE
            epochs = [0]*8

            def fleet(self, *, synced):
                return p

            def _all(self, read):
                return [read(Peer(peer)) for peer in self.ids]

        def observe(_):
            return dict(history=history, peers=[], aux={}, quotes=[])

        parent = gate.ParentHook(session, base_observe=observe, guard=lambda: True)
        with self.assertRaises(ValueError):
            parent.observe(p)
        fleet = Fleet()
        parent.attach(fleet)
        out = parent.observe(p)
        self.assertEqual(set(out), {'history','peers','aux','quotes','model','capital'})
        self.assertEqual(out['capital']['tipBlock'], p['sink'])
        fleet.epochs[1] = 1
        with self.assertRaises(ValueError):
            parent.observe(p)

    def test_wrong_branch_or_signed_bytes(self):
        for field in ('signature', 'root', 'branch'):
            session, history = setup()
            if field == 'signature':
                history['blocks'][1]['transactions'][1]['inputs'][0]['signatureScript'] = '01'
            elif field == 'root':
                history['blocks'][4]['header']['acceptedIdMerkleRoot'] = h('foreign')
            else:
                history['blocks'][6]['verboseData']['selectedParentHash'] = h('foreign')
            with self.subTest(field=field), self.assertRaises(ValueError):
                session.effective(point(2908), history, views(point(2908), 6))

    def test_pending_and_final_are_distinct(self):
        session, history = setup()
        p = point(2908)
        for n in (4, 5):
            with self.assertRaises(ValueError):
                session.effective(p, history, views(p, n))
        for name, edit in (
                ('bad point', lambda d: d['model'].update(selectedBlock=h('other'))),
                ('different class', lambda d: d['model']['model'].update(model=h('other'))),
                ('wrong decision', lambda d: d['model']['model'].update(effectiveAdmissionMarker=h('other'))),
                ('market missing', lambda d: d['market'].update(market=None)),
                ('market migration', lambda d: d['market'].update(wholeMarketMigrationPending=True)),
                ('unassigned', lambda d: d['capital'].update(assigned=False)),
                ('stopped', lambda d: d['model']['model'].update(stopped=True)),
                ('stale amount', lambda d: d['capital']['effective'][0].update(amountSompi=999)),
                ('wrong sequence', lambda d: d['capital'].update(sequence=2)),
                ('insufficient room', lambda d: d['model']['model']['selectedEpochAllocation'].update(availableBlockUnits=3)),
                ('missing weight', lambda d: d['model']['model']['selectedEpochAllocation'].update(weight='0')),
                ('late epoch', lambda d: d['capital'].update(pendingSinceEpoch=1))):
            docs = views(p, 6)
            for d in docs.values():
                edit(d)
            with self.subTest(name=name), self.assertRaises(ValueError):
                session.effective(p, history, docs)
        docs = views(p, 6)
        docs[PEERS[-1]]['model']['model']['miningAuthorized'] = False
        with self.assertRaises(ValueError):
            session.effective(p, history, docs)

    def test_scope_and_deadlines(self):
        for b in (307, 1464):
            with self.assertRaises(ValueError):
                make().pin(point(b), views(point(b), 0), stage='binding',
                           originals={'modelBinding':dict(transactionId=h('id'), signedHash=h('sig'))}, terms={})
        session, history = setup()
        for b in (3082,3120):
            append(history, b-1)
            append(history, b)
            session.effective(point(b), history, views(point(b), 6))
        append(history, 3121)
        append(history, 3122)
        for b in (2904, 3122):
            with self.assertRaises(ValueError):
                session.effective(point(b), history, views(point(b), 6))
        with self.assertRaises(ValueError):
            make().pin(point(308), views(point(308), 0), stage='capital', originals={}, terms={})

    def test_nonquorum_wrong_consent_and_amount(self):
        for stage, name in (('vote', 'quorumCarrier'), ('enroll','committeeBondConsent'),
                            ('capital','capitalAssignmentCarrier'), ('proposal','proposalCarrier1')):
            data = packets(stage)
            data[name] = data[name][:-1]
            with self.subTest(stage=stage), self.assertRaises(ValueError):
                gate.check_packet(stage, data, BOND, AMOUNT, h(313), 300)


if __name__ == '__main__':
    unittest.main()
