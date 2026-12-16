import random
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_inference_timing import match_paid_starts, measure_model_cadence, measure_model_isolation


class PaidCadence(unittest.TestCase):
    def setUp(self):
        self.rows = []
        self.evidence = dict(genesis='fresh')
        for i, name in enumerate(('first', 'second')):
            claim = f'claim{i}'
            self.evidence[name] = dict(claim=claim, finalMarker=f'f{i}', award=f'a{i}', reservation=name,
                                       slot=i, execClose=f'close{i}', attempt=f'attempt-label{i}')
            for j, kind in enumerate(('inference_started', 'inference_finished', 'paid_ticket_evaluated')):
                self.rows.append(dict(role='miner', node_id='miner-0', genesis='fresh', boot_id='boot', timestamp_basis='occurrence',
                    kind=kind, host_monotonic_ns=str(i * 600_000_000_000 + j), job_id=name, attempt_id=f'attempt{i}',
                    attempt_label=f'attempt-label{i}', canonical_attempt=None, exec_slot=i, execution_anchor=f'close{i}', claim_id=claim if j == 2 else None,
                    details=dict(outcome='ok', qualified=True)))

    def test_interval_at_target_and_one_nanosecond_over(self):
        result = match_paid_starts(self.rows, self.evidence, 'wall')
        self.assertTrue(result['within600Seconds'])
        self.assertEqual(result['faultCadenceStatus'], 'UNOBSERVED')
        for r in self.rows[3:]:
            r['host_monotonic_ns'] = str(int(r['host_monotonic_ns']) + 1)
        observed = match_paid_starts(self.rows, self.evidence, 'wall')
        self.assertFalse(observed['within600Seconds'])
        self.assertTrue(observed['wallClockQualification'])

    def test_accelerated_chain_only_qualifies_functional_run(self):
        observed = match_paid_starts(self.rows, self.evidence, 'accelerated')
        self.assertTrue(observed['within600Seconds'])
        self.assertFalse(observed['wallClockQualification'])
        self.assertEqual(observed['chainClockMode'], 'accelerated')
        self.assertTrue(match_paid_starts(self.rows, self.evidence, 'wall')['wallClockQualification'])
        with self.assertRaises(ValueError):
            match_paid_starts(self.rows, self.evidence, 'unknown')

    def test_start_on_replaced_exec_anchor_cannot_shorten_selected_interval(self):
        for row in self.rows[3:]:
            row['host_monotonic_ns'] = str(int(row['host_monotonic_ns']) + 1)
        orphan = dict(self.rows[3], attempt_id='orphan', execution_anchor='previous-tip',
                      host_monotonic_ns='599000000000')
        measured = match_paid_starts([*self.rows, orphan], self.evidence, 'accelerated')
        self.assertEqual(measured['intervalNs'], 600_000_000_001)
        self.assertFalse(measured['within600Seconds'])

    def test_parallel_slots_and_different_miners_are_not_successor_intervals(self):
        same = dict(self.evidence, second=dict(self.evidence['second'], execClose='close0'))
        with self.assertRaisesRegex(ValueError, 'parallel slots'):
            match_paid_starts(self.rows[:3]+[dict(r, execution_anchor='close0') for r in self.rows[3:]], same, 'wall')
        with self.assertRaisesRegex(ValueError, 'same ordinary miner'):
            match_paid_starts(self.rows[:3]+[dict(r, node_id='miner-1') for r in self.rows[3:]], self.evidence, 'wall')

    def test_unreviewed_earlier_parallel_slot_cannot_hide_a_700_second_gap(self):
        for row in self.rows:
            row['host_monotonic_ns'] = str(int(row['host_monotonic_ns']) + 101_000_000_000)
        earlier = dict(self.rows[0], job_id='other-slot', exec_slot=1, attempt_id='parallel',
                       host_monotonic_ns='1000000000')
        with self.assertRaisesRegex(ValueError, 'complete selected EXEC'):
            match_paid_starts([earlier, *self.rows], self.evidence, 'wall')

    def test_interleaved_miner_and_retry_order_property(self):
        rng = random.Random(34001)
        for row in self.rows:
            row['host_monotonic_ns'] = str(int(row['host_monotonic_ns']) + 100)
        for _ in range(128):
            early = dict(self.rows[0], job_id='other', attempt_id='before', execution_anchor='prior',
                         host_monotonic_ns=str(rng.randrange(100)))
            inside = dict(early, attempt_id='retry', execution_anchor='intervening',
                          host_monotonic_ns=str(rng.randrange(101, 600_000_000_100)))
            batch = [early, inside, *self.rows]
            rng.shuffle(batch)
            with self.assertRaisesRegex(ValueError, 'another job'):
                match_paid_starts(batch, self.evidence, 'wall')
            inside.update(node_id='miner-1', boot_id='different')
            self.assertEqual(match_paid_starts(batch, self.evidence, 'wall')['intervalNs'], 600_000_000_000)

    def test_occurrence_timestamps_must_be_unsigned_decimal_strings(self):
        for stamp in ('-1', '+1', ' 1', '١', '1.5', True, None, 0):
            with self.subTest(stamp=stamp), self.assertRaisesRegex(ValueError, 'invalid inference'):
                match_paid_starts([dict(self.rows[0], host_monotonic_ns=stamp), *self.rows[1:]], self.evidence, 'wall')

    def test_receipts_without_new_actual_work_do_not_pass(self):
        for rows in ([], self.rows[3:], self.rows[1:], self.rows[:-1]):
            with self.subTest(rows=len(rows)), self.assertRaises(ValueError):
                match_paid_starts(rows, self.evidence, 'wall')

    def test_mismatched_claim_clock_retry_and_intervening_job_are_rejected(self):
        for index, diff in [(5, dict(claim_id='other')), (5, dict(boot_id='other')),
                            (3, dict(timestamp_basis='scheduled')), (3, dict(job_id='first'))]:
            rows = self.rows.copy()
            rows[index] = dict(rows[index], **diff)
            with self.subTest(diff=diff), self.assertRaises(ValueError):
                match_paid_starts(rows, self.evidence, 'wall')
        other = dict(self.rows[0], attempt_id='other', job_id='intervening', host_monotonic_ns='10')
        with self.assertRaises(ValueError):
            match_paid_starts([*self.rows, other], self.evidence, 'wall')


