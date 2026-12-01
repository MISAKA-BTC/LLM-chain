import json
from pathlib import Path
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_ordinary_work import CLASS, ROOT, OrdinaryWork


class OrdinaryClaimObservationTests(unittest.TestCase):
    def test_producer_turn_uses_native_verdict_and_model_room_at_the_candidate(self):
        work = OrdinaryWork.__new__(OrdinaryWork)
        work.seat = {'bond': 'producer:0'}
        cl = dict(classId=CLASS, artifactRoot=ROOT, registeredDaa=0, isBaseClass=False, held=True)
        registry = dict(classes=[dict(cl, state='active', readySeatsNow=3, requiredReadySeats=7, reason='')], readiness=[])
        facts = dict(artifactRoot=ROOT, available=True, bondKnown=True, chainPoint='tip', daaScore=99,
                     notReadyReason='', epochBudgetBlocks=0, epochProducedBlocks=0, bondCollateral=12,
                     bondCommitted=0, bondProducerFloorShortfall=None)
        model = dict(model=CLASS, availableBlockUnits=100)
        allocation = dict(tipBlock='tip', models=[model], truncated=False, epoch={'sumA':'5'},
                          nextAllocationEpochDaa=100, blockUnitsPerBlock=100)
        client = Mock()
        calls = dict(getPalwClasses=dict(classes=[cl]), getPalwModelRegistry=registry, getPalwProducerFacts=facts)
        client.call.side_effect = lambda method, *args: calls[method]
        with patch('paid_ordinary_work.native_view', side_effect=lambda _, name, *args: allocation if name == 'model-allocation' else {}):
            self.assertTrue(work.observe(client, 'tip')['admitted'])
            model['availableBlockUnits'] = 0
            self.assertFalse(work.observe(client, 'tip')['admitted'])
            facts['daaScore'] = 100
            pending = work.observe(client, 'tip')
            self.assertTrue(pending['admitted'])
            self.assertTrue(pending['allocationRollDue'])
            self.assertEqual(pending['allocation']['availableBlockUnits'], 0)
            facts['notReadyReason'] = 'class not admitting'
            self.assertFalse(work.observe(client, 'tip')['admitted'])

    def test_reopen_reads_all_claims_across_empty_and_truncated_pages(self):
        work = OrdinaryWork.__new__(OrdinaryWork)
        work.seat = {'bond': 'operator'}
        peers = [Mock() for _ in range(3)]
        ids = [f'{i + 1:0128x}' for i in range(701)]

        def read(_, args):
            bond, separator, cursor = args['key'].partition('/')
            self.assertEqual(bond, 'operator')
            start = int(cursor, 16) if separator else 0
            end = min(len(ids), start + 200)
            page = [dict(claimId=claim, classId=CLASS, freePrompt=False) for claim in ids[start:end] if start != 200]
            return dict(available=True, found=True, viewJson=json.dumps(dict(tipBlock='tip', bond=bond, claims=page,
                        nextAfter=ids[end-1] if end < len(ids) else None)))

        for peer in peers:
            peer.call.side_effect = read
        self.assertEqual(set(work.claims(peers, 'tip')), set(ids[:200] + ids[400:]))
        self.assertEqual([peer.call.call_count for peer in peers], [4, 4, 4])
        with self.assertRaisesRegex(ValueError, 'selected tip'):
            work.claims(peers, 'other')

    def test_decided_inventory_still_reads_reopened_and_retired_claims(self):
        work = OrdinaryWork.__new__(OrdinaryWork)
        work.initial = 1
        work.producer_checked = True
        work.first_claim = '0'
        work.last_sample = None
        work.record = Mock()
        decided = dict(phase='voided', certification='pending', voidReason='BindTimeout',
                       reboundDaa=None, phaseDeadlineDaa=3000, bindBackstopDaa=None)
        work.claim_phases = {str(i): (decided.copy(), None) for i in range(16)}
        terminal = dict(phase='voided', certification='pending', voidReason='BindTimeout',
                        reboundDaa=None, terminalDeadlineDaa=3000)
        work.claims = Mock(return_value={**{str(i): terminal for i in range(2, 16)}, '0': dict(phase='provisional', certification='pending')})
        work.observe = Mock(return_value=dict(daa=400, lifecycle='active', reason='', freshSeats=[],
                                              epochBudget=1, epochUsed=1, opportunity=False, admitted=False))
        def detail(method, args):
            self.assertEqual(method, 'getPalwClaimDetail')
            if args['claimHex'] == '1':
                return dict(available=True, found=False)
            self.assertEqual(args['claimHex'], '0')
            row = dict(claimId='0', phase='provisional', securityCertification='pending', voidReason=None,
                       reboundDaa=None, phaseDeadlineDaa=410)
            return dict(available=True, found=True, viewJson=json.dumps(dict(tipBlock='tip', claim=row, bindBackstopDaa=500)))

        peers = [Mock() for _ in range(3)]
        for peer in peers:
            peer.call.side_effect = detail
        work.turn(None, peers, {}, dict(sink='tip'), None)
        self.assertEqual([p.call.call_count for p in peers], [2, 2, 2])
        self.assertNotIn('1', work.claim_phases)
        self.assertEqual(work.claim_phases['0'][0]['phase'], 'provisional')

    def test_phase_changes_between_readiness_samples_are_recorded_once(self):
        work = OrdinaryWork.__new__(OrdinaryWork)
        work.initial = 100
        work.producer_checked = True
        work.first_claim = 'selected'
        work.last_sample = None
        work.claim_phases = dict.fromkeys(['selected', 'later'])
        work.record = Mock()
        peers = [Mock() for _ in range(3)]
        states = {
            'selected': ('provisional', 371, 951),
            'later': ('panel_bound', 953, None),
        }

        status = 'pending'
        result = dict(committedDaa=354, outcome=None, outcomeDaa=None, draws=0, approvals=0, attestations=0, negatives=0, m=75, k=41)

        def detail(method, args):
            if method == 'getPalwFenceSchedule':
                self.assertEqual(args, dict(view='claim-lifecycle', key='later'))
                lifecycle = dict(tipBlock=tip, route='chain', claimId='later', phase='final',
                                 certificationCode=status, certification=result)
                return dict(available=True, found=True, viewJson=json.dumps(lifecycle))
            self.assertEqual(method, 'getPalwClaimDetail')
            claim_id = args['claimHex']
            phase, deadline, backstop = states[claim_id]
            claim = dict(claimId=claim_id, phase=phase, securityCertification=status if claim_id == 'later' else 'pending', voidReason=None,
                         reboundDaa=None, phaseDeadlineDaa=deadline)
            return dict(available=True, found=True, viewJson=json.dumps(
                dict(tipBlock=tip, claim=claim, bindBackstopDaa=backstop)))

        for peer in peers:
            peer.call.side_effect = detail
        for daa in range(351, 362):
            tip = str(daa)
            if daa == 352:
                states['selected'] = ('panel_bound', 952, None)
            if daa == 353:
                states['later'] = ('receipt_licensed', 473, None)
            if daa == 354:
                states['later'] = ('final', 3354, None)
            result['currentAnchorSpan'] = daa
            if daa == 356:
                result.update(drawn=True, draws=75, drawnDaa=356, deadlineDaa=400, anchorSpan=355)
            if daa == 357:
                result.update(attestations=1, approvals=20)
            if daa == 358:
                result.update(attestations=2, negatives=1)
            if daa == 360:
                status = 'certified'
                result.update(attestations=3, approvals=45, outcome='Certified', outcomeDaa=360)
            work.observe = Mock(return_value=dict(daa=daa, lifecycle='Probation', reason='', freshSeats=[],
                                                  epochBudget=1, epochUsed=1, opportunity=True, admitted=False))
            work.turn(None, peers, {}, dict(sink=tip), None)

        events = work.record.call_args_list
        self.assertEqual([e.args[0] for e in events], ['productionReadiness'] + ['claimStatus'] * 9)
        fields = ('claim', 'candidateDaa', 'phase', 'phaseDeadlineDaa', 'bindBackstopDaa')
        self.assertEqual([tuple(e.kwargs[k] for k in fields) for e in events[1:]], [
            ('selected', 351, 'provisional', 371, 951),
            ('later', 351, 'panel_bound', 953, None),
            ('selected', 352, 'panel_bound', 952, None),
            ('later', 353, 'receipt_licensed', 473, None),
            ('later', 354, 'final', 3354, None),
            ('later', 356, 'final', 3354, None),
            ('later', 357, 'final', 3354, None),
            ('later', 358, 'final', 3354, None),
            ('later', 360, 'final', 3354, None),
        ])
        progress = [event.kwargs['gateC'] for event in events if 'gateC' in event.kwargs]
        self.assertEqual([(r['draws'], r['attestations'], r['approvals'], r['negatives'], r['outcome']) for r in progress],
                         [(0, 0, 0, 0, None), (75, 0, 0, 0, None), (75, 1, 20, 0, None),
                          (75, 2, 20, 1, None), (75, 3, 45, 1, 'Certified')])
        self.assertEqual(progress[-1], dict(result, currentAnchorSpan=360))
        for peer in peers:
            self.assertEqual(sum(call.args[0] == 'getPalwFenceSchedule' for call in peer.call.call_args_list), 7)
