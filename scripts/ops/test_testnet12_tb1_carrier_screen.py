from unittest import TestCase

from testnet12_tb1_carrier_screen import screen
from testnet12_tb1_g1_adoption import INITIAL


class CarrierScreen(TestCase):
    def setUp(self):
        self.rows = [(i+1, 3*i, i//2, 0, i) for i in range(400)]
        self.cuts = dict(zip(('EXEC','PANEL'),INITIAL[:2],strict=True))
        self.rates = {k:(1,1,1,1) for k in self.cuts}
        self.windows = dict(EXEC=(136,143), PANEL=(144,152))

    def run_screen(self, **overrides):
        args = dict(occupied=set(), protected=set(), final_width=16,
                    role_phases=((288,342,48),))
        args.update(overrides)
        return screen(self.rows,self.cuts,self.rates,self.windows,**args)

    def test_initial_only_needs_no_next_committee(self):
        r = self.run_screen()
        self.assertEqual(r['status'], 'carrierRoomOnly')
        self.assertEqual(r['finalChild'], 297)
        self.assertFalse(r['signingAuthorized'] or r['reserved'])
        self.assertEqual(self.run_screen(final_width=13)['status'], 'finalCapacity')

    def test_role_is_not_displaced_by_final_or_publication(self):
        busy = {320,321}
        r = self.run_screen(occupied=busy)
        self.assertEqual(r['status'], 'finalCapacity')
        self.assertNotIn('countedEdges', r)
        self.assertEqual(busy,{320,321})
        self.assertEqual(self.run_screen(protected={320,321,322,323})['status'], 'panelPublication')
        self.assertEqual(self.run_screen()['status'], 'carrierRoomOnly')

    def test_fixed_close_is_not_moved_or_retried(self):
        for slot in (0,269,286):
            result = self.run_screen(protected={slot})
            self.assertEqual(result['status'], 'occupied')
            self.assertEqual(result['edge'], slot)

    def test_same_edges_are_not_available_twice(self):
        self.cuts['EXEC'] = (*self.cuts['PANEL'][:5],269)
        result = self.run_screen()
        self.assertEqual(result['status'], 'stageCapacity')
        self.assertLess(result['available'], result['required'])

    def test_separate_joint_ready_receipt_child(self):
        self.assertEqual(self.run_screen(occupied=set(range(264,268)))['status'],'jointCapacity')
        self.assertEqual(self.run_screen(occupied=set(range(264,267)))['status'],'carrierRoomOnly')

    def test_orphan_and_invalid_capacity_are_rejected(self):
        with self.assertRaises(ValueError):
            self.run_screen(role_phases=((288,342,48),(341,360,4)))
        with self.assertRaises(ValueError):
            self.run_screen(protected={True})
        del self.rows[210]
        with self.assertRaises(ValueError):
            self.run_screen()

    def test_vss_headroom_cannot_move_an_exclusive_close(self):
        empty = {name: [set() for _ in range(4)] for name in ('EXEC','PANEL','ROLE')}
        self.assertEqual(self.run_screen(occupied=set(range(310,330)))['status'], 'roleCapacity')
        self.assertEqual(self.run_screen(occupied=set(range(310,330)), stage_blocks=empty)['status'],
                         'carrierRoomOnly')
        self.assertEqual(self.run_screen(occupied={269}, stage_blocks=empty)['status'], 'occupied')
        empty['ROLE'][0] = set(range(310,330))
        self.assertEqual(self.run_screen(stage_blocks=empty)['status'], 'roleCapacity')

    def test_short_horizon_cannot_borrow_future_role_room(self):
        self.rows = self.rows[:310]
        self.assertEqual(self.run_screen()['status'], 'panelPublication')
