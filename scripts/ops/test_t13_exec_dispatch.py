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

    def test_interrupted_read_returns_to_original_view(self):
        for reason in ('changed-parent', 'changed-daa', 'changed-generation'):
            first = line(wake='initial', arrivals=[1, 2, 3], outcome=reason)
            retry = line(read=2, wake='retry-changed', arrivals=[1, 2, 3], outcome='submitted')
            result = audit([first, retry])
            self.assertEqual(result['wakeReasons'], {'initial': 1, 'retry-changed': 1})
            self.assertEqual(result['viewChangesWithinRound'], 0)
            self.assertEqual(result['submittedAfterEmptyWithinRound'], 0)
            self.assertEqual(result['lastOutcomeByRound'], {'submitted': 1})

    def test_interruption_is_not_a_permit_refusal_or_a_second_reader_retry(self):
        def probe(n, wake, outcome, **kw):
            return line(read=n, wake=wake, arrivals=[1, 2, 3], outcome=outcome, **kw)
        first = probe(1, 'initial', 'changed-daa')
        retry = probe(2, 'retry-changed', 'no-tx-permit')
        for rows in (
            [line(outcome='changed-parent'), line(read=2)],
            [first, probe(2, 'retry-changed', 'submitted', daa=99)],
            [first, retry, probe(3, 'retry-changed', 'submitted')],
            [probe(1, 'initial', 'view-unavailable'), probe(2, 'retry-view', 'changed-parent'),
             probe(3, 'retry-changed', 'view-unavailable'), probe(4, 'retry-view', 'submitted')],
        ):
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                audit(rows)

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

    def test_empty_wake_binds_publication_and_allows_replacement_at_equal_generation(self):
        for outcome in ('empty-unsigned', 'deferred-unsigned'):
            first = line(wake='initial', arrivals=[1, 2, 3], outcome=outcome,
                         emptyGeneration=7, publicationChange=None)
            for change in ([7, 8, False], [7, 7, True]):
                second = line(read=2, wake='new-publication', arrivals=[1, 2, 3],
                              outcome='submitted', emptyGeneration=None, publicationChange=change)
                report = audit([first, second])
                self.assertEqual(report['viewChangesWithinRound'], 1)
                self.assertEqual(report['sameViewRetriesAfterEmpty'], 0)
                self.assertEqual(report['wakeReasons']['new-publication'], 1)

    def test_publication_hint_requires_the_previous_unsigned_sample(self):
        first = line(wake='initial', arrivals=[1, 2, 3], emptyGeneration=7, publicationChange=None)
        def probe(change, **kw):
            return line(read=2, wake='new-publication', arrivals=[1, 2, 3],
                        emptyGeneration=None, publicationChange=change, outcome='submitted', **kw)
        for bad in (None, [6, 7, True], [7, 7, False], [7, 8, 1], [7, True, True], [7, 8]):
            with self.assertRaises(ValueError):
                audit([first, probe(bad)])
        for bad in (probe([7, 8, False], daa=91), line(read=2, wake='new-publication', arrivals=[1, 2, 3])):
            with self.assertRaises(ValueError):
                audit([first, bad])
        for outcome in ('no-tx-permit', 'already-used', 'production-error', 'submitted', 'view-unavailable'):
            with self.assertRaises(ValueError):
                audit([line(wake='initial', arrivals=[1, 2, 3], emptyGeneration=None,
                            publicationChange=None, outcome=outcome), probe([7, 8, True])])

    def test_template_revision_reopens_empty_once_without_new_admissions(self):
        rows = [line(wake='initial', arrivals=[9, 4, 21]),
                line(read=2, wake='template-only', arrivals=[9, 4, 22])]
        # The producer reports demand. Template-only is an audit classification.
        with self.assertRaises(ValueError):
            audit(rows)
        rows[1] = line(read=2, wake='demand', arrivals=[9, 4, 22])
        rows.append(line(read=3, wake='candidate-lost', arrivals=[9, 4, 22]))
        rows.append(line(read=4, wake='demand', arrivals=[10, 4, 22], outcome='submitted'))
        result = audit(rows)
        self.assertEqual(result['wakeReasons'], {'initial': 1, 'template-only': 1, 'candidate-lost': 1, 'demand': 1})
        self.assertEqual(result['submittedAfterEmptyWithinRound'], 1)
        self.assertEqual(audit([line()])['wakeReasons'], {'unobserved': 1})

    def test_wake_requires_consistent_view_reason_and_complete_evidence(self):
        first = line(wake='initial', arrivals=[1, 2, 3])
        retry = line(read=2, wake='retry-view', arrivals=[1, 2, 3])
        moved = line(read=2, wake='new-view', daa=92, arrivals=[1, 2, 3])
        self.assertEqual(audit([first, moved])['wakeReasons']['new-view'], 1)
        missing = line(wake='initial', arrivals=[1, 2, 3], outcome='view-unavailable')
        self.assertEqual(audit([missing, retry])['wakeReasons']['retry-view'], 1)
        for other in [retry, line(read=2), line(read=2, wake='demand', arrivals=[1, 2, 3]),
                      line(read=2, wake='candidate-lost', daa=92, arrivals=[1, 2, 3]),
                      line(read=2, wake='new-view', arrivals=[1, 2, 4])]:
            with self.assertRaises(ValueError):
                audit([first, other])
        for arrivals in [[1, 2], [1, 2, True], [1, 2, MAX + 1], '123', None]:
            with self.assertRaises(ValueError):
                audit([line(wake='initial', arrivals=arrivals)])

    def test_round_summary_counts_retries_once_and_never_infers_missing_seconds(self):
        rows = [line(wake="initial", arrivals=[2, 5, 1], outcome="deferred-unsigned"),
                line(read=2, wake="candidate-lost", arrivals=[2, 5, 1], outcome="submitted"),
                line(round=6, slot=5, wake="initial", arrivals=[2, 5, 1], outcome="slice-slot",
                     rateClockMs=5000),
                line(round=8, slot=7, wake="initial", arrivals=[3, 5, 1], outcome="no-tx-permit",
                     clock="ahead-of-clock", rateClockMs=5000),
                line(round=9, slot=8, wake="initial", arrivals=[3, 5, 1], outcome="changed-daa",
                     clock="protected", rateClockMs=None, stable=False)]
        result = audit(rows)
        self.assertEqual((result["polls"], result["observedRounds"], result["unobservedRounds"]), (5, 4, 2))
        self.assertEqual(result["lastClockByRound"], {"within-clock": 2, "ahead-of-clock": 1, "unstable": 1})
        self.assertEqual(result["lastOutcomeByRound"], {"submitted": 1, "slice-slot": 1, "no-tx-permit": 1, "changed-daa": 1})
        self.assertEqual(result["submittedAfterEmptyWithinRound"], 1)
        with self.assertRaises(ValueError):
            audit([line(outcome="slice-slot"), line(read=2)])
