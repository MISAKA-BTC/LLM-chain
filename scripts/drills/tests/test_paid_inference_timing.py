import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_inference_timing import match_paid_starts


class PaidCadence(unittest.TestCase):
    def setUp(self):
        self.rows = []
        self.evidence = dict(genesis='fresh')
        for i, name in enumerate(('first', 'second')):
            claim = f'claim{i}'
            self.evidence[name] = dict(claim=claim, finalMarker=f'f{i}', award=f'a{i}', reservation=name,
                                       slot=i, execClose=f'close{i}', attempt=f'attempt-label{i}')
            for j, kind in enumerate(('inference_started', 'inference_finished', 'paid_ticket_evaluated')):
                self.rows.append(dict(role='miner', genesis='fresh', boot_id='boot', timestamp_basis='occurrence',
                    kind=kind, host_monotonic_ns=str(i * 600_000_000_000 + j), job_id=name, attempt_id=f'attempt{i}',
                    attempt_label=f'attempt-label{i}', canonical_attempt=None, exec_slot=i, execution_anchor=f'close{i}', claim_id=claim if j == 2 else None,
                    details=dict(outcome='ok', qualified=True)))

    def test_interval_at_target_and_one_nanosecond_over(self):
        self.assertTrue(match_paid_starts(self.rows, self.evidence, 'wall')['within600Seconds'])
        for r in self.rows[3:]:
            r['host_monotonic_ns'] = str(int(r['host_monotonic_ns']) + 1)
        self.assertFalse(match_paid_starts(self.rows, self.evidence, 'wall')['within600Seconds'])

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