class ModelCadence(unittest.TestCase):
    def setUp(self):
        self.limit = 600_000_000_000
        jobs, self.rows = [], []
        for i in range(6):
            job = dict(reservation=f'job-{i}', registration='registration', slot=i,
                       descriptor='descriptor', execClose=f'anchor-{i}')
            jobs.append(job)
            self.rows.append(dict(kind='inference_started', role='miner', worker_path='paid_hex64',
                node_id='miner-1', genesis='genesis', network_id='network', boot_id='boot',
                producer_id='producer', owner_id='owner', model_id='model-A', inventory_root='inventory-A',
                timestamp_basis='occurrence', job_id_basis='signed_exec_slot_reservation', identity_complete=True,
                host_monotonic_ns=str(10 + i * self.limit), job_id=job['reservation'],
                registration_id=job['registration'], descriptor=job['descriptor'],
                exec_slot=str(i), execution_anchor=job['execClose']))
        boundary = 10 + 5 * self.limit // 2
        self.review = dict(jobs=jobs, nodeId='miner-1', miner='producer', owner='owner',
                           model='model-A', inventory='inventory-A', genesis='genesis',
                           network='network', clock='CLOCK_MONOTONIC', bootId='boot',
                           phases={'before': [1, boundary], 'fault': [boundary, 20 + 5 * self.limit]})

    def test_nearest_rank_p99_is_distinct_from_p95_and_max(self):
        jobs, rows = [], []
        start = 10
        for i in range(101):
            start += i
            job = dict(self.review['jobs'][0], reservation=f'job-{i}', execClose=f'anchor-{i}')
            jobs.append(job)
            rows.append(dict(self.rows[0], job_id=job['reservation'], execution_anchor=job['execClose'],
                             host_monotonic_ns=str(start)))
        review = dict(self.review, jobs=jobs, phases={'all': [1, start]})
        result = measure_model_cadence(rows, review)
        self.assertEqual([result[key] for key in ('p50Ns', 'p95Ns', 'p99Ns', 'maxNs')], [50, 95, 99, 100])

    def test_boundary_breach_cannot_be_hidden_by_phase_split_or_retry(self):
        result = measure_model_cadence(self.rows, self.review)
        self.assertEqual(result['status'], 'OBSERVED_WITHIN_TARGET')
        self.assertFalse(result['publicQualification'])
        self.assertEqual(result['phases']['fault']['boundaryIntervals'], [2])
        for r in self.rows[3:]:
            r['host_monotonic_ns'] = str(int(r['host_monotonic_ns']) + 1)
        retry = dict(self.rows[2], host_monotonic_ns=str(11 + 2 * self.limit))
        result = measure_model_cadence([retry, *self.rows], self.review)
        self.assertEqual(result['status'], 'EXCEEDED')
        self.assertEqual(result['exceededIntervals'], [2])
        self.assertEqual((result['p50Ns'], result['p95Ns'], result['maxNs']),
                         (self.limit, self.limit + 1, self.limit + 1))

    def test_missing_wrong_or_unreviewed_start_cannot_fill_a_slot(self):
        for change in (dict(node_id='other'), dict(boot_id='other'), dict(registration_id='other'),
                       dict(model_id='model-B'), dict(inventory_root='inventory-B'),
                       dict(producer_id='another'), dict(owner_id=None),
                       dict(execution_anchor='old'), dict(descriptor='other'), dict(_fixture=True)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                measure_model_cadence([dict(self.rows[0], **change), *self.rows[1:]], self.review)
        with self.assertRaises(ValueError):
            measure_model_cadence([*self.rows, dict(self.rows[1], job_id='extra')], self.review)

    def test_interleaved_slots_do_not_hide_a_slow_successor_or_fill_a_phase(self):
        for i in (0, 1, 2):
            self.review['jobs'][i]['execClose'] = self.rows[i]['execution_anchor'] = 'parallel'
        self.rows[0]['host_monotonic_ns'], self.rows[1]['host_monotonic_ns'] = (
            self.rows[1]['host_monotonic_ns'], self.rows[0]['host_monotonic_ns'])
        result = measure_model_cadence(self.rows, self.review)
        self.assertEqual(result['intervalsNs'], [3*self.limit, self.limit, self.limit])
        self.assertEqual(result['insufficientPhases'], ['before'])
        self.assertEqual(result['status'], 'EXCEEDED')
        for i in range(3, 6):
            self.review['jobs'][i]['execClose'] = self.rows[i]['execution_anchor'] = 'parallel'
        one = measure_model_cadence(self.rows, self.review)
        self.assertEqual((one['status'], one['startsNs'], one['maxNs']), ('INSUFFICIENT', [10], None))
        self.review['jobs'][2]['slot'] = 0
        with self.assertRaisesRegex(ValueError, 'share an EXEC slot'):
            measure_model_cadence(self.rows, self.review)

    def test_short_fault_and_truncated_capture_are_inconclusive(self):
        self.review['phases']['short'] = [self.limit, 2 * self.limit]
        result = measure_model_cadence(self.rows, self.review)
        self.assertEqual(result['insufficientPhases'], ['short'])
        self.assertEqual(result['status'], 'INSUFFICIENT')
        del self.review['phases']['short']
        self.review['phases']['fault'][1] += self.limit
        self.assertEqual(measure_model_cadence(self.rows, self.review)['status'], 'INSUFFICIENT')


    def test_isolation_requires_both_workers_all_phases_and_a_continuous_clock(self):
        phases = ('before', 'voting', 'activation', 'parallel', 'fault/queue', 'stopVote', 'afterStop')
        windows = {name: [i * 3 * self.limit + 1, (i + 1) * 3 * self.limit + 1] for i, name in enumerate(phases)}
        control = dict(self.review, phases=windows, jobs=[])
        candidate = dict(control, phases={'parallel': windows['parallel']}, jobs=[], nodeId='miner-2',
                         model='model-B', inventory='inventory-B', miner='producer-B')
        rows = []
        for side, indexes in ((control, range(21)), (candidate, range(9, 12))):
            for i in indexes:
                slot = 0 if side is control else 1
                job = dict(self.review['jobs'][0], slot=slot, execClose=f'anchor-{i}', reservation=f"{side['model']}-{i}")
                side['jobs'].append(job)
                rows.append(dict(self.rows[0], job_id=job['reservation'], exec_slot=str(slot), execution_anchor=job['execClose'],
                                 host_monotonic_ns=str(10 + i * self.limit), node_id=side['nodeId'],
                                 model_id=side['model'], inventory_root=side['inventory'], producer_id=side['miner']))
        faults = ['fault/queue']
        report = measure_model_isolation(rows, control, candidate, faults)
        self.assertEqual(report['status'], 'OBSERVED_WITHIN_TARGET')
        self.assertFalse(report['publicQualification'])
        self.assertEqual(report['faultCadence']['fault/queue'],
                         dict(status='OBSERVED_WITHIN_TARGET', maxIntervalNs=self.limit, targetNs=self.limit,
                              intervalIndexes=[11, 12, 13, 14]))
        short = dict(control, phases=dict(windows, **{'fault/queue': [12*self.limit+1, 14*self.limit+1]}))
        incomplete = measure_model_isolation(rows, short, candidate, faults)
        self.assertEqual(incomplete['status'], 'INSUFFICIENT')
        self.assertEqual(incomplete['faultCadence']['fault/queue']['status'], 'INSUFFICIENT')
        rows[12]['host_monotonic_ns'] = str(11 + 12 * self.limit)
        exceeded = measure_model_isolation(rows, control, candidate, faults)
        self.assertEqual(exceeded['faultCadence']['fault/queue']['status'], 'EXCEEDED')
        self.assertEqual(exceeded['faultCadence']['fault/queue']['maxIntervalNs'], self.limit + 1)
        rows[12]['host_monotonic_ns'] = str(10 + 12 * self.limit)
        for other, expected in ((dict(candidate, bootId='other'), faults), (candidate, faults + ['fault/io']),
                                (dict(candidate, phases={'parallel': windows['voting']}), faults)):
            with self.assertRaises(ValueError):
                measure_model_isolation(rows, control, other, expected)
        candidate['jobs'][0]['slot'], rows[-3]['exec_slot'] = 0, '0'
        with self.assertRaisesRegex(ValueError, 'same EXEC slot'):
            measure_model_isolation(rows, control, candidate, faults)
        candidate['jobs'][0]['slot'], rows[-3]['exec_slot'] = 1, '1'
        rows[-1]['host_monotonic_ns'] = str(int(rows[-1]['host_monotonic_ns']) + 1)
        self.assertEqual(measure_model_isolation(rows, control, candidate, faults)['status'], 'EXCEEDED')
