"""In-memory unit fixtures only. These are not four-node measurements."""
from copy import deepcopy
import unittest

from itertools import count
if __package__:
    from . import mainnet_parallel_compare as gate
else:
    import mainnet_parallel_compare as gate


def fake_hash(n):
    return f'{n:064x}'


def fixture():
    nodes = ['n1', 'n2', 'n3', 'n4']
    setup = dict(gate.PLAN, nodes=nodes, hardware_sha256=fake_hash(1), limits_sha256=fake_hash(2),
                 profile_sha256=fake_hash(3), instrumentation_sha256=fake_hash(4),
                 limits={k: 100000 for k in gate.PEAKS}, parallelism=dict.fromkeys(gate.TARGETS, 2))
    state = dict.fromkeys(gate.ROOTS, 'f'*128)
    node = dict(limits_respected=True, continuous=True, journal_missing=0, journal_duplicates=0,
                journal_root='e'*128, points={p: state.copy() for p in ('drained', 'restart', 'reorg', 'pruned_ibd')},
                **dict.fromkeys(gate.TOTALS + gate.PEAKS, 100))
    ids = count(1)
    def runs(serial):
        for target, rate, fault in gate.CASES:
            for rep in gate.REPEATS:
                events = [[10, 50, False]] * (120*rate)
                events[20*rate] = [10, 100050, False]
                events[20*rate+1] = [40 if serial else 20, 50, False]
                yield dict(target=target, pairs_per_s=rate, fault=fault, repeat=rep, parallelism=1 if serial else 2,
                           input_sha256=fake_hash(rate), initial_state_sha256=fake_hash(8),
                           fault_schedule_sha256=fake_hash(gate.FAULTS.index(fault)+5),
                           evidence_sha256=fake_hash(next(ids)), fault_observed=True, recovered=True,
                           events=events, observed_us=60*gate.US, offered=len(events), completed=len(events),
                           rejected=0, remaining=0, deadline_misses=0, palw_completed=80,
                           nodes={k: deepcopy(node) for k in nodes})
    return [dict(schema='mainnet-parallel-v1', commit=gate.BASE if serial else '1'*40,
                 binary_sha256=fake_hash(1 if serial else 2), setup=deepcopy(setup), runs=list(runs(serial)))
            for serial in (True, False)]


