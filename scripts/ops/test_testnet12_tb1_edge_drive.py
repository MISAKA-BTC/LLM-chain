import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

import testnet12_tb1_edge_drive as drive


class DriveTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        d = self.drive = drive.EdgeDrive.__new__(drive.EdgeDrive)
        d.path = Path(tmp.name).resolve()
        d.permit = d.path/'permit'
        d.incomplete = d.failed = d.finished = False
        d.steps = 0
        d.guard = Mock()
        d.fleet = Mock()
        d.cuts = None
        d.treasury = {'prior':1}
        d.check_money = Mock()
        d.attach = Mock()
        d.prep = Mock()
        self.old = dict(sink='a',blue=12,transactions=2)
        self.child = dict(sink='b',parent='a',blue=14,transactions=1)
        self.view = dict(currentGeneration=dict(generation=1))
        d.committee = Mock(return_value=self.view)
        d.rounds = Mock(point=self.old,committee=self.view,generation=self.view['currentGeneration'])
        d.prep.lane.active = dict(block=self.old)
        d.pending = ({},self.old,{'transactionId':'id'},{'new':1})
        d.fleet.receipts.return_value = {'transactions':[]}
        clock = patch.object(drive,'check_generation_clock')
        clock.start()
        self.addCleanup(clock.stop)
        advance = patch.object(drive,'advance_pass',return_value=(self.child,None))
        self.advance = advance.start()
        self.addCleanup(advance.stop)

    def test_setup_accepted_before_attach(self):
        d = self.drive
        order = []
        d.rounds.observe.side_effect = lambda *_: order.append('round')
        d.prep.accept.side_effect = lambda *_: order.append('setup') or True
        d.check_money.side_effect = lambda *_: order.append(d.treasury)
        d.attach.side_effect = lambda *_: order.append('attach')
        d.step(None)
        self.assertEqual(order,['round','setup',{'new':1},'attach'])
        self.assertIsNone(d.pending)
        self.assertEqual(drive.progress.document(d.path/'receipts-12.json'),{'transactions':[]})

    def test_only_completed_step_includes_receipt_and_both_guards(self):
        from testnet12_tb1_edge_runtime import DrivePace
        d = self.drive
        d.pace_report = DrivePace(0, 7165, None)
        with patch.object(drive, 'time') as clock:
            clock.monotonic_ns.side_effect = [1, 2, 4, 7, 11, 16, 22, 29]
            d.step(None)
        self.assertEqual(d.guard.call_count, 2)
        self.assertEqual(d.pace_report.steps_by_kind, {
            'quiet+receipt': dict(count=1, precheckNs=1, advanceNs=2, recordNs=3,
                                  receiptNs=4, committeeNs=5, followNs=6, finishNs=7)})

    def test_late_stop_excludes_unfinished_step(self):
        d = self.drive
        d.pace_report = Mock()
        d.guard.side_effect = [None, ValueError('closed')]
        with self.assertRaisesRegex(ValueError, 'closed'):
            d.step(None)
        self.assertTrue(d.failed)
        self.assertEqual(d.steps, 0)
        d.pace_report.completed_step.assert_not_called()

    def test_rejected_receipt_seals_pass(self):
        d = self.drive
        d.rounds.observe.side_effect = ValueError('receipt')
        with self.assertRaisesRegex(ValueError,'receipt'):
            d.step(None)
        with self.assertRaisesRegex(ValueError,'closed drive'):
            d.step(None)
        self.advance.assert_called_once()
        self.assertEqual(d.treasury,{'prior':1})
        d.prep.accept.assert_not_called()

    def test_wrong_child_refuses_receipt(self):
        self.child['parent'] = 'x'
        with self.assertRaises(ValueError):
            self.drive.step(None)
        self.drive.fleet.receipts.assert_not_called()

    def test_empty_children_retained_until_worker_bind(self):
        d = self.drive
        d.pending = None
        self.old['transactions'] = 1
        d.cuts, d.horizon = Mock(), Mock()
        d.cuts.first, d.cuts.pair = 5, None
        d.steps = 1
        for blue, generation, bound, expected in [(14,4,False,False), (17,5,False,True),
                                                   (18,5,False,True), (21,5,True,False)]:
            d.cuts.pair = object() if bound else None
            self.view['currentGeneration']['generation'] = generation
            child = dict(self.child, blue=blue, parent=d.rounds.point['sink'], sink=str(blue))
            d.cuts.advance.return_value = child,None
            d.step(None)
            path = d.path/f'view-{blue}.json'
            self.assertEqual(path.exists(),expected)
            if expected:
                self.assertEqual(drive.progress.document(path),dict(row=child,view=self.view))
            d.rounds.point = child

    def test_store_first_receipt_before_seventh(self):
        d = self.drive
        d.pending = (*d.pending[:3],None)
        d.cuts,d.horizon = Mock(),Mock()
        d.cuts.advance.return_value = self.child,None
        event = dict(acceptingBlock=self.child['sink'],claim='aa'*64,generation=1)
        d.cuts.pair.first_final_receipt = event
        d.fleet.after = dict(genesis='bb'*64)
        d.horizon.observe.return_value = True
        with patch('testnet12_tb1_producer_snapshot.observe',return_value={'allStable':False}) as probe:
            d.step(None)
        probe.assert_called_once_with(d.fleet,self.child)
        self.assertEqual(drive.progress.document(d.path/'first-final-producers.json'),{'allStable':False})
        self.assertEqual(drive.progress.document(d.path/'first-final-receipt.json'),
                         dict(event,genesis='bb'*64))
        self.assertFalse((d.path/'seventh.json').exists())

    def test_paid_horizon_failure_persists(self):
        d = self.drive
        d.pending = (*d.pending[:3],None)
        d.cuts,d.horizon = Mock(),Mock()
        d.cuts.advance.return_value = self.child,None
        d.cuts.pair.first_final_receipt = None
        d.horizon.observe.return_value = False
        d.step(None)
        self.assertTrue(d.incomplete)
        d.cuts.accepted.assert_called_once_with(self.old,self.child,{'transactions':[]})
        d.prep.accept.assert_not_called()

    def test_sponsor_separate_from_resident(self):
        d = self.drive
        d.fleet.inclusion.return_value = {}
        d.fleet.peers = [Mock()]
        d.balances = Mock()
        d.balances.inspect.return_value = dict(tag='TB1EBK01',sponsor=1)
        with patch.object(drive.progress,'block',return_value={'transactions':[{},{}]}),patch.object(drive,'reviewed'):
            d.record(self.old,self.child,{})
        d.prep.originals.confirm.assert_not_called()

    def test_seventh_requires_complete_receipts(self):
        d = self.drive
        d.rounds.generation = {'generation':7}
        d.pending = None
        d.seventh = False
        d.cuts = Mock(complete=True)
        d.balances = Mock()
        d.finish = Mock()
        d.horizon = Mock()
        d.horizon.receipts_complete.return_value = False
        d.prep.role_owners = d.balances.owners
        prep = d.prep
        del d.prep
        with self.assertRaisesRegex(ValueError,'incomplete paid'):
            d.run(prep=prep,stack=None,tick=None,pace=None,room=None,
                  deadline=drive.time.monotonic()+30,outer_guard=None,horizon_factory=None)
        d.finish.assert_not_called()

    def test_changed_paid_clock_or_signed_original(self):
        candidate = dict(isSynced=True,block=dict(header=dict(parentsByLevel=[['a']],blueScore=14,daaScore=8),
                                                  transactions=[{},{}]))
        before = dict(sink='a',blue=12,virtual=8)
        request = [dict(transactionId='tx',signedHash='original')]
        with patch.object(drive.progress.carrier,'transaction_hash',side_effect=['tx','original','tx','different']):
            self.assertEqual(drive.verify_template(candidate,before,request,(14,8)),{'tx':'original'})
            with self.assertRaisesRegex(ValueError,'candidate'):
                drive.verify_template(candidate,before,request,(13,8))
            with self.assertRaisesRegex(ValueError,'witness'):
                drive.verify_template(candidate,before,request,(14,8))


