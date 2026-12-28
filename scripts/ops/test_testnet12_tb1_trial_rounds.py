"""Local eight-observer fixtures, no signing or network."""
from copy import deepcopy
from pathlib import Path
from hashlib import sha3_512
from struct import pack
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

    def test_restart_receipt_is_durable_before_sponsorship(self):
        receipt = dict(consumptionKey='ef'*64, generation=2, window='normal')
        with patch.object(rounds.restart, 'capture', return_value=receipt) as observe:
            self.exercise_handover(True, restart=True)
        observe.assert_called_once()
        _, prior, incoming, records, certified, start, point = observe.call_args.args
        self.assertEqual((prior['generation'], incoming['generation']), (1, 2))
        self.assertEqual(certified['parent'], records[-2]['selectedBlock'])
        self.assertEqual(point['parent'], start['sink'])
        saved = rounds.document(self.tmp/'generation-2-restart.json')
        self.assertEqual((saved['selected'], saved['receipt']), (point, receipt))

    def test_missing_proof_never_installs_sponsor_or_records_start(self):
        with patch.object(rounds.restart, 'capture', side_effect=ValueError('unavailable proof')), \
                self.assertRaisesRegex(ValueError, 'unavailable proof'):
            self.exercise_handover(True, restart=True)
        self.assertIsNone(self.fleet.edge_expected)
        self.assertFalse((self.tmp/'generation-2-start.json').exists())
        self.assertFalse((self.tmp/'generation-2-restart.json').exists())

    def exercise_handover(self, sponsored, *, restart=False):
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
            if restart:
                self.fleet.after['tb1Generation']['rules']['restart'] = dict(normal_until_offset=4, from_offset=8, until_offset=10)
            def accept(point, committee, frozen, proposal):
                self.assertEqual((self.tmp/'generation-2-restart.json').exists(), restart)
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


