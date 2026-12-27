from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/'drills'))
from paid_model_admission_fleet import BASE, summarize
from testnet12_tb1_restore_fleet import inventory, registration_state, store


class Recovery(unittest.TestCase):
    def test_only_regular_files(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name).resolve()
            with self.assertRaises(ValueError):
                inventory(root)
            store(root/'s', {'k': 1})
            before = inventory(root)
            with self.assertRaises(FileExistsError):
                store(root/'s', {})
            (root/'s').write_bytes(b'new')
            self.assertNotEqual(inventory(root), before)
            (root/'link').symlink_to(root/'s')
            with self.assertRaises(ValueError):
                inventory(root)

    def setUp(self):
        self.models = [BASE]+[f'{i:0128x}' for i in range(1, 7)]
        self.row = dict(sink='B', daa=4, blue=8, virtual=4, parent='A', parentRoot='C')
        self.ids = list('abcdefgh')
        self.c = dict(status='observed', authorityEnrolled=True, commonAdmissionActive=True)
        self.cp = dict(block='B', genesis='G', daa=4, blue=8, parent='A', parentStateRoot='C', params='p', schedule='s')

    def observation(self, n):
        nodes = [dict(peer=p, sink='B', selectedDaa=4, virtualDaa=4, genesis='G',
                      params='p', schedule='s', importEpoch=0) for p in self.ids[:n]]
        readings = {}
        for model in self.models:
            admission = dict(self.c, model=dict(model=model, registeredTirInventoryRoot=None,
                                                effectiveAdmissionYes=None))
            reg = (dict(status='observed', isBaseClass=True, artifactRoot='r') if model == BASE
                   else dict(status='missing_class'))
            readings[model] = [dict(registration=reg, admission=admission,
                                    status='recovery_only' if model == BASE else 'missing_class')]
        committees = [dict(self.c) for _ in range(n)]
        return dict(observerCount=n, identity=dict(nodes=nodes, checkpoint=dict(self.cp)),
                    point=dict(block='B', daa=4, virtualDaa=4, nowDaa=5), committees=committees,
                    finishedAt=100+n, **summarize(readings, committees))

    def check(self, a, n=8):
        return registration_state(a, self.ids[:n], self.row, 'G', self.models)

    def test_different_counts_and_times(self):
        self.assertEqual(self.check(self.observation(4), 4), self.check(self.observation(8)))

    def test_disagreeing_or_missing_state(self):
        for path, value in [
                (('observerCount',), 8.0), (('point', 'nowDaa'), 4),
                (('identity', 'nodes', 1, 'peer'), 'a'), (('identity', 'nodes', 3, 'importEpoch'), False),
                (('identity', 'checkpoint', 'parentStateRoot'), 'D'),
                (('identity', 'nodes', 2, 'sink'), 'A'), (('registeredCount',), True),
                (('models', BASE, 'status'), 'peer_mismatch'),
                (('models', BASE, 'registration', 'status'), 'unavailable'),
                (('models', BASE, 'admission', 'status'), 'not_found'),
                (('models', BASE, 'admission', 'model', 'model'), self.models[1]),
                (('committees', 7, 'status'), 'unavailable'), (('committees',), []),
                (('models',), {})]:
            with self.subTest(path=path):
                obs = self.observation(8)
                item = obs
                for field in path[:-1]:
                    item = item[field]
                item[path[-1]] = value
                with self.assertRaises(ValueError):
                    self.check(obs)

    def test_duplicate_observer_across_groups_of_four(self):
        self.ids[7] = self.ids[0]
        with self.assertRaises(ValueError):
            self.check(self.observation(8))


if __name__ == '__main__':
    unittest.main()
