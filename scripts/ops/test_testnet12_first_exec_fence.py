from hashlib import sha256
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_first_lead_history as fixtures
import testnet12_first_exec_fence as fence
from testnet12_tb1_isolated_rules import generation_bytes


class Prospective(TestCase):
    def setUp(self):
        fixture = fixtures.History()
        fixture.setUp()
        self.s = fixture.promoted()
        self.who = [peer for peer, _ in fixture.fleet(self.s)]
        self.profile = b'{"existing":123}'
        self.enterContext(patch.object(fence, 'PROFILE', sha256(self.profile).hexdigest()))

    def run_check(self):
        return fence.document(fence.prospective(self.who, self.s, self.profile))

    def test_no_backdating_or_regrant(self):
        data = self.run_check()
        self.assertEqual(data.pop('existing'),123)
        rule = data['palw_first_lead_t12']
        self.assertEqual(rule['activation_daa'],33620)
        self.assertEqual(rule['exec_history']['unused_mask'],0)
        self.assertEqual(rule['exec_history']['selected_block'],self.s['point']['block'])
        self.assertEqual(rule['exec_history']['through_daa'],33520)
        self.assertEqual(rule['openings'][1:],[None]*6)

    def test_missing_peer(self):
        self.who[-1] = self.who[0]
        with self.assertRaises(ValueError):
            self.run_check()

    def test_opening_missing(self):
        self.s['opening'] = []
        with self.assertRaises(ValueError):
            self.run_check()

    def test_fence_passed(self):
        self.s['point']['nowDaa'] = 33620
        with self.assertRaises(ValueError):
            self.run_check()

    def test_previous_activation(self):
        self.s['budget']['firstExecPool'] = {}
        with self.assertRaises(ValueError):
            self.run_check()

    def test_fresh_private_only(self):
        r = dict(activation_daa=141, genesis='99'*64, receipt_calendar=True,
                 edge_commitments=['00'*64]*3,follow_plan='plan',restart={'from':1})
        self.assertEqual(fence.document(generation_bytes(dict(rules=r))), r)
        raw = generation_bytes(dict(rules=r,firstExecV4Daa=142))
        self.assertEqual(fence.document(raw),dict(tb1=r,first_exec_v4_daa=142))
        for wrong in (143, True, None, 142.0):
            with self.assertRaises(ValueError):
                generation_bytes(dict(rules=r,firstExecV4Daa=wrong))
        with self.assertRaises(ValueError):
            generation_bytes(dict(rules=dict(r,genesis=fence.RC3['genesis']),firstExecV4Daa=142))

    def test_rehearsal_distinguishes_openings_from_migration(self):
        from copy import deepcopy
        data = self.run_check()
        reads = [(p,deepcopy(self.s)) for p in self.who]
        report = fence.review(reads,self.profile,fence.canonical(data))
        self.assertEqual([r['model'] for r in report['excludedFromInitialGrant']],
                         [r['model'] for r in self.s['opening']])
        self.assertFalse(report['migrationAuthorized'] or report['deploymentAuthorized'])
        rule = data['palw_first_lead_t12']
        rule['exec_history']['unused_mask'] = 1
        with self.assertRaises(ValueError):
            fence.review(reads,self.profile,fence.canonical(data))
        rule['exec_history']['unused_mask'] = 0
        reads[-1][1]['point']['daa'] += 1
        with self.assertRaises(ValueError):
            fence.review(reads,self.profile,fence.canonical(data))