class ReadyEvidenceTests(unittest.TestCase):
    def setUp(self):
        self.evidence = drive.ReadyEvidence()
        self.round = 'ab'*64
        self.anchor = 'cd'*64
        self.scope = self.round,self.anchor
        self.lane = dict(round=self.round,phases=[None]*3+[dict(block=self.anchor),None])
        self.obs = ('tip','assignment',self.lane)

    def add(self,dealer,holder,root=1,state='Accepted'):
        from test_testnet12_tb1_trial_fleet import transaction
        tx = transaction(1,tag='TB1RDY03')
        payload = bytearray.fromhex(tx['payload'])
        payload[12:76] = bytes.fromhex(self.round)
        payload[76:84] = dealer.to_bytes(4,'big')+holder.to_bytes(4,'big')
        payload[84:148] = bytes([root])*64
        payload[148:212] = bytes.fromhex(self.anchor)
        tx['payload'] = payload.hex()
        row = dict(transactionId=drive.progress.carrier.transaction_hash(tx,identifier=True),
                   signedHash=drive.progress.carrier.transaction_hash(tx),state=state,receipt={'count':1})
        self.evidence.accept(dict(header=dict(hash='block'),transactions=[{},tx]),
                             dict(matchingSyncedPeers=8,includedBlock='block',transactions=[row]))

    def test_partial_one_wait_per_scope_and_no_wait_after_cut(self):
        for holder in range(4):
            for dealer in (0,1):
                self.add(dealer,holder)
        self.add(3,3)
        self.add(3,3)
        self.add(3,2,2)
        self.add(3,1,state='NotIncluded')
        self.assertEqual(self.evidence.counts(self.scope),[4,4,0,1])
        self.assertFalse(self.evidence.inspect(dict(sink='other'),self.obs,None))
        self.assertTrue(self.evidence.inspect(dict(sink='tip'),self.obs,None))
        self.assertFalse(self.evidence.inspect(dict(sink='tip'),self.obs,None))
        self.lane['phases'][4] = dict(block='cut')
        with tempfile.TemporaryDirectory() as tmp:
            for _ in range(2):
                self.assertFalse(self.evidence.inspect(dict(sink='tip'),self.obs,Path(tmp).resolve()))
            row=drive.progress.document(next(Path(tmp).resolve().glob('role-ready-*.json')))
            self.assertEqual(row['possibleDealers'],2)
            self.assertFalse(row['signingAuthorized'])

    def test_three_dealers_and_invalid_seats(self):
        for i in range(3):
            for j in range(3):
                self.add(i,j)
        self.assertFalse(self.evidence.inspect(dict(sink='tip'),self.obs,None))
        with self.assertRaisesRegex(ValueError,'invalid Ready slot'):
            self.add(4,0)


