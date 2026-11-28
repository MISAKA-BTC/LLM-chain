from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_live_launch import wait_for_paid_gc


class PaidLiveMaterialCycles(unittest.TestCase):
    def test_progress_continues_until_two_observed_periods_and_preserves_late_slot(self):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp)
            (work / 'paid-final').mkdir()
            paid = SimpleNamespace(work=work, check=Mock())
            clients = [Mock() for _ in range(3)]
            clients[0].call.return_value = {'sink': 'tip'}
            clients[1].call.return_value = {'p2pId': 'one'}
            clients[2].call.return_value = {'p2pId': 'two'}
            origin = dict(claim='earlier', acceptedDaa=10, traceRetentionDaa=20)
            advance = Mock()
            with patch('paid_live_launch.paid_capture_cut', side_effect=[None, {'materials':[origin]}]), \
                 patch('paid_live_launch.block_read', side_effect=[{'header':{'daaScore':29}}, {'header':{'daaScore':30}},
                                                                   {'header':{'daaScore':40}}]), \
                 patch('paid_live_launch.monotonic', side_effect=[1, 2, 3, 10]), \
                 patch('check_pruned_retention_cycles.paid_material_cycles', side_effect=[{'passed':False}, {'passed':True}]) as cycles:
                wait_for_paid_gc(paid, clients, dict(genesisHash='genesis', consensusParamsId='rules'), iter(range(8)), advance)
            self.assertEqual(advance.call_count, 3)
            self.assertEqual(cycles.call_count, 2)
            self.assertEqual(cycles.call_args.args[1:], ('genesis', 'rules', ['one', 'two'], 10, 10))
            self.assertTrue((work / 'paid-final/live-material-gc.json').is_file())
            self.assertFalse((work / 'paid-freeprompt/held-requested').exists())

    def test_block_budget_keeps_wait_for_uncaptured_claim_bounded(self):
        paid = SimpleNamespace(work=Path('/unused'), check=Mock())
        clients = [Mock() for _ in range(3)]
        clients[0].call.return_value = {'sink': 'tip'}
        for index, client in enumerate(clients[1:]):
            client.call.return_value = {'p2pId': str(index)}
        advance = Mock()
        with patch('paid_live_launch.paid_capture_cut', return_value=None), self.assertRaisesRegex(TimeoutError, 'block budget'):
            wait_for_paid_gc(paid, clients, {}, iter(range(2)), advance)
        self.assertEqual(advance.call_count, 2)
