import json
from pathlib import Path
import sys
import unittest
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_ordinary_work import OrdinaryWork


class OrdinaryClaimObservationTests(unittest.TestCase):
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
        result = dict(committedDaa=354, outcome=None, outcomeDaa=None, draws=0, approvals=0, m=75, k=41)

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
        for daa in range(351, 358):
            tip = str(daa)
            if daa == 352:
                states['selected'] = ('panel_bound', 952, None)
            if daa == 353:
                states['later'] = ('receipt_licensed', 473, None)
            if daa == 354:
                states['later'] = ('final', 3354, None)
            if daa == 356:
                status = 'no-population'
                result.update(outcome='NoPopulation', outcomeDaa=356)
            work.observe = Mock(return_value=dict(daa=daa, lifecycle='Probation', reason='', freshSeats=[],
                                                  epochBudget=1, epochUsed=1, opportunity=True, admitted=False))
            work.turn(None, peers, {}, dict(sink=tip), None)

        events = work.record.call_args_list
        self.assertEqual([e.args[0] for e in events], ['productionReadiness'] + ['claimStatus'] * 6)
        fields = ('claim', 'candidateDaa', 'phase', 'phaseDeadlineDaa', 'bindBackstopDaa')
        self.assertEqual([tuple(e.kwargs[k] for k in fields) for e in events[1:]], [
            ('selected', 351, 'provisional', 371, 951),
            ('later', 351, 'panel_bound', 953, None),
            ('selected', 352, 'panel_bound', 952, None),
            ('later', 353, 'receipt_licensed', 473, None),
            ('later', 354, 'final', 3354, None),
            ('later', 356, 'final', 3354, None),
        ])
        self.assertIsNone(events[-2].kwargs['gateC']['outcome'])
        self.assertEqual(events[-1].kwargs['gateC'], result)
        for peer in peers:
            self.assertEqual(sum(call.args[0] == 'getPalwFenceSchedule' for call in peer.call.call_args_list), 2)
