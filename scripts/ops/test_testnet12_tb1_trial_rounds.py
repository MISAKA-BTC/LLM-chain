"""Local eight-observer fixtures, no signing or network."""
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_tb1_isolated_publication as duties
import test_testnet12_tb1_trial_fleet as batches
import test_testnet12_tb1_trial_vss as vss
import testnet12_tb1_trial_rounds as rounds


class Observations(TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.fleet = SimpleNamespace(ids=list(map(str, range(8))), epochs=[0]*8,
                                     after=dict(network='devnet-1', genesis='aa'*64, build=dict(privateIntegrationClock=True)))
        self.gen = dict(generation=1, keysRegistered=4, assignment=vss.ASSIGNMENT, stage='AwaitingRoleFreeze')
        self.plan = dict(rounds={kind: dict(vssAndFreezeBlue=[x+10*i for x in (100, 110, 120, 130, 140, 170)])
                                 for i, kind in enumerate(rounds.publication.PURPOSES)})

    def test_each_ready_uses_the_first_child_not_the_cut_or_another_generation(self):
        for kind in rounds.publication.PURPOSES:
            data = vss.ready_view([4, 3, 3, 1], kind)
            point = dict(blue=data['blue']+1, sink=data['selected'])
            cuts = {v:int(k) for k, v in data['cuts'].items()}
            def call(method, args):
                self.assertEqual(method, 'getBlock')
                key = args['hash']
                return dict(block=dict(header=dict(hash=key, blueScore=cuts[key]),
                                       verboseData=dict(hash=key, isChainBlock=True)))
            self.fleet._all = lambda fn: [fn(SimpleNamespace(call=call, name=i)) for i in self.fleet.ids]
            self.fleet.fleet = lambda synced: point
            def inspect():
                return rounds.capture_ready(self.fleet, point, self.gen, self.plan, kind)
            with patch.object(rounds, 'read_view', lambda p, *args: data['views'][p.name]):
                result = inspect()
                self.assertEqual(result['report']['matchingPeers'], 8)
                self.assertEqual(result['report']['qualifiedDealers'], [0, 1, 2])
                with patch.dict(point, blue=data['blue']), self.assertRaises(ValueError):
                    inspect()
                with patch.dict(self.gen, assignment='df'*64), self.assertRaises(ValueError):
                    inspect()
                data['views']['7']['qualifiedDealers'] = []
                with self.assertRaises(ValueError):
                    inspect()

    def test_receipt_requires_the_specific_selected_child_and_signed_body(self):
        fixture = batches.TrialFleet()
        self.addCleanup(fixture.doCleanups)
        fixture.setUp()
        request = fixture.fleet.pending(fixture.before)
        point = fixture.child([batches.transaction(3), batches.transaction(4)])
        body = dict(block=fixture.blocks[point['sink']], selected=point)
        child = fixture.child([])
        receipts = fixture.fleet.receipts(fixture.before, point, request, child)
        rows = rounds.accepted_records(body, receipts, child)
        self.assertEqual([r[1]['txid'] for r in rows], receipts['included'])
        for bad in (dict(acceptingBlock=point['sink']), dict(signedHash='11'*64), dict(sources=[])):
            with patch.dict(receipts['transactions'][0]['receipt'], bad), self.assertRaises(ValueError):
                rounds.accepted_records(body, receipts, child)
        with patch.dict(receipts['transactions'][0], state='NotIncluded'), self.assertRaises(ValueError):
            rounds.accepted_records(body, receipts, child)

    def test_generation_change_uses_the_accepted_opening_and_frozen_predecessor(self):
        sample = duties.SuccessorTest()
        sample.setUp()
        self.fleet.after.update(sample.installed)
        self.fleet.after['build']['privateIntegrationClock'] = True
        records = sample.history['records']
        cert, start = records[-2:]
        prior = sample.history['predecessor']
        prior['successor']['certificateBlock'] = cert['selectedBlock']
        first = dict(prior, keysRegistered=4, stage='AwaitingCertificate')
        base = dict(sink=cert['selectedBlock'], blue=cert['blue'], transactions=2)
        capture = rounds.RoundCapture(self.fleet, self.tmp, sample.manifest, self.plan, base,
                                      dict(currentGeneration=first, selectedTip=base['sink']))
        capture.records = records[:4]
        def push(gen, payload=None):
            old = capture.point
            n = old['blue']+1
            point = dict(parent=old['sink'], blue=n, daa=n//2, sink=f'{n:0128x}', transactions=1)
            if n == start['blue']:
                point.update(sink=start['selectedBlock'], transactions=2)
            view = dict(currentGeneration=gen, selectedTip=point['sink'], selectedTipBlueScore=n, nowDaa=n//2)
            if payload is None:
                capture.observe(point, view, None)
            else:
                with patch.object(rounds, 'document', return_value=dict(selected=old)), patch.object(
                        rounds, 'accepted_records', return_value=[payload]):
                    capture.observe(point, view, {})
        push(prior, ('TB1HCR01', cert))
        while capture.point['blue'] < start['blue']-1:
            push(dict(prior, stage='RecheckSuccessorStart'))
        bad = deepcopy(sample.generation)
        bad['assignment'] = 'ff'*64
        with self.assertRaises(ValueError):
            push(bad)
        push(sample.generation)
        self.assertFalse((self.tmp/'generation-2-start.json').exists())
        push(sample.generation, ('TB1CHO01', start))
        report = rounds.document(self.tmp/'generation-2-start.json')
        self.assertEqual(report['proposal'], sample.proposal())
        self.assertEqual(report['records'], records)
        self.assertEqual(capture.ready, {})
        self.assertEqual(capture.records, [])

    def test_joint_binds_both_observations_and_all_eight_peers(self):
        point = dict(sink='ba'*64, blue=152)
        capture = rounds.RoundCapture(self.fleet, self.tmp, b'', self.plan, dict(sink='a0'*64),
                                      dict(currentGeneration=self.gen, selectedTip='a0'*64))
        self.plan['rounds']['EXEC']['releaseFromDaa'] = 200
        txid = 'b0'*64
        joint = dict(plan=self.gen['assignment'], block='cb'*64, parent='cc'*64)
        block = dict(header=dict(hash=joint['block'], blueScore=151, daaScore=120),
                     verboseData=dict(isChainBlock=True, hash=joint['block'], selectedParentHash=joint['parent'],
                                      transactionIds=[txid]),
                     transactions=[dict(subnetworkId='4b'+'00'*19, payload=b'TB1JRD02'.hex()+joint['plan'])])
        for purpose in ('EXEC', 'PANEL'):
            raw = vss.ready_view([4]*4, purpose)['views']['0']
            capture.ready[purpose] = raw
            joint[purpose.lower()] = dict(round=raw['roundRef'], cut=raw['readyCut'], holderMasks=[15]*4,
                                          ends=[['77'*64, '66'*64]]*4)
        replies = [dict(point=point['sink'], jointReady=joint) for _ in self.fleet.ids]
        self.fleet._all = lambda fn: replies
        self.fleet.fleet = lambda synced: point
        with patch.dict(joint['exec'], holderMasks=[7]*4), self.assertRaises(ValueError):
            capture.joint(self.gen, point, txid, block)
        with patch.dict(replies[-1], point='dd'*64), self.assertRaises(ValueError):
            capture.joint(self.gen, point, txid, block)
        capture.joint(self.gen, point, txid, block)
        self.assertEqual(rounds.document(self.tmp/'generation-1-joint.json')['joint'], joint)
