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
        work.last_sample = work.last_claim_phase = None
        work.record = Mock()
        peers = [Mock() for _ in range(3)]
        for daa, phase in ((351, 'provisional'), (352, 'panel_bound'), (353, 'panel_bound')):
            tip = str(daa)
            work.observe = Mock(return_value=dict(daa=daa, lifecycle='Probation', reason='', freshSeats=[],
                                                  epochBudget=1, epochUsed=1, opportunity=True, admitted=False))
            claim = dict(phase=phase, securityCertification='pending', voidReason=None, reboundDaa=None,
                         phaseDeadlineDaa=371 if phase == 'provisional' else 952)
            detail = dict(tipBlock=tip, claim=claim, bindBackstopDaa=951 if phase == 'provisional' else None)
            for peer in peers:
                peer.call.return_value = dict(available=True, found=True, viewJson=json.dumps(detail))
            work.turn(None, peers, {}, dict(sink=tip), None)
        events = work.record.call_args_list
        self.assertEqual([e.args[0] for e in events], ['productionReadiness', 'claimStatus', 'claimStatus'])
        self.assertEqual(events[-1].kwargs['candidateDaa'], 352)
        self.assertEqual(events[-1].kwargs['phase'], 'panel_bound')
        self.assertEqual(events[1].kwargs['phaseDeadlineDaa'], 371)
        self.assertEqual(events[1].kwargs['bindBackstopDaa'], 951)
        self.assertIsNone(events[-1].kwargs['bindBackstopDaa'])
