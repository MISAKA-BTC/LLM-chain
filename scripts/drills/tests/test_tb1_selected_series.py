"""Synthetic selected-branch and worker journal checks, no live session."""
from copy import deepcopy
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import tb1_selected_series as series
from paid_autonomous_four import job_directory, job_selector


def h(n):
    return f'{n:0128x}'


def receipt(i):
    return dict(final=dict(genesis=h(1), claim=h(i+10), reservation=h(i+20), close=h(i+30),
                           finalBlock=h(i+40), attempt=f'{i:064x}', slot=i-1,
                           cohort=dict(generation=i, assignment=h(i+50), authority=h(i+60),
                                       predecessor=h(i+59) if i > 1 else None),
                           winner=dict(accepted=h(2), model=h(3), registration=h(i+70))))


def history(n):
    report = receipt(n)
    report['final']['cohort']['ancestry'] = [
        dict(generation=i, assignment=h(i+50), authority=h(i+60), predecessor=h(i+59),
             parentAssignment=h(i+49), block=h(i+500))
        for i in range(n, max(1, n-64), -1)]
    return report


class SelectedSeries(unittest.TestCase):
    def test_eligible_selector_and_directory(self):
        raw = dict(eligible_after=h(61), accepted=h(2), max_hops=6)
        selector = f'eligible-after:{h(61)}:{h(2)}:6'
        self.assertEqual(job_selector(raw), selector)
        self.assertEqual(job_selector(selector), selector)
        self.assertEqual(job_directory(selector), f'eligible-after-{h(61)}-6')
        for bad in (dict(raw, eligible_after=h(0)), dict(raw, accepted='old'), dict(raw, extra=True),
                    *[dict(raw, max_hops=n) for n in (0, 65, True, 2.0, '2')],
                    *[selector[:-1]+s for s in ('', '0', '01', '+1', '65', '1:2', '2\n')]):
            with self.subTest(selector=bad), self.assertRaises(ValueError):
                job_selector(bad)

    def test_eligible_after_requires_selected_same_origin_and_decision(self):
        first, later = history(1), history(5)
        selector = f'eligible-after:{h(61)}:{h(2)}:4'
        self.assertEqual(series.ordered(first, later, selector=selector), [h(i) for i in (505,504,503,502)])
        for bad in (None, 'successor-of:' + h(61), selector[:-1]+'3', selector.replace(h(61), h(60)),
                    selector.replace(h(2), h(9))):
            with self.subTest(selector=bad), self.assertRaises(ValueError):
                series.ordered(first, later, selector=bad)
        for field in ('accepted', 'model'):
            changed = deepcopy(later)
            changed['final']['winner'][field] = h(99)
            with self.assertRaises(ValueError):
                series.ordered(first, changed, selector=selector)
        self.assertEqual(len(series.ordered(first, history(65), selector=selector[:-1]+'64')), 64)
        with self.assertRaises(ValueError):
            series.ordered(first, history(66), selector=selector[:-1]+'64')

    def test_disconnected_reordered_or_reused_handover_is_not_a_successor(self):
        first, later = history(2), history(5)
        selector = f'eligible-after:{h(62)}:{h(2)}:6'
        self.assertEqual(series.ordered(first, later, selector=selector), [h(505), h(504), h(503)])
        edges = later['final']['cohort']['ancestry']
        for wrong in (None, edges[1:], edges[:-1], edges[::-1], edges + [edges[-1]],
                      [*edges[:-1], dict(edges[-1], block=h(999))],
                      *[[edges[0], dict(edges[1], **change), *edges[2:]] for change in (
                          dict(block=h(505)), dict(block=h(0)), dict(assignment=h(12)), dict(authority=h(99)),
                          dict(parentAssignment=h(55)), dict(predecessor=h(60)), dict(generation=True),
                          dict(generation=3), dict(extra=1))]):
            changed = deepcopy(later)
            changed['final']['cohort']['ancestry'] = wrong
            with self.subTest(edges=wrong), self.assertRaises(ValueError):
                series.ordered(first, changed, selector=selector)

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
            row['selector'] = f'eligible-after:{h(61)}:{h(2)}:6'
            with self.assertRaises(ValueError):
                find()
            pinned = dict(genesis=h(1), assignment=h(52), authority=h(62), predecessor=h(61),
                          accepted=h(2), max_hops=6)
            binding.write_text(json.dumps(pinned))
            self.assertEqual(find(), evidence)
            for change in (dict(predecessor=h(12)), dict(accepted=h(3)), dict(max_hops=5),
                           dict(max_hops=6.0), dict(other=True)):
                binding.write_text(json.dumps(dict(pinned, **change)))
                with self.subTest(change=change), self.assertRaises(ValueError):
                    find()
