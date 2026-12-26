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
        self.plan = dict(rounds={kind: dict(releaseFromDaa=200, vssAndFreezeBlue=[x+10*i for x in (100, 110, 120, 130, 140, 170)])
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

    def test_reviewed_funding_model_and_paid_original_through_child(self):
        for tag in ('WALLET01', 'MODEL001', 'FOW1FN01'):
            with self.subTest(tag=tag):
                fixture = batches.TrialFleet()
                self.addCleanup(fixture.doCleanups)
                fixture.setUp()
                fleet, module = fixture.fleet, batches.batch
                tx = batches.transaction(3, tag='MAD2QC03' if tag == 'MODEL001' else tag)
                if tag == 'WALLET01':
                    tx.update(payload='', subnetworkId='00'*20, outputs=tx['outputs']*2)
                tid = module.carrier.transaction_hash(tx, identifier=True)
                signed = module.carrier.transaction_hash(tx)
                tx['verboseData'] = dict(transactionId=tid, hash=signed)
                original = dict(transactionId=tid, signedHash=signed, inputs=module.progress.inputs(tx), tag=tag)
                for peer in fixture.nodes:
                    peer.pool = [dict(is_orphan=False, fee=1, transaction=deepcopy(tx))]
                with self.assertRaises(ValueError):
                    fleet.pending(fixture.before)
                fleet.transaction = lambda t: original.copy()
                fleet.pool_transaction = lambda t: dict(original, signedHash='ee'*64)
                with self.assertRaises(ValueError):
                    fleet.pending(fixture.before)
                fleet.pool_transaction = fleet.transaction
                request = fleet.pending(fixture.before)
                point = fixture.child([tx])
                body = dict(block=fixture.blocks[point['sink']], selected=point)
                child = fixture.child([])
                receipts = fleet.receipts(fixture.before, point, request, child)
                with self.assertRaises(ValueError):
                    rounds.accepted_records(body, receipts, child)
                records = rounds.accepted_records(body, receipts, child, transaction=fleet.transaction)
                self.assertEqual([(k, r['txid']) for k, r in records], [(tag, tid)])
                with self.assertRaises(ValueError):
                    rounds.accepted_records(body, receipts, child, transaction=lambda t: dict(original, inputs=[]))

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
        for bad in (dict(acceptingBlock=point['sink']), dict(signedHash='11'*64), dict(sources=[]),
                    dict(acceptedRoot='11'*64), dict(acceptedCount=len(rows)), dict(acceptedCount=True)):
            with patch.dict(receipts['transactions'][0]['receipt'], bad), self.assertRaises(ValueError):
                rounds.accepted_records(body, receipts, child)
        with patch.dict(receipts, notIncluded=[rows[0][1]['txid']]), self.assertRaises(ValueError):
            rounds.accepted_records(body, receipts, child)
        with patch.dict(receipts['transactions'][0], state='NotIncluded'), self.assertRaises(ValueError):
            rounds.accepted_records(body, receipts, child)

    def test_generation_change_uses_the_accepted_opening_and_frozen_predecessor(self):
        self.exercise_handover(False)

    def test_only_confirmed_opening_installs_a_sponsor(self):
        self.exercise_handover(True)

    def mock_handover_reads(self):
        self.fleet.peers = [object()] * 8
        return self.enterContext(patch.object(rounds, 'recheck_handover'))

    def exercise_handover(self, sponsored):
        reread = self.mock_handover_reads()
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
        session = None
        installed = []
        if sponsored:
            self.fleet.after['tb1Generation'] = dict(rules=dict(edge_commitments=['test']))
            def accept(point, committee, frozen, proposal):
                self.assertEqual(frozen['currentGeneration'],prior)
                self.assertEqual(committee['currentGeneration'],sample.generation)
                self.assertEqual(point['parent'],start['selectedBlock'])
                installed.append(point['sink'])
                return dict(parent=point['sink'])
            session = SimpleNamespace(fleet=self.fleet,manifest=sample.manifest,accepted=accept)
        capture = rounds.RoundCapture(self.fleet, self.tmp, sample.manifest, self.plan, base,
                                      dict(currentGeneration=first, selectedTip=base['sink']),successor_session=session)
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
        reread.assert_called_once()
        while capture.point['blue'] < start['blue']-1:
            push(dict(prior, stage='RecheckSuccessorStart'))
        bad = deepcopy(sample.generation)
        bad['assignment'] = 'ff'*64
        with self.assertRaises(ValueError):
            push(bad)
        push(sample.generation)
        self.assertFalse((self.tmp/'generation-2-start.json').exists())
        self.assertEqual(installed,[])
        push(sample.generation, ('TB1CHO01', start))
        if sponsored:
            self.assertEqual(installed,[capture.point['sink']])
            self.assertEqual(self.fleet.edge_expected,dict(parent=capture.point['sink']))
        report = rounds.document(self.tmp/'generation-2-start.json')
        self.assertEqual(report['proposal'], sample.proposal())
        self.assertEqual(report['records'], records)
        self.assertEqual(capture.ready, {})
        self.assertEqual(capture.records, [])

    def test_selected_exec_clock_requires_exact_parent_and_unanimous_due(self):
        point = dict(sink='11'*64, parent='22'*64, blue=151, daa=70, virtual=71)
        assignment, joint = '33'*64, '44'*64
        self.fleet.edge_booked = assignment
        current = self.fleet.edge_current = dict(generation=5, assignment=assignment)
        capture = SimpleNamespace(point=point, fleet=self.fleet, generation=current, predecessor=None,
                                  joint_assignment=assignment, joint_block=joint,
                                  proposal=dict(rounds=dict(EXEC=dict(releaseFromDaa=72,
                                                vssAndFreezeBlue=[1,2,3,4,5,153]))))
        row = dict(tip=point['sink'], source=point['parent'], tip_daa=70, preparation=joint,
                   assignment=assignment, qualification='55'*64, blue=156, daa=71, due=True)
        rows = [row]*8
        self.fleet.fleet = lambda synced: point
        self.fleet._all = lambda read: [read(i) for i in range(8)]
        def rpc(i, view, key):
            self.assertEqual((view,key), ('tb1-selected-exec-clock',point['sink']+'/'+joint))
            return rows[i]
        def clock():
            return rounds.RoundCapture.selected_exec_clock(capture,point)
        with patch.object(rounds, 'read_view', side_effect=rpc):
            self.assertTrue(clock()['due'])
            with patch.dict(row, due=False):
                self.assertFalse(clock()['due'])
            for bad in (dict(blue=152), dict(source=joint), dict(tip_daa=71), dict(daa=72),
                        dict(due=1), dict(preparation=point['sink']), dict(assignment=joint)):
                with patch.dict(row,bad), self.assertRaises(ValueError):
                    clock()
            rows[-1] = dict(row,due=1)
            with self.assertRaises(ValueError):
                clock()
            capture.joint_block = None
            with self.assertRaises(ValueError):
                clock()

    def test_panel_selected_clock_needs_accepted_close_and_native_floor(self):
        point = dict(sink='12'*64, parent='22'*64, blue=161, daa=76, virtual=77)
        assignment, close = '33'*64, '55'*64
        self.fleet.edge_booked = assignment
        current = self.fleet.edge_current = dict(generation=6, assignment=assignment)
        capture = SimpleNamespace(point=point, fleet=self.fleet, generation=current, predecessor=None,
                                  joint_assignment=assignment, joint_block='44'*64,
                                  proposal=dict(rounds=dict(PANEL=dict(releaseFromDaa=78,
                                                vssAndFreezeBlue=[1,2,3,4,5,160]))))
        edge = dict(blue=169, floor=160, daa=77, due=True)
        row = dict(tip=point['sink'], tip_daa=76, close=close, committed_root='66'*64, policy='77'*64,
                   assignments=None, review_daa=77, edge=edge, target_blue=169)
        self.fleet.fleet = lambda synced: point
        self.fleet._all = lambda read: [read(i) for i in range(8)]
        def rpc(i, view, key):
            self.assertEqual((view,key), ('tb1-common-panel-intake',point['sink']+'/'+close+'/77'))
            return row
        def clock():
            return rounds.RoundCapture.selected_panel_clock(capture,point,close)
        with patch.object(rounds, 'read_view', side_effect=rpc):
            self.assertTrue(clock()['due'])
            with patch.dict(edge,due=False), patch.dict(row,target_blue=160):
                self.assertFalse(clock()['due'])
            for bad in (dict(edge=None), dict(review_daa=76), dict(close=point['sink']),
                        dict(target_blue=160), dict(edge=dict(edge,floor=159)), dict(assignments=[])):
                with patch.dict(row,bad), self.assertRaises(ValueError):
                    clock()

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
        self.assertEqual((capture.joint_assignment,capture.joint_block),(joint['plan'],joint['block']))
        self.assertEqual(rounds.document(self.tmp/'generation-1-joint.json')['joint'], joint)

    def test_certificate_receipt_at_the_service_boundary_keeps_the_parent_committee(self):
        self.mock_handover_reads()
        for immediate in (True, False):
            with self.subTest(immediate=immediate):
                directory = self.tmp / str(immediate)
                directory.mkdir()
                sample = duties.SuccessorTest()
                sample.setUp()
                self.fleet.after.update(sample.installed)
                self.fleet.after['build']['privateIntegrationClock'] = True
                records = sample.history['records']
                cert, start = records[-2:]
                cert.update(blue=1017, daa=508)
                start.update(blue=1018 if immediate else 1019, daa=509)
                prior = sample.history['predecessor']
                prior.update(keysRegistered=4, roleDeadlineExclusiveDaa=509)
                prior['successor']['certificateBlock'] = cert['selectedBlock']
                base = dict(sink=cert['selectedBlock'], blue=1017, daa=508, transactions=2)

                def view(point, current):
                    return dict(currentGeneration=current, selectedTip=point['sink'],
                                selectedTipBlueScore=point['blue'], nowDaa=point['daa'])

                before = view(base, prior)
                capture = rounds.RoundCapture(self.fleet, directory, sample.manifest, self.plan, base, before)
                # Each previously accepted key came in its own block, in arbitrary seat order.
                records[0]['payload'], records[3]['payload'] = records[3]['payload'], records[0]['payload']
                capture.records = records[:4]
                path = directory/'generation-1-certified.json'
                self.assertFalse(path.exists())
                first = dict(parent=base['sink'], blue=1018, daa=509, transactions=2 if immediate else 1,
                             sink=start['selectedBlock'] if immediate else 'ab'*64)
                current = sample.generation if immediate else dict(prior, stage='RecheckSuccessorStart')
                with self.assertRaisesRegex(ValueError, 'non-contiguous'):
                    capture.observe(first, view(first, current), None)
                self.assertFalse(path.exists())
                with patch.object(rounds, 'document', return_value=dict(selected=base)), patch.object(
                        rounds, 'accepted_records', return_value=[('TB1HCR01', cert)]):
                    capture.observe(first, view(first, current), {})
                saved = rounds.document(path)
                self.assertEqual((saved['selected'], saved['committee'], saved['acceptedAt']), (base, before, first))
                opening = first
                if not immediate:
                    opening = dict(parent=first['sink'], blue=1019, daa=509, transactions=2, sink=start['selectedBlock'])
                    capture.observe(opening, view(opening, sample.generation), None)
                self.assertFalse((directory/'generation-2-start.json').exists())
                child = dict(parent=opening['sink'], blue=opening['blue']+1, daa=510, transactions=1, sink='ac'*64)
                with patch.object(rounds, 'document', return_value=dict(selected=opening)), patch.object(
                        rounds, 'accepted_records', return_value=[('TB1CHO01', start)]):
                    capture.observe(child, view(child, sample.generation), {})
                self.assertEqual(rounds.document(directory/'generation-2-start.json')['proposal'], sample.proposal())


class HandoverReadback(TestCase):
    def setUp(self):
        self.parent, self.child = '11'*64, '22'*64
        self.block = dict(header=dict(hash=self.parent, bits=321),
                          verboseData=dict(hash=self.parent, isChainBlock=True,
                                           difficulty=0.25, childrenHashes=[], selectedParentHash='33'*64),
                          transactions=[dict(signature='01'), dict(signature='02')], evmPayload='00')
        self.later = deepcopy(self.block)
        self.later['verboseData'].pop('difficulty')
        self.later['verboseData']['childrenHashes'] = ['44'*64, self.child]

    def test_tip_and_history_keep_identical_consensus_data(self):
        body = dict(block=self.block, selected=dict(sink=self.parent))
        point = dict(parent=self.parent, sink=self.child)
        before = deepcopy((body, self.later))
        with patch('testnet12_tb1_ledger_capture._read', return_value=self.later) as read:
            peer = object()
            rounds.recheck_handover(peer, body, point)
            read.assert_called_once_with(peer, self.parent)
        self.assertEqual(before, (body, self.later))
        self.later['verboseData']['childrenHashes'] = []
        rounds.check_handover_body(self.block, self.later, self.parent, self.child)

    def test_changed_contents_or_selection_fail(self):
        for change in (lambda b: b['header'].update(bits=320),
                       lambda b: b['transactions'].reverse(),
                       lambda b: b['transactions'][1].update(signature='03'),
                       lambda b: b.update(evmPayload='01'),
                       lambda b: b['verboseData'].update(isChainBlock=False),
                       lambda b: b['verboseData'].update(selectedParentHash=self.child),
                       lambda b: b['verboseData'].update(hash=self.child)):
            changed = deepcopy(self.later)
            change(changed)
            with self.assertRaises(ValueError):
                rounds.check_handover_body(self.block, changed, self.parent, self.child)

    def test_invalid_later_index_fails(self):
        for children in (None, [self.child]*2, [self.parent], ['cc'*64], ['bad']):
            self.later['verboseData']['childrenHashes'] = children
            with self.assertRaises(ValueError):
                rounds.check_handover_body(self.block, self.later, self.parent, self.child)
