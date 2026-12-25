from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from test_testnet12_tb1_edge_worker import fixture
import testnet12_tb1_job_funds as funds


class Funds(TestCase):
    def setUp(self):
        with TemporaryDirectory() as root:
            args = fixture(Path(root).resolve())
        # The handoff fixture uses short labels. Match the MSKPDV09 setup wallet.
        for rows in (args['funding_plan']['chain']['requirements'], args['report']['confirmed']['outputs']):
            for row in rows[7:9]:
                row['label'] = 'model.' + row['label']
                if 'sourceLabel' in row:
                    row['sourceLabel'] = row['label']
        self.jobs = args['static']['plan']['jobs']
        self.inputs = [deepcopy(funds.retained_inputs(job, args['funding_plan'], args['report'], 261)) for job in self.jobs]

    def check(self, slot):
        return funds.inspect(self.jobs[slot], **self.inputs[slot])

    def test_local_shortage_does_not_borrow_from_sibling(self):
        for slot in (0, 1):
            view = self.inputs[slot]['views'][-1]
            missing = view.pop()
            with self.assertRaisesRegex(ValueError, 'missing'):
                self.check(slot)
            other = self.check(1-slot)
            self.assertEqual(other['originalInputs'], 21)
            self.assertFalse(other['reserved'] or other['signingAuthorized'] or other['qualification'])
            view.append(missing)

    def test_mixed_provider_and_protected_inputs(self):
        data = self.inputs[0]
        original = data['outputs'][0]
        data['outputs'][0] = self.inputs[1]['outputs'][0]
        with self.assertRaisesRegex(ValueError, 'mixed'):
            self.check(0)
        data['outputs'][0] = original
        data['protected'].add(funds.f.point(original))
        with self.assertRaisesRegex(ValueError, 'protected'):
            self.check(0)

    def test_future_or_divergent_view(self):
        for daa in (230, 262):
            self.inputs[0]['views'][3][0]['utxoEntry']['blockDaaScore'] = daa
            with self.assertRaisesRegex(ValueError, 'observation'):
                self.check(0)

    def test_shared_output_is_not_a_local_shortage(self):
        first = self.inputs[0]
        reused = dict(first['outputs'][0], label='unrelated')
        report = dict(confirmed=dict(outputs=[*first['outputs'], reused]))
        with self.assertRaisesRegex(ValueError, 'shared funding ownership'):
            funds.retained_inputs(self.jobs[0], dict(chain=dict(requirements=first['terms'])), report, 261)
