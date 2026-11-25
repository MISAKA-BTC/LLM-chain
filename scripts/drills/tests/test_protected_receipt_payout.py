import hashlib
import json
import sys
import tempfile
import unittest
from contextlib import ExitStack
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from protected_private_registration_run import (
    ContextMoved, copy_receipt_audit, receipt_delivery, follow_receipt_settlement, native_attempt_opportunities, observe_admitted_studio, receipt_checkpoint, receipt_payout,
    receipt_settlement_view, resume_receipt_settlement, settlement_attempt_due,
)
from protected_claim_observation import receipt_from_producer_log


class ReceiptPayoutTest(unittest.TestCase):
    def setUp(self):
        self.receipt = '01' * 64
        child = '02' * 64
        self.txid = '03' * 64
        self.script = '0000abcd'
        self.entry = dict(isCoinbase=True, amount=5, scriptPublicKey=self.script, blockDaaScore=19)
        payload = bytes(8) + (10).to_bytes(8, 'little') + bytes.fromhex('000002abcd')
        self.block = dict(header=dict(powAlgoId=7, daaScore=17), verboseData=dict(isChainBlock=True),
                          transactions=[dict(payload=payload.hex())])
        self.child = dict(header=dict(hash=child, daaScore=18), verboseData=dict(isChainBlock=True,
                          selectedParentHash=self.receipt, mergeSetBluesHashes=[self.receipt], mergeSetRedsHashes=[]),
                          transactions=[dict(verboseData=dict(transactionId=self.txid),
                                             outputs=[dict(value=5, scriptPublicKey=self.script)])])
        self.page = dict(addedChainBlockHashes=[child])

        accepting = '05' * 64
        self.accepting = dict(header=dict(hash=accepting, daaScore=19),
                              verboseData=dict(isChainBlock=True, selectedParentHash=child))
        self.accepted = dict(addedChainBlockHashes=[accepting], acceptedTransactionIds=[
            dict(acceptingBlockHash=accepting, acceptedTransactionIds=[self.txid])])

    def read(self, previously_seen=None):
        with patch('protected_private_registration_run.block_read', side_effect=[self.block, self.child, self.accepting]), \
             patch('protected_private_registration_run.chain_read', side_effect=[self.page, self.accepted]), \
             patch('protected_private_registration_run.rfc12_state_value',
                   return_value=dict(pointStates={self.txid + ':0': self.entry})):
            return receipt_payout(None, self.receipt, previously_seen=previously_seen)

    def test_first_blue_reward_and_utxo(self):
        self.assertEqual(self.read()['outpoint'], self.txid + ':0')
        self.entry['amount'] = 6
        with self.assertRaisesRegex(ValueError, 'differs'):
            self.read()

    def test_detached_receipt_waits_even_with_a_previous_payout(self):
        previous = self.read()
        self.block['verboseData']['isChainBlock'] = False
        self.assertIsNone(self.read(previous))
        self.block['verboseData']['isChainBlock'] = True
        self.assertEqual(previous['utxoObservation'], 'unspent-at-read')
        self.assertEqual(self.read(previous), previous)

    def test_wait_for_accepted_utxo(self):
        self.entry = None
        self.assertIsNone(self.read())

    def test_spent_output_reuses_observation_only_under_same_acceptance(self):
        previous = self.read()
        self.entry = None
        self.assertEqual(previous['utxoObservation'], 'unspent-at-read')
        self.assertEqual(self.read(previous), dict(previous, utxoObservation='previously-observed-at-same-acceptance'))
        self.assertIsNone(self.read(dict(previous, acceptingBlock='06' * 64)))
        self.assertIsNone(self.read(dict(previous, outpoint=self.txid + ':1')))

    def test_require_acceptance_of_same_coinbase_at_utxo_daa(self):
        self.entry['blockDaaScore'] = 18
        with self.assertRaisesRegex(ValueError, 'accepting DAA'):
            self.read()
        self.accepted['acceptedTransactionIds'][0]['acceptedTransactionIds'] = []
        with self.assertRaisesRegex(ValueError, 'uniquely accept'):
            self.read()
        self.accepted['addedChainBlockHashes'] = []
        self.assertIsNone(self.read())

    def test_reject_another_worker_or_ambiguous_merge(self):
        self.child['transactions'][0]['outputs'][0]['scriptPublicKey'] = '0000eeee'
        with self.assertRaisesRegex(ValueError, 'did not pay'):
            self.read()
        self.child['verboseData']['mergeSetRedsHashes'].append('04' * 64)
        with self.assertRaisesRegex(ValueError, 'ambiguous'):
            self.read()


