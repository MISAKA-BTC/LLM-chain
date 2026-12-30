"""Synthetic selected-branch and worker journal checks, no live session."""
from copy import deepcopy
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import tb1_selected_series as series


def h(n):
    return f'{n:0128x}'


def receipt(i):
    return dict(final=dict(genesis=h(1), claim=h(i+10), reservation=h(i+20), close=h(i+30),
                           finalBlock=h(i+40), attempt=f'{i:064x}', slot=i-1,
                           cohort=dict(generation=i, assignment=h(i+50), authority=h(i+60),
                                       predecessor=h(i+59) if i > 1 else None),
                           winner=dict(accepted=h(2), model=h(3), registration=h(i+70))))


class SelectedSeries(unittest.TestCase):
    def test_distinct_selected_successor_only(self):
        first, second = receipt(1), receipt(2)
        series.ordered(first, second)
        for key in ('claim', 'reservation', 'close', 'finalBlock', 'attempt', 'cohort', 'winner'):
            changed = deepcopy(second)
            changed['final'][key] = first['final'][key]
            with self.subTest(key=key), self.assertRaises(ValueError):
                series.ordered(first, changed)
        for key, value in [('predecessor', h(4)), ('generation', 3), ('assignment', h(51))]:
            changed = deepcopy(second)
            changed['final']['cohort'][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                series.ordered(first, changed)

    def test_wait_for_selected_g14_and_bind_native_receipt(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            miner, panel, other = (root/name for name in ('miner','panel','other'))
            for d in (miner, panel, other):
                d.mkdir()
            binding = root/'binding'
            binding.write_text(json.dumps(dict(genesis=h(1), assignment=h(52), authority=h(62), predecessor=h(61))))
            row = dict(slot=1, decision=h(2), panels=[str(panel), str(other)], miner=str(miner),
                       binding=str(binding), journal=str(root/'journal'), predecessor=h(61))
            def find():
                return series.worker_pair(row, h(1))
            self.assertIsNone(find())

            def write(path, **header):
                path.write_text(json.dumps(dict(header, attempt='a'*64))+'\n{}\n'+json.dumps(dict(claim=h(12)))+'\n')

            write(miner/f'original-{h(12)}.jsonl', slot=1)
            self.assertIsNone(find())
            replay = panel/f'g14-{h(9)}.jsonl'
            write(replay, claim=h(12), duty=h(9))
            with self.assertRaisesRegex(ValueError, 'authority'):
                find()
            (root/'journal').touch()
            evidence = find()
            final = receipt(2)['final']
            bound = series.bind_receipt(evidence, final)
            self.assertEqual((bound['registration'], bound['reservation']), (h(72), h(22)))
            for changed in (dict(final, slot=2), dict(final, genesis=h(2)), dict(final, cohort=receipt(1)['final']['cohort']),
                            dict(final, winner=dict(final['winner'], accepted=h(1)))):
                with self.assertRaises(ValueError):
                    series.bind_receipt(evidence, changed)
            write(other/replay.name, claim=h(12), duty=h(9))
            with self.assertRaisesRegex(ValueError, 'ambiguous'):
                find()
            (other/replay.name).unlink()
            with self.assertRaisesRegex(ValueError, 'predecessor'):
                series.worker_pair(dict(row, predecessor=h(99)), h(1))