class ReadyCollectionTest(unittest.TestCase):
    def run_trace(self, observations, *, revoke=False, changed=False, samples=None):
        f=Mock()
        point=dict(sink='a')
        f.fleet.return_value=point
        initial=dict(transactionId='a',tag='TB1RDY03')
        batch=dict(transactionId='a',transactions=[initial])
        times=iter(observations)
        now=0
        def read():
            nonlocal now
            now,ids,hub=next(times)
            rows={k:dict(initial,transactionId=k) for k in ids}
            f.pending.return_value=dict(batch,transactions=[rows[k] for k in sorted(rows)])
            if changed:
                f.pending.return_value=batch
            return rows,set(),set(hub)
        f._observed.side_effect=read
        return drive.collect(f,point,batch,lambda:None,lambda:revoke and now>0,
                             clock=lambda:now,sleep=lambda _:None,samples=samples)

    def test_complete_before_cutoff_can_finish_quiet_check(self):
        samples=[]
        got=self.run_trace([(3,'a','a'),(6,'ab','ab'),(9,'ab','ab'),(9.5,'ab','ab')],samples=samples)
        self.assertEqual([r['transactionId'] for r in got['transactions']],['a','b'])
        self.assertEqual([s['growth'] for s in samples],[0,1,0,0])
        self.assertEqual(samples[-1]['elapsedMs'],9500)

    def test_late_arrival_or_late_hub_cannot_extend_cutoff(self):
        for trace in ([(9,'a','a')],[(6,'ab','ab'),(9,'abc','abc')],
                      [(6,'ab','a'),(9,'ab','ab')],[(6,'ab','ab'),(9,'ab','a')],
                      [(6,'ab','ab'),(12.5,'ab','ab')]):
            with self.subTest(trace=trace),self.assertRaises(TimeoutError):
                self.run_trace(trace)

    def test_guard_and_final_read_still_required(self):
        with self.assertRaisesRegex(ValueError,'outstanding permit'):
            self.run_trace([(6,'ab','ab')],revoke=True)
        with self.assertRaisesRegex(ValueError,'changed final'):
            self.run_trace([(6,'ab','ab'),(10,'ab','ab')],changed=True)
        with self.assertRaisesRegex(ValueError,'missing or changed'):
            self.run_trace([(6,'ab','ab'),(7,'a','a')])
