"""Unsigned checks only. No keys or network."""
import json
from pathlib import Path
from unittest import TestCase

from testnet12_tb1_edge_worker import calendar_check as check


class WindowTests(TestCase):
    def setUp(self):
        base = Path(check.__file__).parent
        trial = json.loads((base / 'trial.json').read_bytes())
        spec = json.loads((base / 'trial-spec.json').read_bytes())
        self.rules = dict(daa_after_start=trial['successor_windows'], max_shift=15,
                          blue_after_result=trial['successor'], follow_plan=spec['follow_plan'])
        self.services = spec['services']
        self.rows = [(str(i+1), 1060+i, 500+i//2, 0, str(i)) for i in range(600)]

    def run_case(self, busy=(), *, width=16):
        return check.timing(self.rows, self.rules, self.services, 1000, 500, 15,
                            busy=busy, cho_daa=500, clock=dict(notice=3799),
                            post=dict(notice_width_daa=3799-width))

    def test_selected_path(self):
        result = self.run_case()
        self.assertEqual(result['status'], 'timingOnly')
        self.assertFalse(result['signingAuthorized'] or result['launchAuthorized'])
        self.assertGreaterEqual(result['slackDaa'], 0)

    def test_original_collision(self):
        self.assertEqual(self.run_case({315,316,317})['status'], 'noOriginal')

    def test_g14_collision(self):
        self.assertEqual(self.run_case({330,331,332})['status'], 'noG14')

    def test_final_collision(self):
        self.assertEqual(self.run_case({336,337,338})['status'], 'lateFinal')

    def test_no_extension(self):
        self.assertEqual(self.run_case(width=8)['status'], 'lateFinal')

    def test_reorg(self):
        self.rows[301] = (*self.rows[301][:4], 'another-parent')
        with self.assertRaises(ValueError):
            self.run_case()

    def test_all_handover_phases(self):
        for phase in range(5):
            with self.subTest(phase=phase):
                rows = [(str(i+1), 1060+i, 500+i//2+(phase+1)//2, 0, str(i)) for i in range(600)]
                result = check.timing(rows, self.rules, self.services, 1000, 500, 15, busy=(),
                                      cho_daa=500+phase//2, clock=dict(notice=3799),
                                      post=dict(notice_width_daa=3783))
                self.assertEqual(result['phase'], phase)
                self.assertEqual(result['status'], 'timingOnly')

    def test_last_handover_with_advance_first_can_expire_panel_before_freeze(self):
        from copy import deepcopy
        original = deepcopy(self.rules)
        def screen(rules):
            result = check.paired_phase_screen(rules, self.services, clock=dict(notice=3799),
                                               post=dict(notice_width_daa=3783))
            self.assertFalse(result['launchAuthorized'] or result['signingAuthorized'])
            rows = result['trials']
            self.assertEqual(len(rows), 320)
            return rows
        failed = [r for r in screen(self.rules) if r['status'] != 'timingOnly']
        self.assertEqual(len(failed), 64)
        self.assertTrue(all(r['panel']=='expired' and r['parity']==1 and r['phase'] in (3,4)
                            for r in failed))
        # Sensitivity only. The pre-existing calendar and exclusive end
        # remain untouched, including when replaying accepted transactions.
        alternative = deepcopy(self.rules)
        alternative['daa_after_start'][1][0] += 1
        self.assertTrue(all(r['status']=='timingOnly' and r['slack']>=1 for r in screen(alternative)))
        self.assertEqual(original, self.rules)

    def test_fast_daa_cannot_overtake_release(self):
        self.rows = [(str(i+1), 1060+i, 502+(i+1)//2, 0, str(i)) for i in range(600)]
        result = check.timing(self.rows, self.rules, self.services, 1000, 500, 15, busy=(),
                              cho_daa=502, clock=dict(notice=3799), post=dict(notice_width_daa=3783))
        self.assertEqual(result['status'], 'noFreeze')
        self.assertFalse(result['launchAuthorized'])


    def test_max_shift_floor_at_every_successor_boundary(self):
        from itertools import accumulate
        offsets = self.rules['blue_after_result']
        check.check_successor_floors(offsets, self.services, 15)
        for i, lane in enumerate(self.services):
            edges = [*accumulate(lane['phase_edges'], initial=lane['start_edges']), lane['first_freeze']]
            for j, edge in enumerate(edges):
                cuts = [list(c) for c in offsets]
                cuts[i][j] = edge + 1 - 15 + 1
                with self.subTest(lane=i, phase=j), self.assertRaises(ValueError):
                    check.check_successor_floors(cuts, self.services, 15)

    def test_paid_service_partition_rejects_original_overlap(self):
        # G5 accepted the handover at Blue 2812, DAA 1405. Its fixed
        # predecessor result admits these floors, but not joint service.
        old = [dict(lane, start_edges=start, phase_edges=[56,22,20,20])
               for lane,start in zip(self.services,(181,80,391))]
        check.check_successor_floors(self.rules['blue_after_result'], old, 15)
        with self.assertRaisesRegex(ValueError, 'VSS overlap'):
            check.check_paid_successor(self.rules['blue_after_result'], old, 15)

    def test_paid_service_partition_counts_endpoints_once(self):
        check.check_paid_successor(self.rules['blue_after_result'], self.services, 15)
        execute, panel, role = self.services
        self.assertEqual(panel['start_edges'] + sum(panel['phase_edges']), execute['start_edges'])
        self.assertEqual(execute['start_edges'] + sum(execute['phase_edges']), 299)
        for lane in (panel, execute):
            for edges, load in zip(lane['phase_edges'], (48,16,16,16), strict=True):
                self.assertGreaterEqual(edges-load, 3)
        # Add just one overlapping public carrier at either boundary.
        long_panel = dict(panel, phase_edges=[*panel['phase_edges'][:3], 20])
        with self.assertRaisesRegex(ValueError, 'PANEL/EXEC VSS overlap at successor edge 190'):
            check.check_paid_successor(self.rules['blue_after_result'], [execute,long_panel,role], 15)
        early_role = dict(role, start_edges=298)
        offsets = [*self.rules['blue_after_result'][:2], [280,329,348,364,380,544]]
        with self.assertRaisesRegex(ValueError, 'EXEC/ROLE VSS overlap at successor edge 299'):
            check.check_paid_successor(offsets, [execute,panel,early_role], 15)

    def test_generation_three_delay_was_not_covered_by_previous_traces(self):
        # Blue 1548 was the first child after handover. The previous result
        # arrived at 1528 instead of 1502. The suffix here is hypothetical.
        rows = [(str(i+1), 1548+i, 773+(i+1)//2, 0, str(i)) for i in range(600)]
        prior = dict(self.rules, blue_after_result=[
            [167,219,239,257,273,323],[66,115,134,150,167,339],[345,399,417,433,449,602]])
        old = [dict(lane, start_edges=start) for lane,start in zip(self.services,(134,28,391))]
        lanes = check.successor_trace(rows,'1',prior,old,1528,773,0,busy=set())
        self.assertEqual([lane['status'] for lane in lanes.values()], ['blueFloor','blueFloor','edgeLimit'])
        for shift in range(16):
            lanes = check.successor_trace(rows,'1',self.rules,self.services,1528,773,shift,busy=set())
            self.assertEqual([lane['status'] for lane in lanes.values()], ['timingOnly']*3)


class CapitalCalendarTests(TestCase):
    geometry = dict(allocationFromDaa=12, allocationEpochDaa=720, seasoningEpochs=1)

    def test_paid_pair_is_not_intrinsically_generation_five(self):
        trial = json.loads((Path(check.__file__).parent / 'trial.json').read_bytes())
        windows = []
        for n in range(1, 7):
            start = 141 + (n-1)*trial['service']
            release = trial['windows' if n == 1 else 'successor_windows'][0][0]
            windows.append((n, start, start+release-1))
        for submitted, expected in [(224,5), (731,5), (732,None)]:
            result = check.first_paid_window(self.geometry, submitted, windows, guard_daa=2)
            self.assertEqual(result['firstPossibleGeneration'], expected)
            self.assertFalse(result['launchAuthorized'] or result['signingAuthorized'])
        # An independently scheduled later opening can already have active
        # capital. Do not shorten the seasoning or the two-DAA guard.
        later = [(1,1454,1510), (2,1760,1820)]
        result = check.first_paid_window(self.geometry,224,later,guard_daa=2)
        self.assertEqual((result['promotionDaa'],result['prepareFromDaa'],result['firstPossibleGeneration']),
                         (1452,1454,1))

    def test_exact_close_is_too_late_and_invalid_inputs_fail_closed(self):
        def screen(rows, submitted=224):
            return check.first_paid_window(self.geometry,submitted,rows,guard_daa=2)
        self.assertIsNone(screen([(3,1410,1454)])['firstPossibleGeneration'])
        for rows in [[(1,5,9),(1,10,11)],[(1,5,9),(2,7,12)],[(True,5,9)]]:
            with self.assertRaises(ValueError):
                screen(rows)
        for daa in [11,True,2**64-1]:
            with self.assertRaises(ValueError):
                screen([],daa)


class WallTime(TestCase):
    def estimate(self, *, saved=0, prior=0, **updates):
        row = dict(steps=0, fromTip='a', tip='a', elapsedMs=1000, daa=10, intervalMs=0,
                   deltaDaa=0, diagnosticOnly=True, qualification=False, prepareDaa=30)
        last = dict(row, steps=20, tip='b', elapsedMs=4000, daa=20, deltaDaa=10, intervalMs=3000)
        last.update(updates)
        return check.wall_projection([row,last], prepare_daa=30, terminal_daa=40, setup_ms=7000,
                                     drive_ms=12000, saved_ms=saved, prior_elapsed_ms=prior)

    def test_strict_limit_and_savings_counted_once(self):
        self.assertEqual(self.estimate()['prepare'], dict(status='budgetRisk', estimateMs=7000))
        r = self.estimate(saved=500)
        self.assertEqual(r['prepare'], dict(status='estimateOnly', estimateMs=6500))
        self.assertEqual(r['terminal']['estimateMs'], 9500)
        self.assertFalse(r['qualification'] or r['launchAuthorized'] or r['signingAuthorized'])

    def test_no_progress_or_already_observed_never_forecasts_a_worker_start(self):
        self.assertEqual(self.estimate(daa=10,deltaDaa=0)['prepare']['status'], 'noProgress')
        self.assertEqual(self.estimate(daa=30,deltaDaa=20)['prepare']['status'], 'daaObserved')

    def test_retry_includes_earlier_consumption_once(self):
        r = self.estimate(saved=500, prior=500)
        self.assertEqual(r['prepare'], dict(status='budgetRisk', estimateMs=7000))
        self.assertEqual(r['terminal']['estimateMs'], 10000)
        for bad in [-1, True, 1.5]:
            with self.assertRaises(ValueError):
                self.estimate(prior=bad)

    def test_mixed_or_invalid_evidence(self):
        for update in [dict(fromTip='z'), dict(deltaDaa=8), dict(qualification=True),
                       dict(intervalMs=1),dict(saved=1001),dict(saved=True)]:
            with self.assertRaises(ValueError):
                self.estimate(**update)
