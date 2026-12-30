"""Synthetic evidence only. No Devnet is started."""
import unittest

if __package__:
    from . import t13_parallel_compare as gate
    from .mainnet_parallel_test import fixture
else:
    import t13_parallel_compare as gate
    from mainnet_parallel_test import fixture


def documents():
    serial, parallel = fixture()
    for doc in serial, parallel:
        doc.update(schema=gate.SCHEMA, session='isolated-1', genesis='a'*128,
                   commit=parallel['commit'], binary_sha256=parallel['binary_sha256'])
        for row in doc['runs']:
            row['session'] = doc['session']
            for node in row['nodes'].values():
                node.update(genesis=doc['genesis'], commit=doc['commit'], binary_sha256=doc['binary_sha256'],
                            profile_sha256=doc['setup']['profile_sha256'], verification_units=300)
                for point in node['points'].values():
                    point.update(dict.fromkeys(('utxo', 'accounting', 'deadlines'), 'b'*128))
                node['points']['archival_ibd'] = node['points']['pruned_ibd'].copy()
    return serial, parallel


class Width(unittest.TestCase):
    def setUp(self):
        self.serial, self.parallel = documents()

    def compare(self):
        return gate.evaluate(self.serial, self.parallel)

    def test_width_comparison_preserves_identity_and_old_modes_reject_it(self):
        result = self.compare()
        self.assertEqual(result['status'], 'PASS')
        self.assertEqual(len(result['comparisons']), 66)
        for key in ('session', 'commit', 'binary_sha256', 'genesis'):
            self.assertEqual(self.serial[key], result[key])
        for mode in None, 'width', 'delta':
            with self.assertRaisesRegex(ValueError, 'schema'):
                gate.matrix.evaluate(self.serial, self.parallel, mode)

    def test_whole_document_substitution(self):
        for key, substitute in [('session', 'isolated-2'), ('genesis', 'b'*128),
                                ('commit', 'c'*40), ('binary_sha256', 'd'*64)]:
            with self.subTest(key=key):
                original = self.parallel[key]
                for value in (substitute, original):
                    self.parallel[key] = value
                    for row in self.parallel['runs']:
                        if key == 'session':
                            row[key] = value
                        else:
                            for node in row['nodes'].values():
                                node[key] = value
                    if value == substitute:
                        with self.assertRaisesRegex(ValueError, 'between widths'):
                            self.compare()

    def test_single_mixed_run_or_node_and_reused_evidence_are_rejected(self):
        row = self.parallel['runs'][3]
        node = row['nodes']['n2']
        for obj, key, value in [
            (self.parallel, 'schema', 'mainnet-parallel-v1'),
            (self.serial, 'schema', 't12-parallel-v2'),
            (self.parallel['setup'], 'hardware_sha256', 'b'*64),
            (row, 'session', 'isolated-2'), (node, 'genesis', 'f'*128),
            (node, 'commit', 'c'*40), (node, 'binary_sha256', 'd'*64),
            (node, 'profile_sha256', 'a'*64), (row, 'parallelism', 1),
            (row, 'evidence_sha256', self.serial['runs'][0]['evidence_sha256']),
            (self.serial['runs'][2], 'parallelism', 2),
            (self.parallel['setup']['parallelism'], 'market', 1),
        ]:
            with self.subTest(key=key):
                old, obj[key] = obj[key], value
                with self.assertRaises(ValueError):
                    self.compare()
                obj[key] = old

    def test_complete_matrix_and_all_four_nodes_are_required(self):
        row = self.parallel['runs'].pop()
        with self.assertRaisesRegex(ValueError, 'incomplete matrix'):
            self.compare()
        self.parallel['runs'].append(row)
        del row['nodes']['n3']
        with self.assertRaisesRegex(KeyError, 'n3'):
            self.compare()

    def test_db_requires_archival_and_rejects_equal_but_wrong_pruned_state(self):
        row = self.parallel['runs'][-1]
        points = row['nodes']['n2']['points']
        archived = points.pop('archival_ibd')
        with self.assertRaisesRegex(ValueError, 'archival_ibd'):
            self.compare()
        points['archival_ibd'] = archived
        for node in row['nodes'].values():
            node['points']['pruned_ibd']['accounting'] = 'a'*128
        with self.assertRaisesRegex(ValueError, 'roots'):
            self.compare()

    def test_unstable_baseline_is_held_and_no_improvement_still_fails(self):
        self.serial['runs'][0]['nodes']['n1']['cpu_us'] += 4
        self.assertEqual(self.compare()['status'], 'HOLD')
        for row in self.parallel['runs'][:5]:
            row['events'][21] = [40, 50, False]
        result = self.compare()
        self.assertEqual(result['status'], 'FAIL')
        self.assertIn(['tb1', 1, 'delay', 'control_wait_us'], result['failures'])


if __name__ == '__main__':
    unittest.main()
