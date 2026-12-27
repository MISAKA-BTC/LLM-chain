"""Exercise the isolated award observer with real serialized synthetic block bodies."""
from copy import deepcopy
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace as Obj
from unittest import TestCase, mock
import os
import time

import test_tb1_service_payments as fixture
import testnet12_tb1_first_delivery as delivery
from testnet12_tb1_edge_drive import EdgeDrive
from testnet12_tb1_edge_worker import scope
from testnet12_tb1_trial_progress import canonical, decode, issue_once


def point(i):
    parent = fixture.h(i-1).hex()
    return dict(sink=fixture.h(i).hex(), daa=i, blue=i, virtual=i+1, timestamp=i,
                parent=parent, parents=[parent], algo=8, transactions=1)


def committee(p):
    return dict(selectedTip=p['sink'], selectedTipBlueScore=p['blue'], nowDaa=p['daa'],
                currentGeneration=dict(generation=1, stage='AwaitingRoleFreeze',
                                       signingAuthorized=False, roleDeadlineExclusiveDaa=200))


def pin(value):
    return sha256(canonical(value)).hexdigest()


class Delivery(TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.path = Path(tmp.name).resolve()
        self.enterContext(mock.patch.dict(os.environ, RETRY_SCOPE=scope.AWARD))
        for target in ('testnet12_tb1_first_award.FIRST_TURNS', 'testnet12_tb1_edge_worker.scope.FIRST_TURNS'):
            self.enterContext(mock.patch(target, True))
        class Reader(fixture.Payment):
            def call(self, method, params):
                if method == 'getPalwFenceSchedule':
                    self.assertEqual(params, dict(view='fence-schedule', key=''))
                    clock = self.point['virtual'] + self.drift
                    doc = dict(kind='palwFenceSchedule', network='devnet-1', nowDaa=clock,
                               version=1, coinbaseSpendPolicy=self.policy)
                    return dict(available=True, found=True, nowDaa=clock, viewJson=canonical(doc).decode())
                return super().call(method, params)
        peer = Reader()
        peer.setUp()
        peer.point = point(5)
        peer.award['genesis'] = fixture.h(81).hex()
        peer.policy = dict(genesis=peer.award['genesis'], baseDaa=1, longDaa=0, withoutAnchorDaa=1)
        peer.drift = 0
        for i in (5, 6):
            peer.blocks[point(i)['sink']]['header'].update(powAlgoId=8, parentsByLevel=[point(i)['parents']])
        ids = list('abcdefgh')
        award = dict(peer.award, observers=ids)
        self.proof = dict(claim=award['claim'])
        fees = dict(provider=10, worker=12)
        summary = dict(selected=point(5), awardSha256=pin(award), fees=fees,
                       terminal=dict(servicePayments=peer.observe(), serviceAge=dict(policy=peer.policy)))
        self.original = canonical(summary)
        issue_once(self.path/'first-award.json', summary)
        issue_once(self.path/f"award-{award['claim']}.json", award)
        issue_once(self.path/'first-award-start.json', {})
        self.snap = dict(award=dict(sha256=pin(summary)), requests=1)
        peers = [deepcopy(peer) for _ in ids]
        fleet = Obj(ids=ids, peers=peers, epochs=[0]*8, source_turns=True,
                    _all=lambda fn: [fn(p) for p in peers], fleet=lambda synced: peers[0].point)
        rounds = Obj(point=point(5), fleet=fleet, generation=dict(generation=1), directory=self.path,
                     committee=committee(point(5)))
        plan = dict(observation=scope.AWARD, roles=dict(originalWindowBounds={'generation0':0}),
                    jobs=[dict(slot=0, producer=6, supplier=4)])
        owner = Obj(count=1, total=fees, reserved=dict(worker=0, provider=0), pending={}, plan=plan,
                    observer=Obj(continuous=True), rounds=rounds)
        pair = Obj(awards={1:award}, cuts={1:Obj(attempted={'Award'})}, f=fleet,
                   source=None, pending={}, failed=False, first_final_receipt=dict(acceptingBlock=point(3)['sink']),
                   jobs={1:Obj(done={'Final':point(3)['parent']})})
        cuts = Obj(owner=owner, f=fleet, pair=pair, guard=lambda:None, complete=True, first=1,
                   award_start=(point(3), {}), award_start_pin=pin({}), initial_window=True)
        self.steps = 0
        self.deadline = 200
        self.after_step = lambda _i, _peers: None
        def step(tick):
            self.steps += 1
            self.assertTrue(self.drive.delivery_only)
            i = 5 + self.steps
            for p in peers:
                if i > 6:
                    p.add(i)
                    p.blocks[point(i)['sink']]['header'].update(powAlgoId=8, parentsByLevel=[point(i)['parents']])
                    p.settlement['sinkDaa'] = i
                p.point = point(i)
            self.after_step(i, peers)
            rounds.point, rounds.committee = peers[0].point, committee(peers[0].point)
            rounds.committee['currentGeneration']['roleDeadlineExclusiveDaa'] = self.deadline
            issue_once(self.path/f'view-{i}.json', dict(row=rounds.point, view=rounds.committee))
        pace = Obj(before=lambda *args:None, opening_limit=lambda n:0)
        self.drive = Obj(path=self.path, cuts=cuts, fleet=fleet, rounds=rounds, pending=None,
                         guard=lambda:None, step=step, incomplete=False,
                         delivery_clock=(None, pace, time.monotonic()+60))

    def follow(self):
        self.snap['serviceDelivery'] = delivery.follow(self.drive, self.snap, read_raw=Path.read_bytes)
        return self.snap['serviceDelivery']

    def audit(self):
        delivery.audit_delivery(self.path, self.proof, self.snap, read_raw=Path.read_bytes)

    def test_one_extra_child_and_offline_audit(self):
        row = self.follow()
        self.assertEqual(self.steps, 1)
        self.assertTrue(row['allocatedOutputsPresent'] and row['allocatedOutputsCovered'])
        self.assertEqual(row['bftHeldSompi'], 5)
        self.assertFalse(row['settlementVerified'] or row['signingAuthorized'])
        self.assertEqual((self.path/'first-award.json').read_bytes(), self.original)
        self.drive.fleet._all = None
        self.audit()
        with self.assertRaisesRegex(ValueError, 'repeated'):
            self.follow()

    def test_present_but_outside_frontier(self):
        for peer in self.drive.fleet.peers:
            peer.settlement.update(settled=False, safeFrontierBlueScore=5, safeFrontierDaa=5)
        row = self.follow()
        self.assertTrue(row['allocatedOutputsPresent'])
        self.assertFalse(row['allocatedOutputsCovered'])
        self.audit()

    def test_missing_utxo(self):
        for peer in self.drive.fleet.peers:
            peer.utxo = dict(present=False, outpoint=peer.outpoint)
        row = self.follow()
        self.assertFalse(row['allocatedOutputsPresent'] or row['allocatedOutputsCovered'])
        self.audit()

    def test_seven_of_eight(self):
        self.drive.fleet.peers[-1].settlement.update(settled=False)
        with self.assertRaisesRegex(ValueError, 'different service delivery'):
            self.follow()
        self.assertFalse((self.path/delivery.FILE).exists())

    def test_stale(self):
        self.drive.fleet.peers[-1].settlement.update(sinkDaa=5)
        with self.assertRaisesRegex(ValueError, 'stale service settlement'):
            self.follow()

    def test_modified_replies_even_with_recomputed_archive_digest(self):
        key = self.follow()
        path = self.path/delivery.FILE
        original = decode(path.read_bytes())
        for which in ['extra', 'missing', 'wrong', 'utxo', 'duplicate', 'payment', 'promotion']:
            with self.subTest(which=which):
                row = deepcopy(original)
                calls = row['calls']
                if which == 'extra':
                    calls.append(calls[0])
                if which == 'missing':
                    calls.pop()
                if which == 'wrong':
                    calls[0][1]['hash'] = point(4)['sink']
                if which == 'utxo':
                    next(c for c in calls if c[0]=='getPalwAcceptanceReads')[2]['outpoints'][0]['amount'] = 77
                if which == 'duplicate':
                    page = next(c for c in calls if c[0]=='getVirtualChainFromBlock')[2]
                    ids = page['acceptedTransactionIds'][1]['acceptedTransactionIds']
                    ids.extend(ids[:])
                if which == 'payment':
                    row['result']['allocatedOutputsCovered'] = False
                key['settlementVerified'] = which == 'promotion'
                key['sha256'] = pin(row)
                path.write_bytes(canonical(row))
                with self.assertRaises(ValueError):
                    self.audit()

    def test_replaced_parent_view(self):
        self.follow()
        path = self.path/'view-6.json'
        row = decode(path.read_bytes())
        row['row']['parent'] = point(4)['sink']
        path.write_bytes(canonical(row))
        with self.assertRaisesRegex(ValueError, 'changed service view'):
            self.audit()

    def test_changed_initial_cut(self):
        (self.path/'first-award.json').write_bytes(b'{}')
        with self.assertRaisesRegex(ValueError, 'changed service basis'):
            self.follow()
        self.assertEqual(self.steps, 0)

    def test_new_request(self):
        self.drive.delivery_clock[1].before = lambda *args: setattr(self.drive.cuts.owner, 'count', 2)
        with self.assertRaisesRegex(ValueError, 'changed service observation'):
            self.follow()
        self.assertEqual(self.steps, 0)

    def test_new_batch(self):
        self.drive.delivery_only = True
        self.drive.fleet.pending = lambda p: {'transactionId':'late'}
        with self.assertRaisesRegex(ValueError, 'new carrier'):
            EdgeDrive.proposal(self.drive, point(5), paid=True)

    def test_expired_session(self):
        self.drive.delivery_clock = (None, None, 0)
        with self.assertRaisesRegex(ValueError, 'expired'):
            self.follow()
        self.assertEqual(self.steps, 0)

    def test_pooled_credit_in_second_batch(self):
        f = fixture
        peer = self.drive.fleet.peers[0]
        others = {i.to_bytes(64, 'big'):(f.h(i),1) for i in range(16)}
        peer.add(4, book={**others, peer.k:(f.h(22),7)}, outputs=[f.output(i,1) for i in range(8)])
        carry = {peer.k:(f.h(22),12)}
        peer.add(5, book={**dict(list(others.items())[8:]), **carry},
                 outputs=[f.output(i,1) for i in range(8,16)])
        peer.add(6, book=carry, outputs=[f.output(22,12)])
        peer.add(7)
        for i in (5,6,7):
            peer.blocks[point(i)['sink']]['header'].update(powAlgoId=8, parentsByLevel=[point(i)['parents']])
        peer.award['root'] = peer.blocks[point(6)['sink']]['header']['palwStateRoot']
        summary = dict(selected=point(5), terminal=dict(servicePayments=peer.observe(), serviceAge=dict(policy=peer.policy)))
        self.assertEqual(delivery.schedule(peer, summary), 2)
        peer.point = point(7)
        peer.outpoint = peer.blocks[point(6)['sink']]['verboseData']['transactionIds'][0] + ':0'
        peer.utxo.update(outpoint=peer.outpoint, amount=12, blockDaaScore=7)
        def read(method, params):
            if method == 'getPalwSettlement':
                self.assertEqual(params, dict(daaScore=7))
                return dict(peer.settlement, sinkDaa=7, daaScore=7, settled=False)
            return peer.call(method, params)
        calls = []
        children = [point(6), point(7)]
        result = delivery.observe(delivery.Reads(Obj(call=read), calls), summary, peer.award, children)
        self.assertEqual(result, delivery.observe(delivery.Reads(None, decode(canonical(calls))),
                                                  summary, peer.award, children))
        coin = result['outputs'][peer.outpoint]
        self.assertEqual((coin['value'], coin['creditSompi'], coin['carriedSompi']), (12, 5, 7))
        self.assertEqual(coin['acceptingBlock'], point(7)['sink'])
        self.assertTrue(result['allocatedOutputsPresent'])
        self.assertFalse(result['allocatedOutputsCovered'])
        summary['terminal']['servicePayments']['awaitingAcceptance'][0]['creditSompi'] = 12
        with self.assertRaisesRegex(ValueError, 'pooled service balance'):
            delivery.schedule(peer, summary)

    def configure_age(self, base, fallback):
        summary = decode(self.original)
        policy = summary['terminal']['serviceAge']['policy']
        policy.update(baseDaa=base, longDaa=fallback, withoutAnchorDaa=max(base, fallback))
        for peer in self.drive.fleet.peers:
            peer.policy = deepcopy(policy)
        self.snap['award']['sha256'] = pin(summary)
        self.original = canonical(summary)
        (self.path/'first-award.json').write_bytes(self.original)

    def test_age_from_acceptance_not_carrier_or_frontier(self):
        self.configure_age(2, 4)
        row = self.follow()
        self.assertEqual(self.steps, 4)
        self.assertEqual(row['selected'], point(6)['sink'])
        self.assertTrue(row['allocatedOutputsCovered'])
        delivered = decode((self.path/delivery.FILE).read_bytes())['result']['age']
        self.assertEqual(delivered['virtualDaa'], 7)
        self.assertFalse(delivered['allPresentAndOldEnough'])
        self.assertEqual(delivered['latestDaa'], 10)
        final = row['age']
        self.assertEqual(final['selected'], point(9)['sink'])
        self.assertEqual(final['virtualDaa'], 10)
        self.assertTrue(final['allPresentAndOldEnough'])
        self.assertFalse(final['settlementVerified'] or final['signingAuthorized'])
        self.assertEqual(self.drive.cuts.owner.count, 1)
        self.assertEqual((self.path/'first-award.json').read_bytes(), self.original)
        self.audit()

    def test_base_dominates_and_frontier_lags(self):
        self.configure_age(3, 1)
        for peer in self.drive.fleet.peers:
            peer.settlement.update(settled=False, safeFrontierDaa=5, safeFrontierBlueScore=5)
        age = self.follow()['age']
        self.assertEqual(self.steps, 3)
        self.assertEqual(age['virtualDaa'], 9)
        self.assertTrue(age['allPresentAndOldEnough'])
        self.assertFalse(age['allocatedOutputsCovered'])
        self.audit()

    def test_zero_age_wait_when_already_old_enough(self):
        age = self.follow()['age']
        self.assertEqual(self.steps, 1)
        self.assertEqual(age['latestDaa'], age['virtualDaa'])
        self.assertTrue(age['allPresentAndOldEnough'])
        self.audit()

    def test_no_advance_into_exclusive_role_deadline(self):
        self.configure_age(4, 0)
        self.deadline = 10
        age = self.follow()['age']
        self.assertEqual(age['state'], 'outside-first-role')
        self.assertEqual(self.steps, 1)
        self.assertFalse(age['allPresentAndOldEnough'])
        self.audit()

    def test_daa_can_stay_flat_at_an_intermediate_heartbeat(self):
        self.configure_age(3, 0)
        def pause(i, peers):
            if i == 7:
                for peer in peers:
                    peer.point['virtual'] = 7
            if i == 8:
                for peer in peers:
                    peer.point.update(daa=7, virtual=8)
                    peer.blocks[point(i)['sink']]['header']['daaScore'] = 7
            if i == 9:
                for peer in peers:
                    peer.point.update(daa=8, virtual=9)
                    peer.blocks[point(i)['sink']]['header']['daaScore'] = 8
                    peer.settlement.update(sinkDaa=8)
        self.after_step = pause
        age = self.follow()['age']
        self.assertEqual(self.steps, 4)
        self.assertEqual(age['virtualDaa'], 9)
        self.audit()

    def test_missing_payment_during_wait_does_not_count(self):
        self.configure_age(2, 0)
        def spent(i, peers):
            if i == 7:
                for peer in peers:
                    peer.utxo = dict(present=False, outpoint=peer.outpoint)
        self.after_step = spent
        row = self.follow()
        self.assertTrue(row['allocatedOutputsPresent'])
        self.assertFalse(row['age']['allPresentAndOldEnough'] or row['age']['allocatedOutputsCovered'])
        self.audit()

    def test_policy_replaced_during_wait(self):
        self.configure_age(3, 0)
        def swap(i, peers):
            if i == 7:
                for peer in peers:
                    peer.policy.update(baseDaa=1, withoutAnchorDaa=1)
        self.after_step = swap
        with self.assertRaisesRegex(ValueError, 'changed service age policy'):
            self.follow()
        self.assertTrue((self.path/delivery.FILE).is_file())
        self.assertFalse((self.path/'first-service-age.json').exists())

    def test_one_age_observer_drift(self):
        self.configure_age(2, 0)
        self.after_step = lambda i, peers: setattr(peers[-1], 'drift', int(i == 7))
        with self.assertRaisesRegex(ValueError, 'stale coinbase clock'):
            self.follow()

    def test_late_charge_during_age_wait(self):
        self.configure_age(3, 0)
        def charge(i, peers):
            if i == 7:
                self.drive.cuts.owner.total['worker'] += 1
        self.after_step = charge
        with self.assertRaisesRegex(ValueError, 'changed service observation'):
            self.follow()
        self.assertTrue((self.path/delivery.FILE).is_file())

    def test_changed_age_record_with_recomputed_pin(self):
        self.configure_age(3, 0)
        key = self.follow()['age']
        path = self.path/'first-service-age.json'
        original = decode(path.read_bytes())
        for which in ('extra', 'clock', 'omit', 'promote', 'deadline', 'foreign'):
            with self.subTest(which=which):
                record = deepcopy(original)
                if which == 'extra':
                    record['calls'].append(record['calls'][0])
                if which == 'clock':
                    record['calls'][-1][2]['nowDaa'] -= 1
                if which == 'omit':
                    record['children'].pop()
                if which == 'promote':
                    record['result']['age']['settlementVerified'] = True
                if which == 'deadline':
                    record['deadline'] += 1
                if which == 'foreign':
                    record['deliverySha256'] = '00'*32
                key['sha256'] = pin(record)
                path.write_bytes(canonical(record))
                with self.assertRaises(ValueError):
                    self.audit()

    def test_invalid_age_policy_or_overflow(self):
        peer = self.drive.fleet.peers[0]
        peer.point = point(6)
        payment = peer.observe()
        for changes in (dict(genesis=point(7)['sink']), dict(longDaa=True), dict(baseDaa=0),
                        dict(longDaa=2), dict(withoutAnchorDaa=2), dict(baseDaa=1<<64),
                        dict(longDaa=2**64-1, withoutAnchorDaa=2**64-1)):
            with self.subTest(changes=changes), mock.patch.dict(peer.policy, changes), self.assertRaises(ValueError):
                delivery.services.coinbase_age(peer, peer.point, peer.award['genesis'], payment)

    def test_same_tip_cannot_move_a_frontier_that_still_does_not_cover(self):
        for peer in self.drive.fleet.peers:
            peer.settlement.update(settled=False, safeFrontierBlueScore=2, safeFrontierDaa=2)
        original = delivery.issue_once
        def shift(path, row):
            original(path, row)
            for peer in self.drive.fleet.peers:
                peer.settlement.update(safeFrontierBlueScore=3, safeFrontierDaa=3)
        with mock.patch.object(delivery, 'issue_once', shift), self.assertRaisesRegex(ValueError, 'same-tip'):
            self.follow()