class Compare(unittest.TestCase):
    def setUp(self):
        self.base, self.trial = fixture()

    def compare(self):
        return gate.evaluate(self.base, self.trial)

    def t12_inputs(self):
        for doc in (self.base, self.trial):
            doc.update(schema='t12-parallel-v2', commit=self.trial['commit'], binary_sha256=self.trial['binary_sha256'])
            for row in doc['runs']:
                for node in row['nodes'].values():
                    node['verification_units'] = 300
                    for point in node['points'].values():
                        point.update(dict.fromkeys(gate.T12_ROOTS, 'b'*128))
                    node['points']['archival_ibd'] = node['points']['pruned_ibd'].copy()

    def test_t12_width_requires_single_binary_and_matches_ledger(self):
        self.t12_inputs()
        self.assertEqual(gate.evaluate(self.base, self.trial, 'width')['status'], 'PASS')
        self.base['binary_sha256'] = fake_hash(9)
        with self.assertRaisesRegex(ValueError, 'executable'):
            gate.evaluate(self.base, self.trial, 'width')

    def test_t12_four_matching_nodes_cannot_hide_different_deadlines(self):
        self.t12_inputs()
        for node in self.trial['runs'][0]['nodes'].values():
            node['points']['drained']['deadlines'] = 'a'*128
        with self.assertRaisesRegex(ValueError, 'roots'):
            gate.evaluate(self.base, self.trial, 'width')

    def test_t12_archival_accounting_and_utxo_are_required(self):
        self.t12_inputs()
        node = self.trial['runs'][-1]['nodes']['n3']
        for field in ('accounting', 'utxo'):
            previous = node['points']['archival_ibd'].pop(field)
            with self.assertRaisesRegex(KeyError, field):
                gate.measurements(self.trial['runs'][-1], self.trial['setup'], 'width')
            node['points']['archival_ibd'][field] = previous

    def test_t12_zero_verification_fleet_is_not_a_signature_run(self):
        self.t12_inputs()
        row = next(r for r in self.trial['runs'] if r['target'] == 'signatures')
        for node in row['nodes'].values():
            node['verification_units'] = 0
        with self.assertRaisesRegex(ValueError, 'signature verification'):
            gate.measurements(row, self.trial['setup'], 'width')

    def test_t12_delta_pins_next_source_and_accounts_verification(self):
        self.t12_inputs()
        self.base.update(commit=gate.T12_BASE, binary_sha256=fake_hash(1))
        for row in self.base['runs']:
            row['parallelism'] = 2
        for row in self.trial['runs'][:5]:
            row['nodes']['n4']['verification_units'] += 1
        result = gate.evaluate(self.base, self.trial, 'delta')
        self.assertEqual(result['status'], 'FAIL')
        self.assertIn(['tb1', 1, 'delay', 'n4/verification_units'], result['failures'])
        self.base['commit'] = gate.BASE
        with self.assertRaisesRegex(ValueError, 'commit'):
            gate.evaluate(self.base, self.trial, 'delta')

    def test_fixed_matrix_exact_tolerance(self):
        for row in self.trial['runs'][:5]:
            row['nodes']['n1']['cpu_us'] = 102
        result = self.compare()
        self.assertEqual(result['status'], 'PASS')
        self.assertEqual(len(result['comparisons']), 66)
        m = result['comparisons'][0]['medians_baseline_candidate']
        self.assertEqual(m['fleet/cpu_us'], [400, 402])
        self.assertAlmostEqual(m['fleet/cpu_us/completion'][1], 402/120)

    def test_missing_repeat(self):
        self.trial['runs'].pop()
        with self.assertRaisesRegex(ValueError, 'incomplete'):
            self.compare()

    def test_baseline_variation_prevents_pass(self):
        self.base['runs'][1]['nodes']['n1']['cpu_us'] = 103
        self.assertEqual(self.compare()['status'], 'HOLD')

    def test_individual_regression_hidden_by_fleet(self):
        for row in self.trial['runs'][:5]:
            row['nodes']['n1']['db_read_bytes'] += 1
            row['nodes']['n2']['db_read_bytes'] -= 1
        result = self.compare()
        self.assertEqual(result['status'], 'FAIL')
        self.assertIn(['tb1', 1, 'delay', 'n1/db_read_bytes'], result['failures'])

    def test_latency_wait_and_palw(self):
        for row in self.trial['runs'][:5]:
            row['events'][21] = [40, 50, False]
            row['events'][:10] = [[15, 70, False]]*10
            row['palw_completed'] -= 1
        actual = {failure[-1] for failure in self.compare()['failures']}
        self.assertEqual(actual, {'p95_us','p99_us','control_wait_us','palw_per_s'})

    def test_one_bad_node_or_trial_fails(self):
        row = self.trial['runs'][0]
        for obj, key, value in (
            (self.trial['setup'], 'hardware_sha256', fake_hash(55)),
            (row, 'input_sha256', fake_hash(55)),
            (row, 'fault_schedule_sha256', fake_hash(55)),
            (row, 'observed_us', 60*gate.US+2), (row, 'remaining', 1), (row, 'recovered', False), (row, 'fault_observed', False),
            (row, 'evidence_sha256', self.base['runs'][2]['evidence_sha256']),
            (row, 'events', row['events'][:-1]), (row, 'nodes', {}),
            (row['nodes']['n3'], 'cpu_us', True), (row['nodes']['n2'], 'journal_duplicates', 1),
            (row['nodes']['n1'], 'continuous', False), (row['nodes']['n4'], 'queue_peak', 100001),
            (row['nodes']['n2']['points']['drained'], 'obligations', 'b'*128),
        ):
            with self.subTest(key=key):
                old = obj[key]
                obj[key] = value
                with self.assertRaises(ValueError):
                    self.compare()
                obj[key] = old

    def test_first_added_miss_or_rejection_fails_before_medians(self):
        row = self.trial['runs'][0]
        row['deadline_misses'] = 1
        row['events'][37] = [10, 50, True]
        with self.assertRaisesRegex(ValueError, 'deadline'):
            self.compare()
        row.update(deadline_misses=0, completed=119, rejected=1)
        row['events'][37] = [None, None, False]
        with self.assertRaisesRegex(ValueError, 'rejection'):
            self.compare()

    def test_ibd_reference_is_compared_even_if_all_four_nodes_agree(self):
        for node in self.trial['runs'][-1]['nodes'].values():
            node['points']['pruned_ibd']['state'] = 'a'*128
        with self.assertRaisesRegex(ValueError, 'roots'):
            self.compare()


if __name__ == '__main__':
    unittest.main()