class StudioReceiptLifecycleTest(unittest.TestCase):
    """Exercise the actual drill orchestration, with controlled RPC and native-audit responses."""
    def setUp(self):
        self.stack = ExitStack()
        self.addCleanup(self.stack.close)
        self.root = Path(self.stack.enter_context(tempfile.TemporaryDirectory()))
        self.data = self.root / 'studio'
        self.data.mkdir()
        self.receipt = '01' * 64
        self.claim = '02' * 64
        self.child = '03' * 64
        self.sink = '04' * 64
        self.config = dict(studio=dict(producerPeer=0, receiptValidator='/unused-in-test', timeoutSeconds=1),
                           peers=[dict(seat=i) for i in range(3)])
        self.expected = dict(claim=self.claim)
        self.original = dict(expected=self.expected, origin=dict(acceptedDaa=1, claim=self.claim, original='07'*64,
                                                               acceptingBlock='08'*64))
        approval = '05'*64
        for index in range(3):
            route = 'submit block' if index == 0 else 'relay'
            log = f'Accepted block {self.receipt} via {route}\n'
            if index == 1:
                log += (f'submitted a full-replay approval claim={self.claim} original={self.original["origin"]["original"]}'
                        f' accepting_block={self.original["origin"]["acceptingBlock"]} txid={approval}\n')
            (self.root / f'peer-{index}.log').write_text(log)
        self.registration = dict(chain={})
        self.detail = dict(tipDaa=200, protectedReplayApprovals=[dict(bond='panel',carrierTransaction=approval)], gateCGoverns=True, claim=dict(phase='final', quantaSpent=1,
                           securityCertification='certified'), receiptQuanta=dict(spentCount=1, spentIndices=[4],
                           spentIndicesComplete=True, total=21), protectedOriginal=dict(fullReplayApprovalRecorded=True,
                           publicRefutationRecorded=False))
        self.dag = dict(sink=self.sink, virtualDaaScore=200)
        self.payout = dict(child=self.child, childDaa=190, output=dict(blockDaaScore=191))
        self.settled = dict(sinkDaa=199, daaScore=191, available=True, settled=True, depth=1,
                            safeFrontierDaa=191, safeFrontierBlueScore=210, securityCertificationPremise='honest verifier stake')
        self.clients = [Mock() for _ in range(3)]
        for rpc in self.clients:
            rpc.call.side_effect = lambda method, args, rpc=rpc: (
                dict(available=True, native=dict(tipDaa=200), stateRoot=self.sink) if method == 'getPalwRewardVesting' else rpc.call.return_value)
            rpc.call.return_value = self.settled
        stamp = (self.sink, None, 200)
        observed = dict(self.original, detail=self.detail, receiptBlock=dict(header=dict(hash=self.receipt)),
                        context=list(stamp), panelApprovalAcceptance=dict(carrierTransaction='05' * 64))
        def mock(name, **kw):
            return self.stack.enter_context(patch('protected_private_registration_run.' + name, **kw))
        self.identity = mock('chain_identity', return_value=(self.dag, stamp))
        mock('observe_claim_progress', return_value=self.detail)
        self.observe = mock('observe', return_value=observed)
        self.receipt_log = mock('receipt_from_producer_log', return_value=(self.receipt, 4))
        self.validator = Mock(return_value=dict(claim=self.claim, block=self.receipt, quantumIndex=4,
                                                nativeReceiptEnvelopeValidated=True))
        def validate(*args):
            report = self.validator(*args)
            record = args[1]
            payload = json.dumps(report).encode()
            record.with_name(record.name + '.receipt.json').write_bytes(payload)
            validation = dict(contextRechecked=True, observationSha256=hashlib.sha256(record.read_bytes()).hexdigest(),
                              receiptAuditSha256=hashlib.sha256(payload).hexdigest())
            record.with_name(record.name + '.validation.json').write_text(json.dumps(validation))
            return report
        mock('validate_receipt_observation', side_effect=validate)
        mock('receipt_peer_view', return_value=observed)
        self.payment = mock('receipt_payout', return_value=self.payout)
        self.block_read = mock('block_read', return_value=dict(header=dict(daaScore=199), verboseData=dict(isChainBlock=True)))
        self.expectation = mock('expectation_from_studio', return_value=self.expected)

    def test_receipt_checkpoint_requires_matching_post_state_on_all_peers(self):
        self.clients[-1].call.side_effect = lambda method, args: dict(available=True, native=dict(tipDaa=200), stateRoot=self.child)
        with self.assertRaisesRegex(ValueError, 'post-state roots differ'):
            self.run_lifecycle()
        self.assertFalse((self.data / 'receipt-checkpoint.json').exists())

    def run_lifecycle(self):
        def until(stage, read, *, admitted):
            self.assertTrue(admitted)
            answer = read()
            if answer is None:
                raise TimeoutError(stage)
            return answer
        return observe_admitted_studio(self.config, self.registration, self.clients, until,
                                       [self.root], self.data, self.original, '06' * 64)

    def test_normal_entry_completes_only_after_all_peers_settle_the_utxo_acceptance_daa(self):
        result = self.run_lifecycle()
        self.assertEqual(result['expected'], self.expected)
        self.assertEqual(result['receiptAudit']['quantumIndex'], 4)
        self.assertFalse(any(call.args[0] == 'submitBlock' for rpc in self.clients for call in rpc.call.call_args_list))
        self.assertEqual(result['peers'], 3)
        self.assertEqual(result['receiptPeerStateRoots'], {str(i): self.sink for i in range(3)})
        self.assertEqual(result['receiptStateSink'], self.sink)
        self.assertEqual(result['status'], 'receipt-settled')
        self.assertEqual(result['payout'], self.payout)
        self.assertEqual(result['settlement'], dict(sink=self.sink, settlement=self.settled))
        for rpc in self.clients:
            rpc.call.assert_called_with('getPalwSettlement', dict(daaScore=191))
        self.assertTrue((self.data / 'receipt-checkpoint.json').is_file())
        marker = self.data / 'receipt-checkpoint.json'
        audited = json.loads(marker.read_text())
        marker.rename(self.root / 'result.json')  # historical checkpoint layout
        self.assertEqual(receipt_checkpoint(self.root), audited)

    def test_only_a_missing_post_payout_anchor_offers_the_ordinary_producer_a_parent(self):
        offer = Mock()
        unsettled = dict(self.settled, settled=False, safeFrontierDaa=189, depth=0, pendingAnchors=0)
        for changes in (dict(available=False), dict(pendingAnchors=1), dict(depth=1), dict(dnsRetiredAt=100), {}):
            self.clients[0].call.return_value = dict(unsettled, **changes)
            self.assertIsNone(receipt_settlement_view(self.clients, self.expected, self.receipt, offer_anchor=offer))
        offer.assert_called_once_with(self.clients[0], self.sink, 199)

    def test_covering_attempt_needs_a_parent_at_panel_slot_and_undrawn_gate_c(self):
        row = dict(sinkDaa=8305, pendingAnchors=1, uncertifiedFinalAnchors=0)
        claim = dict(claimId=self.claim, isFreePrompt=False, acceptedDaa=8247, phase='provisional', deadlineDaa=8267)
        claims = dict(available=True, tipDaa=8305, claims=[claim])
        rpc = Mock()
        rpc.call.side_effect = lambda method, args=None: claims if method == 'getPalwClaims' else dict(sink=self.sink)

        def due():
            return settlement_attempt_due(rpc, self.sink, row, 7867, 'executor:0')

        seed = dict(canSupplyPostCommitAnchor=True, hasPostCommitSeed=False)
        def detail(*_):
            return dict(available=True, found=True, viewJson=json.dumps(dict(tipBlock=self.sink, tipDaa=8305, g14PanelSeed=seed)))
        with patch('protected_private_registration_run.read_claim_detail', side_effect=detail):
            self.assertTrue(due())
            seed['hasPostCommitSeed'] = True
            self.assertFalse(due())
            seed.update(canSupplyPostCommitAnchor=False, hasPostCommitSeed=False)
            self.assertFalse(due())
        for key, value in [('isFreePrompt', True), ('acceptedDaa', 7766), ('phase', 'panel_bound')]:
            with patch.dict(claim, {key: value}):
                self.assertFalse(due())
        claim['phase'] = 'final'
        row.update(pendingAnchors=0, uncertifiedFinalAnchors=1)
        cert = dict(drawn=False, outcome=None)
        with patch('protected_private_registration_run.native_view', return_value=dict(claimId=self.claim, route='chain', phase='final', certification=cert)):
            self.assertTrue(due())
            cert['drawn'] = True
            self.assertFalse(due())
        cert.update(drawn=False, requiredAnchorSpan=8403, currentAnchorSpan=8402)
        lifecycle = dict(tipBlock=self.sink, route='chain', phase='final', certification=cert)
        def read_lifecycle(rpc, view, key, optional):
            return dict(claimId=key, **lifecycle)
        with patch('protected_private_registration_run.native_view', side_effect=read_lifecycle):
            self.assertTrue(due())
            cert['currentAnchorSpan'] = 8403
            self.assertFalse(due())
            cert['currentAnchorSpan'] = 8404
            self.assertFalse(due())
            cert['currentAnchorSpan'] = None
            for outcome in ('NotCertified', 'Vetoed', 'NoPopulation', 'Withdrawn', 'Expired', 'PublicCheckCertified'):
                cert['outcome'] = outcome
                self.assertTrue(due())
            with patch.dict(row, pendingAnchors=1):
                self.assertFalse(due())
            with patch.dict(row, uncertifiedFinalAnchors=2):
                with patch.dict(claims, claims=[claim, claim]):
                    self.assertFalse(due())
                with patch.dict(claims, claims=[claim, dict(claim, claimId='bb' * 64)]):
                    self.assertTrue(due())
            cert['outcome'] = 'Certified'
            self.assertFalse(due())
            cert['outcome'] = None
            self.assertTrue(due())
            lifecycle['tipBlock'] = 'ff' * 64
            with self.assertRaises(ContextMoved):
                due()
        with patch('protected_private_registration_run.native_view', return_value=None):
            with self.assertRaises(ContextMoved):
                due()
        claims['tipDaa'] += 1
        with self.assertRaises(ContextMoved):
            due()

    def test_pre_beacon_parent_is_offered_only_when_next_block_can_reach_slot(self):
        self.detail.update(tipBlock=self.sink, receiptDrawSlotDaa=202)
        self.detail['receiptQuanta']['spentCount'] = 0
        self.original['origin']['acceptedDaa'] = 150
        offer = Mock()

        def until(stage, read, *, admitted):
            if stage != 'same-claim receipt block and validated spent quantum':
                return read()
            self.assertIsNone(read())
            offer.assert_not_called()
            self.detail['tipDaa'] = 201
            self.assertIsNone(read())
            offer.assert_called_once_with(self.clients[0], self.sink, 201)
            raise TimeoutError('reached draw slot')

        with patch('protected_private_registration_run.native_attempt_opportunities', return_value=offer):
            with self.assertRaisesRegex(TimeoutError, 'reached draw slot'):
                observe_admitted_studio(self.config, self.registration, self.clients, until,
                                        [self.root], self.data, self.original, '06' * 64)

    def test_admission_opportunity_preserves_the_hold_until_block_room_accrues(self):
        config = dict(registration=dict(salt=b'MISAKA/TFO3/S3/'.hex()), stepTimeoutSeconds=0)
        offer = native_attempt_opportunities(config, self.data, 'settlement-attempt', needs_admission=True)
        rpc = Mock()
        rpc.call.return_value = dict(sink=self.sink, virtualDaaScore=7560)
        model = dict(model=self.sink, availableBlockUnits=999999)
        view = dict(baseAttemptBudgetModel=self.sink, models=[model], nextAllocationEpochDaa=8000, nowDaa=7560, blockUnitsPerBlock=1000000)
        with patch('protected_private_registration_run.native_view', return_value=view):
            offer(rpc, self.sink, 7560)
            self.assertFalse(list(self.data.glob('settlement-attempt-*.json')))
            view['nowDaa'] += 1
            model['availableBlockUnits'] += 1
            offer(rpc, self.sink, 7561)
        self.assertEqual(json.loads((self.data/'settlement-attempt-1.json').read_text())['daa'], 7561)

    def test_moving_allocation_quote_does_not_consume_an_opportunity(self):
        config = dict(registration=dict(salt=b'MISAKA/TFO3/S3/'.hex()), stepTimeoutSeconds=0)
        offer = native_attempt_opportunities(config, self.data, 'settlement-attempt', needs_admission=True)
        rpc = Mock()
        dag = dict(sink=self.sink, virtualDaaScore=8668)
        view = dict(baseAttemptBudgetModel=self.sink, models=[dict(model=self.sink, availableBlockUnits=1321240)],
                    nextAllocationEpochDaa=9000, nowDaa=8668, blockUnitsPerBlock=1000000)
        with patch('protected_private_registration_run.native_view', return_value=view):
            for moved in (dict(dag, sink='ff' * 64), dict(dag, virtualDaaScore=8669)):
                rpc.call.side_effect = [dag, moved]
                with self.assertRaises(ContextMoved):
                    offer(rpc, self.sink, 8667)
                self.assertFalse(list(self.data.glob('settlement-attempt-*.json')))
            rpc.call.side_effect = None
            rpc.call.return_value = dag
            offer(rpc, self.sink, 8667)
        self.assertTrue((self.data / 'settlement-attempt-1.json').is_file())

    def test_native_block_room_decision_is_independent_of_pagination(self):
        config = dict(registration=dict(salt=b'MISAKA/TFO3/S3/'.hex()), stepTimeoutSeconds=0)
        offer = native_attempt_opportunities(config, self.data, 'settlement-attempt', needs_admission=True)
        rpc = Mock()
        rpc.call.return_value = dict(sink=self.sink, virtualDaaScore=8603)
        page = dict(tipBlock=self.sink, models=[], truncated=True, baseAttemptHasBlockRoom=False)
        with patch('protected_private_registration_run.native_view', return_value=page) as read:
            offer(rpc, self.sink, 8602)
            self.assertFalse(list(self.data.glob('settlement-attempt-*.json')))
            rpc.call.return_value['virtualDaaScore'] = 8604
            page['baseAttemptHasBlockRoom'] = True
            offer(rpc, self.sink, 8602)
            self.assertEqual(read.call_count, 2)
        record = json.loads((self.data / 'settlement-attempt-1.json').read_bytes())
        self.assertEqual(record['virtualDaaScore'], 8604)
        self.assertIs(record['baseAttemptHasBlockRoom'], True)

    def test_settlement_offer_waits_for_the_configured_producer_to_select_the_parent(self):
        config = dict(registration=dict(salt=b'MISAKA/TFO3/S3/'.hex()), stepTimeoutSeconds=0)
        observer, producer = Mock(), Mock()
        offer = native_attempt_opportunities(config, self.data, 'settlement-attempt', needs_admission=True, producer_rpc=producer)
        observer.call.return_value = dict(sink=self.sink, virtualDaaScore=8668)
        producer.call.return_value = dict(sink=self.child, virtualDaaScore=8668)
        with patch('protected_private_registration_run.native_view', return_value=dict(tipBlock=self.sink, baseAttemptHasBlockRoom=True)) as quote:
            with self.assertRaises(ContextMoved):
                offer(observer, self.sink, 8667)
            quote.assert_not_called()
            self.assertFalse(list(self.data.glob('settlement-attempt-*.json')))
            producer.call.return_value = dict(sink=self.sink, virtualDaaScore=8668)
            offer(observer, self.sink, 8667)
            quote.assert_called_once_with(producer, 'model-allocation')
        self.assertTrue((self.data / 'settlement-attempt-1.json').is_file())

    def test_paginated_allocation_reads_must_quote_the_same_parent(self):
        config = dict(registration=dict(salt=b'MISAKA/TFO3/S3/'.hex()), stepTimeoutSeconds=0)
        offer = native_attempt_opportunities(config, self.data, 'settlement-attempt', needs_admission=True)
        rpc = Mock()
        rpc.call.return_value = dict(sink=self.sink, virtualDaaScore=8668)
        page = dict(tipBlock=self.sink, baseAttemptBudgetModel=self.sink, truncated=True, models=[],
                    nextAllocationEpochDaa=9000, nowDaa=8668, blockUnitsPerBlock=1000000)
        row = dict(page, models=[dict(model=self.sink, availableBlockUnits=1321240)])
        other = 'ff' * 64
        for replies in ([dict(page, tipBlock=other)], [page, dict(row, tipBlock=other)],
                        [page, dict(row, nowDaa=8669)], [page, dict(row, baseAttemptBudgetModel=other)]):
            with patch('protected_private_registration_run.native_view', side_effect=replies):
                with self.assertRaises(ContextMoved):
                    offer(rpc, self.sink, 8667)
        wrong = dict(row, models=[dict(model=other, availableBlockUnits=1321240)])
        with patch('protected_private_registration_run.native_view', side_effect=[page, wrong]):
            with self.assertRaisesRegex(ValueError, 'requested base model'):
                offer(rpc, self.sink, 8667)
        with patch('protected_private_registration_run.native_view', side_effect=[page, row]):
            offer(rpc, self.sink, 8667)
        self.assertTrue((self.data / 'settlement-attempt-1.json').is_file())

    def test_underfunded_parent_can_be_replaced_at_the_same_daa(self):
        config = dict(registration=dict(salt=b'MISAKA/TFO3/S3/'.hex()), stepTimeoutSeconds=0)
        offer = native_attempt_opportunities(config, self.data, 'settlement-attempt', needs_admission=True)
        rpc = Mock()
        view = dict(baseAttemptBudgetModel=self.sink, models=[dict(model=self.sink, availableBlockUnits=998548)],
                    nextAllocationEpochDaa=8604, nowDaa=8603, blockUnitsPerBlock=1000000)
        sibling = 'ff' * 64
        with patch('protected_private_registration_run.native_view', return_value=view):
            rpc.call.return_value = dict(sink=self.sink, virtualDaaScore=8603)
            offer(rpc, self.sink, 8602)
            self.assertFalse(list(self.data.glob('settlement-attempt-*.json')))
            rpc.call.return_value = dict(sink=sibling, virtualDaaScore=8603)
            view['models'][0]['availableBlockUnits'] = 1000000
            offer(rpc, sibling, 8602)
        self.assertEqual(json.loads((self.data / 'settlement-attempt-1.json').read_bytes())['parent'], sibling)

    def test_native_producer_parent_opportunities_are_bounded_and_private(self):
        self.assertIsNone(native_attempt_opportunities({}, self.data, 'test-anchor'))
        config = dict(registration=dict(salt=b'MISAKA/TFO3/S3/'.hex()), stepTimeoutSeconds=0)
        offer = native_attempt_opportunities(config, self.data, 'test-anchor')
        rpc = Mock()
        rpc.call.return_value = dict(sink=self.sink)
        for daa in range(200, 430):
            offer(rpc, self.sink, daa)
        slots = [json.loads(p.read_bytes())['daa'] for p in sorted(self.data.glob('test-anchor-*.json'))]
        self.assertEqual(slots, [200, 232, 264, 296, 328, 360])

    def test_unsettled_peer_leaves_resumable_receipt_and_rechecks_the_same_spend(self):
        self.clients[-1].call.return_value = dict(self.settled, settled=False)
        with self.assertRaisesRegex(TimeoutError, 'native settlement'):
            self.run_lifecycle()
        self.assertTrue((self.data / 'receipt-checkpoint.json').is_file())
        self.assertEqual(json.loads((self.data / 'receipt-payout.json').read_text()), [self.payout] * 3)
        self.assertFalse((self.data / 'receipt-settlement.json').exists())
        for name, value in [('original.json', self.original), ('studio-run.json', {}),
                            ('studio-evidence.json', dict(studioRun={}, studioJob={}, rail={}))]:
            (self.data / name).write_text(json.dumps(value))
        self.clients[-1].call.return_value = self.settled
        out = self.root / 'resumed'
        out.mkdir()
        result = resume_receipt_settlement(self.config, out, self.root, self.registration,
                                           self.clients, lambda: self.fail('snapshot is already settled'))
        self.assertEqual(result['receiptAudit']['block'], self.receipt)
        self.assertEqual([row['route'] for row in result['receiptFirstAcceptance']], ['submit block', 'relay', 'relay'])
        self.assertEqual(result['peers'], 3)
        self.assertEqual(json.loads((out / 'studio/receipt-payout.json').read_text()), [self.payout] * 3)
        self.assertEqual(self.payment.call_args.kwargs['previously_seen'], self.payout)
        self.assertTrue((out / 'studio/restarted-claim.json').is_file())
        self.assertTrue((out / 'studio/receipt-checkpoint.json').is_file())

    def test_legacy_resume_recovers_validator_files_and_rejects_changed_evidence(self):
        result = self.run_lifecycle()
        name = result['receiptObservation']
        original = self.root / 'run-1/studio'
        legacy = self.root / 'run-2/studio'
        for directory in (original, legacy):
            directory.mkdir(parents=True)
            (directory / name).write_bytes((self.data / name).read_bytes())
        files = [name + suffix for suffix in ('.validation.json', '.receipt.json')]
        for filename in files:
            (original / filename).write_bytes((self.data / filename).read_bytes())
        target = self.root / 'resume'
        target.mkdir()
        previous = dict(result)
        del previous['receiptValidationSha256']
        recovered = copy_receipt_audit(legacy, target, previous)
        self.assertEqual(recovered, result)
        for filename in [name, *files]:
            self.assertEqual((target / filename).read_bytes(), (self.data / filename).read_bytes())
        refused = self.root / 'refused'
        refused.mkdir()
        with self.assertRaisesRegex(ValueError, 'incomplete receipt validation'):
            copy_receipt_audit(legacy, refused, recovered)
        with (target / files[0]).open('ab') as stream:
            stream.write(b' ')
        with self.assertRaisesRegex(ValueError, 'differs from the checkpoint'):
            copy_receipt_audit(target, refused, recovered)
        self.assertEqual(list(refused.iterdir()), [])

    def test_replacement_acceptance_can_use_new_logs_after_a_cold_restore(self):
        logs = receipt_delivery([self.root, self.root / 'absent-clock'], 0, self.receipt, 3)
        self.assertEqual([row['route'] for row in logs], ['submit block', 'relay', 'relay'])
        (self.root / 'peer-2.log').unlink()
        with self.assertRaisesRegex(ValueError, 'peer 2 has no individual native acceptance event'):
            receipt_delivery([self.root, self.root / 'absent-clock'], 0, self.receipt, 3)

    def test_detached_receipt_waits_and_replaced_payout_survives_restart(self):
        self.clients[-1].call.return_value = dict(self.settled, settled=False)
        with self.assertRaises(TimeoutError):
            self.run_lifecycle()
        previous = receipt_checkpoint(self.root)
        checkpoint = self.data / 'receipt-payout.json'
        old = json.loads(checkpoint.read_text())
        new = dict(self.payout, child='09' * 64, acceptingBlock='0a' * 64)
        self.clients[-1].call.return_value = self.settled
        self.payment.return_value = new
        selected = self.block_read.return_value
        detached = dict(selected, verboseData=dict(isChainBlock=False))
        reads = []
        def until(stage, read, *, admitted):
            self.assertTrue(admitted)
            if not reads:
                self.block_read.return_value = detached
                self.assertIsNone(read())
                self.assertEqual(json.loads(checkpoint.read_text()), old)
                self.block_read.return_value = selected
            reads.append(stage)
            return read()
        result = follow_receipt_settlement(previous, self.data, self.clients, until, restarted=True, seen_payouts=old)
        self.assertEqual(result['status'], 'receipt-settled')
        self.assertEqual(result['payout'], new)
        self.assertEqual(json.loads(checkpoint.read_text()), [new] * 3)
        self.assertEqual(receipt_checkpoint(self.root), previous)

    def test_pending_frontier_skips_repeated_payout_scans_and_rechecks_all_peers_on_settlement(self):
        paid = dict(self.payout, acceptingBlock='08' * 64)
        self.payment.return_value = paid
        result = self.run_lifecycle()
        self.payment.reset_mock()
        def until(stage, read, *, admitted):
            if stage != 'native settlement through worker payout':
                return read()
            self.clients[0].call.return_value = dict(self.settled, settled=False)
            self.assertIsNone(read())
            self.assertEqual(self.payment.call_count, 3)
            self.assertIsNone(read())
            self.assertEqual(self.payment.call_count, 3)
            self.clients[0].call.return_value = self.settled
            answer = read()
            self.assertEqual(self.payment.call_count, 6)
            return answer
        resumed = self.root / 'settlement-read'
        resumed.mkdir()
        observation = result['receiptObservation']
        (resumed / observation).write_bytes((self.data / observation).read_bytes())
        check = follow_receipt_settlement(result, resumed, self.clients, until, seen_payouts=[paid] * 3)
        self.assertEqual(check['status'], 'receipt-settled')

    def test_unconfirmed_spend_cannot_replace_the_payout_checkpoint(self):
        confirm = Mock(return_value=None)
        checkpoint = Mock()
        self.assertIsNone(receipt_settlement_view(self.clients, self.expected, self.receipt,
                                                   on_paid=checkpoint, confirm_spend=confirm))
        confirm.assert_called_once_with()
        checkpoint.assert_not_called()
        for rpc in self.clients:
            rpc.call.assert_not_called()

    def test_restart_reaudits_a_different_selected_receipt_for_the_same_quantum(self):
        self.clients[-1].call.return_value = dict(self.settled, settled=False)
        with self.assertRaises(TimeoutError):
            self.run_lifecycle()
        previous = receipt_checkpoint(self.root)
        for name, value in [('original.json', self.original), ('studio-run.json', {}),
                            ('studio-evidence.json', dict(studioRun={}, studioJob={}, rail={}))]:
            (self.data / name).write_text(json.dumps(value))
        replacement, unrelated = '09' * 64, '0a' * 64
        (self.root / 'clock').mkdir()
        log = self.root / 'clock' / 'peer-0.log'
        log.write_text(''.join(f'PFS3 submitted block={block} claim={self.claim} quantum={q} parent=x\n'
                               for block, q in [(self.receipt, 4), (unrelated, 1), (replacement, 4)]))
        for index in range(3):
            route = 'submit block' if index == 0 else 'relay'
            with (self.root / 'clock' / f'peer-{index}.log').open('a') as stream:
                stream.write(f'Accepted block {replacement} via {route}\n')
        self.receipt_log.side_effect = receipt_from_producer_log
        self.block_read.side_effect = lambda rpc, block: dict(header=dict(daaScore=199),
                                                              verboseData=dict(isChainBlock=block != self.receipt))
        self.observe.return_value = dict(self.observe.return_value, receiptBlock=dict(header=dict(hash=replacement)))
        self.validator.return_value = dict(self.validator.return_value, block=replacement)
        fresh_payout = dict(self.payout, block=replacement, child='0b' * 64)
        self.payment.return_value = fresh_payout
        self.clients[-1].call.return_value = self.settled

        rejected = self.root / 'resumed-refused'
        rejected.mkdir()
        with patch('protected_claim_observation.block_read', self.block_read):
            self.validator.side_effect = ValueError('native receipt validator refused the replacement')
            with self.assertRaisesRegex(ValueError, 'native receipt validator refused'):
                resume_receipt_settlement(self.config, rejected, self.root, self.registration,
                                          self.clients, lambda: self.fail('invalid replacement advanced the clock'))
        self.assertEqual(receipt_checkpoint(rejected), previous)
        self.assertFalse((rejected / 'studio/receipt-settlement.json').exists())
        self.validator.side_effect = None

        out = self.root / 'resumed-reorg'
        out.mkdir()
        with patch('protected_claim_observation.block_read', self.block_read):
            result = resume_receipt_settlement(self.config, out, self.root, self.registration,
                                               self.clients, lambda: self.fail('replacement is already settled'))
        self.assertEqual(result['receiptAudit']['block'], replacement)
        self.assertEqual(result['receiptAudit']['quantumIndex'], 4)
        self.assertEqual(result['payout'], fresh_payout)
        self.assertEqual(receipt_checkpoint(out)['receiptAudit'], result['receiptAudit'])
        self.assertEqual(receipt_checkpoint(self.root), previous)
        self.assertTrue((out / 'studio' / previous['receiptObservation']).is_file())
        self.assertTrue((out / 'studio' / result['receiptObservation']).is_file())
        self.assertEqual(self.validator.call_args.args[4:], (replacement, Path('/unused-in-test'), 4))
        self.assertIsNone(self.payment.call_args.kwargs['previously_seen'])

    def test_different_acceptance_daa_or_last_peer_reorg_cannot_report_settlement(self):
        self.clients[1].call.return_value = dict(self.settled, daaScore=190)
        with self.assertRaisesRegex(ValueError, 'accepting DAA'):
            receipt_settlement_view(self.clients, self.expected, self.receipt)
        self.clients[1].call.return_value = self.settled
        initial = self.identity.return_value
        self.identity.side_effect = [initial]*8 + [(self.dag, ('new generation',))]
        with self.assertRaises(ContextMoved):
            receipt_settlement_view(self.clients, self.expected, self.receipt)

    def test_persistent_payout_disagreement_at_one_sink_fails_before_checkpoint(self):
        checkpoint = Mock()
        other = dict(self.payout, output=dict(self.payout['output'], amount=1))
        self.payment.side_effect = [self.payout, self.payout, other]
        with self.assertRaisesRegex(ValueError, 'worker payout differs at sink .*peer 2'):
            receipt_settlement_view(self.clients, self.expected, self.receipt, on_paid=checkpoint)
        checkpoint.assert_not_called()
        for rpc in self.clients:
            rpc.call.assert_not_called()

    def test_moving_peer_during_payout_comparison_is_retried(self):
        initial = self.identity.return_value
        self.identity.side_effect = [initial] * 6 + [(self.dag, ('new generation',))]
        self.payment.side_effect = [self.payout, self.payout, dict(self.payout, child=self.sink)]
        with self.assertRaises(ContextMoved):
            receipt_settlement_view(self.clients, self.expected, self.receipt)

    def test_settled_peers_must_agree_on_the_anchor_under_the_active_rules(self):
        for changed in (dict(safeFrontierDaa=192), dict(safeFrontierBlueScore=211), dict(depth=2)):
            with self.subTest(changed=changed):
                self.clients[-1].call.return_value = dict(self.settled, **changed)
                with self.assertRaisesRegex(ValueError, 'disagree on the settlement anchor'):
                    receipt_settlement_view(self.clients, self.expected, self.receipt)
        self.clients[-1].call.return_value = dict(self.settled, safeFrontierDaa=190)
        with self.assertRaisesRegex(ValueError, 'precedes the worker UTXO'):
            receipt_settlement_view(self.clients, self.expected, self.receipt)

        self.clients[-1].call.return_value = dict(self.settled, securityCertificationPremise=None)
        with self.assertRaisesRegex(ValueError, 'Gate C certification premise'):
            receipt_settlement_view(self.clients, self.expected, self.receipt)

        native = dict(self.settled, dnsRetiredAt=0, safeFrontierDaa=0, nativeSettlement=dict(safe=self.child))
        for rpc in self.clients:
            rpc.call.return_value = native
        self.assertEqual(len(receipt_settlement_view(self.clients, self.expected, self.receipt)), 3)
        self.clients[-1].call.return_value = dict(native, nativeSettlement=dict(safe=self.sink))
        with self.assertRaisesRegex(ValueError, 'disagree on the settlement anchor'):
            receipt_settlement_view(self.clients, self.expected, self.receipt)

    def test_expired_unspent_is_a_distinct_outcome_without_a_payout(self):
        self.detail.update(tipDaa=10002)
        self.detail['claim']['quantaSpent'] = 0
        self.detail['receiptQuanta'].update(spentCount=0, spentIndices=[])
        result = self.run_lifecycle()
        self.assertEqual(result['status'], 'receipt-deadline-passed-unspent')
        self.assertEqual(len(result['unspentPeerViews']), 3)
        self.assertNotIn('receiptAudit', result)
        (self.root / 'result.json').write_text(json.dumps(result))
        with self.assertRaisesRegex(ValueError, 'completed receipt audit'):
            receipt_checkpoint(self.root)
        self.payment.assert_not_called()
        self.assertFalse((self.data / 'receipt-checkpoint.json').exists())
