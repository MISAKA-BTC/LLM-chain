import json
import unittest

from t13_exec_dispatch import MAX, MARK, audit, clock


def event(**kw):
    base = dict(genesisMs=500, originMs=1500, execMask='aaaaaaaaaaaaaaaa', lifetime=2,
                parent='a' * 128, daa=90, round=4, read=1, ns=500, slot=3, stable=True,
                rateClockMs=3000, clock='within-clock', outcome='empty-unsigned')
    return dict(base, **kw)


def line(**kw):
    return '2026 [INFO] ' + MARK + json.dumps(event(**kw)) + '\n'


class DispatchLog(unittest.TestCase):
    def test_probes_distinct_from_generated_and_selected(self):
        result = audit(['TX09_GENERATED {}', line(), line(read=2, ns=600, outcome='submitted'),
                        line(round=7, slot=6, ns=900, clock='protected', outcome='no-tx-permit')])
        self.assertEqual((result['polls'], result['observedRounds'], result['unobservedRounds']), (3, 2, 2))
        self.assertEqual(result['sameViewRetriesAfterEmpty'], 1)
        self.assertEqual(result['submittedAfterEmptyWithinRound'], 1)
        self.assertEqual(result['clockSamples'], {'within-clock': 2, 'protected': 1})
        self.assertNotIn('generated', result)

    def test_time_origin_overflow_and_control_calendar(self):
        for fields, expected in [
            (dict(round=0), (None, 'outside-origin')),
            (dict(round=MAX), (None, 'outside-origin')),
            (dict(round=1), (0, 'protected')),
            (dict(rateClockMs=None), (3, 'unavailable')),
            (dict(rateClockMs=2999), (3, 'ahead-of-clock')),
            (dict(rateClockMs=5999), (3, 'within-clock')),
            (dict(rateClockMs=6000), (3, 'expired')),
            (dict(execMask='fffffffffffffffe'), (3, 'no-control')),
            (dict(round=66, rateClockMs=65000, lifetime=63, execMask='fffffffffffffffe'), (65, 'within-clock')),
        ]:
            with self.subTest(fields=fields):
                self.assertEqual(clock(event(**fields)), expected)

    def test_no_heartbeat_or_daa_conversion(self):
        for daa in (0, 1, 316, MAX):
            self.assertEqual(clock(event(daa=daa, ns=MAX)), (3, 'within-clock'))

    def test_new_parent_and_candidate_recheck(self):
        result = audit([line(outcome='no-tx-permit'), line(read=2, daa=91, outcome='changed-parent',
                                                          stable=False, rateClockMs=None, clock='unavailable'),
                        line(read=3, daa=91, parent='b' * 128)])
        self.assertEqual(result['viewChangesWithinRound'], 2)
        self.assertEqual(result['unstable'], 1)

    def test_view_unavailable_once_per_round(self):
        pair = [line(outcome='view-unavailable'), line(read=2, outcome='view-unavailable')]
        self.assertEqual(audit(pair)['polls'], 2)
        with self.assertRaises(ValueError):
            audit(pair + [line(read=3)])

    def test_no_reopening_terminal_outcomes(self):
        for outcome in ('past-clock', 'production-error', 'submitted'):
            with self.assertRaises(ValueError):
                audit([line(outcome=outcome), line(read=2, parent='b' * 128)])

    def test_reject_missing_mixed_or_inconsistent_streams(self):
        for lines in ([], [line(read=2)], [line(), line()], [line(), line(read=2, ns=499)],
                      [line(), line(round=3, slot=2, clock='protected')], [line(), line(read=2, lifetime=4)],
                      [line(outcome='no-tx-permit'), line(read=2)], [line(read=i) for i in range(1, 7)],
                      [line(), 'TX09_CLOCK_UNAVAILABLE realtime EXEC poll'], [line(), MARK + '{'],
                      [line().replace('{', '{"ns": 3,')], [line(stable=False)], [line(slot=True)],
                      [line(daa=MAX+1)], [line(clock='expired')], [line(execMask='f' * 16)]):
            with self.subTest(lines=lines), self.assertRaises(ValueError):
                audit(lines)