class SixStarts(TestCase):
    def setUp(self):
        self.path = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.fleet = SimpleNamespace(ids=list(map(str, range(8))), epochs=list(range(8)),
            after=dict(genesis=self.key(1), network='devnet-1', build=dict(privateIntegrationClock=True),
                       tb1Generation=dict(id=self.key(2), rules=dict(restart=dict(
                           normal_until_offset=3, from_offset=5, until_offset=9)))))
        self.capture = rounds.RoundCapture(self.fleet, self.path, b'',
            dict(rounds=dict(ROLE=dict(vssAndFreezeBlue=list(range(6)), releaseFromDaa=10))),
            dict(sink=self.key(10)), dict(selectedTip=self.key(10), currentGeneration=self.duty(1)))
        for n in range(2, 8):
            base = 100*n
            prior, incoming = self.duty(n-1), self.duty(n)
            start = incoming['startBlock']
            cert, accepted, child = (self.key(base+i) for i in (11, 12, 13))
            at = base + (5 if n == 5 else 0)
            prior.update(roleDeadlineExclusiveDaa=base-10, exchangeUntilExclusiveDaa=base)
            opening = b''.join(pack('<8Q', *range(base+i, base+i+6), base+70+i, base+78+i)+bytes(64)
                               for i in (10, 12, 14)) + pack('<QQ', 0, 100)
            schedule = sha3_512(b'MISAKA/TB1/common-role/rolling-schedule/v1'+opening).hexdigest()
            packet = b'TB1HCR01'+opening+bytes(4628*3)
            prior['successor'] = dict(assignment=incoming['assignment'], authority=incoming['authority'],
                serviceUntilExclusive=base+100, derivedSchedule=schedule,
                certificateBlock=cert, serviceFromDaa=base, commitment=self.key(2), keysRegistered=4)
            limits = dict(serviceFromDaa=base, serviceUntilExclusive=base+100, exchangeUntilExclusiveDaa=base,
                          offsets=[3,5,9], firstVssBlue=base+10, latestStartBlue=base+8, firstReleaseDaa=base+80,
                          schedule=schedule)
            self.capture.save(n-1, 'certified', dict(committee=dict(currentGeneration=prior), activationLimits=limits,
                acceptedAt=dict(sink=accepted, parent=cert, blue=base-2, daa=base-3)))
            self.point = dict(sink=child, parent=start, blue=base+11, daa=base+10)
            receipt = dict(boundaries=[dict(block=b, parentStateRoot=self.key(3)) for b in (cert, accepted, start, child)],
                generation=n, window='recovery' if n == 5 else 'normal', matchingPeers=8,
                authority=incoming['authority'], assignment=incoming['assignment'], consumptionKey=self.key(base+20),
                serviceFromDaa=base, normalUntilExclusive=base+3, recoveryFromDaa=base+5,
                recoveryUntilExclusive=base+9, certifiedAt=base-4, consumedAt=at, consumedBlock=start,
                signingAuthorized=False)
            receipt['activation'] = dict(blue=base+6, daa=at, phase=receipt['window'], elapsed=[],
                                         priorPending=False, clocksMatch=True)
            self.capture.save(n, 'restart', dict(selected=self.point, receipt=receipt))
            self.capture.start_keys.add(receipt['consumptionKey'])
            records = [dict() for _ in range(4)] + [dict(selectedBlock=cert, blue=base-4, daa=base-4, payload=packet.hex()),
                                                    dict(selectedBlock=start, blue=base+6, daa=at)]
            self.capture.records = records
            self.capture.save_start(n, self.point, dict(selectedTip=child, currentGeneration=incoming))

    @staticmethod
    def key(i):
        return f'{i:0128x}'

    def duty(self, n):
        return dict(generation=n, assignment=self.key(n*100+1), authority=self.key(n*100+2),
                    roleRound=self.key(n*100+3), startBlock=self.key(n*100+4), keysRegistered=4,
                    signingAuthorized=False)

    def check(self):
        c = self.capture
        return rounds.restart.six_starts(self.path, c.start_pins, self.fleet, c.start_origin, c.start_keys, self.point)

    def test_six_distinct_transitions_at_inclusion_not_acceptance_daa(self):
        result = self.check()
        stored = rounds.document(self.path/'generation-7-handover-chain.json')
        self.assertEqual(stored['summary'], result)
        self.assertEqual(stored['selected'], self.point)
        self.assertEqual(len(list(self.path.glob('*-handover-chain.json'))), 1)
        self.assertEqual([r['generation'] for r in result['acceptedTransitions']], list(range(2, 8)))
        self.assertEqual(len(result['files']), 18)
        self.assertEqual(result['recoveryGenerations'], [5])
        for key in ('bftOutageVerified', 'paidWorkVerified', 'qualification', 'signingAuthorized'):
            self.assertIs(result[key], False)

    def test_five_transitions_or_replaced_original_cannot_qualify(self):
        path = self.path/'generation-7-start.json'
        path.write_bytes(path.read_bytes()+b' ')
        with self.assertRaisesRegex(ValueError, 'changed start evidence'):
            self.check()
        path.unlink()
        with self.assertRaises(FileNotFoundError):
            self.check()

    def test_internally_pinned_but_inconsistent_transitions(self):
        cases = [
            ('3-certified', ('committee', 'currentGeneration', 'authority'), self.key(70)),
            ('2-start', ('importEpochs', 1), True),
            ('2-restart', ('peers', 0), 'new'),
            ('6-certified', ('genesis',), self.key(70)),
            ('6-restart', ('receipt', 'consumptionKey'), self.key(520)),
            ('7-restart', ('receipt', 'generation'), 6),
            ('5-restart', ('receipt', 'window'), 'normal'),
            ('5-restart', ('receipt', 'recoveryUntilExclusive'), 510),
            ('5-restart', ('receipt', 'boundaries', 2, 'block'), self.key(70)),
            ('7-start', ('committee', 'currentGeneration', 'keysRegistered'), 3),
            ('6-start', ('records', 4, 'blue'), 500),
            ('6-start', ('records', 4, 'payload'), '00'*408),
            ('2-certified', ('activationLimits', 'latestStartBlue'), 207),
            ('2-restart', ('receipt', 'activation', 'priorPending'), True),
            ('7-start', ('selected', 'parent'), self.key(70)),
        ]
        for stem, fields, value in cases:
            path = self.path/f'generation-{stem}.json'
            raw = path.read_bytes()
            doc = current = rounds.document(path)
            for field in fields[:-1]:
                current = current[field]
            current[fields[-1]] = value
            new = rounds.canonical(doc)
            path.write_bytes(new)
            with self.subTest(stem=stem, fields=fields), patch.dict(self.capture.start_pins,
                    {path.name:rounds.sha256(new).hexdigest()}), self.assertRaises(ValueError):
                self.check()
            path.write_bytes(raw)
        self.check()
