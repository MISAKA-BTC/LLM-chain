from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_live_launch import wait_for_paid_gc, check_gc_lineage


class PaidLiveMaterialCycles(unittest.TestCase):
    def test_progress_continues_until_two_observed_periods_and_preserves_late_slot(self):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp)
            (work / 'paid-final').mkdir()
            paid = SimpleNamespace(work=work, check=Mock(), checkpoint={'bootstrap':{'verifierBonds':list(range(8))}})
            clients = [Mock() for _ in range(3)]
            clients[0].call.return_value = {'sink': 'tip'}
            clients[1].call.return_value = {'p2pId': 'one'}
            clients[2].call.return_value = {'p2pId': 'two'}
            origin = dict(claim='separate-ordinary-claim', acceptedDaa=10, traceRetentionDaa=20)
            advance = Mock()
            with patch('paid_live_launch.data_directories', return_value=[]), patch('paid_live_launch.check_gc_lineage') as lineage, patch('paid_live_launch.paid_gc_origin', side_effect=[None, origin]), \
                 patch('paid_live_launch.block_read', side_effect=[{'header':{'daaScore':29}}, {'header':{'daaScore':41}},
                                                                   {'header':{'daaScore':51}}]), \
                 patch('paid_live_launch.monotonic', side_effect=[1, 2, 3, 10]), \
                 patch('check_pruned_retention_cycles.paid_material_cycles', side_effect=[{'passed':False}, {'passed':True}]) as cycles:
                wait_for_paid_gc(paid, clients, dict(genesisHash='genesis', consensusParamsId='rules'), iter(range(8)), advance)
            lineage.assert_called_once_with(clients[0], origin, 'tip')
            self.assertFalse((work / 'paid-freeprompt/earlier-requested').exists())
            self.assertEqual(advance.call_count, 3)
            self.assertEqual(cycles.call_count, 2)
            self.assertEqual(cycles.call_args.args[1:], ('genesis', 'rules', ['one', 'two'], 10, 10))
            self.assertTrue((work / 'paid-final/live-material-gc.json').is_file())
            self.assertFalse((work / 'paid-freeprompt/held-requested').exists())

    def test_block_budget_keeps_wait_for_uncaptured_claim_bounded(self):
        paid = SimpleNamespace(work=Path('/unused'), check=Mock(), checkpoint={'bootstrap':{'verifierBonds':list(range(8))}})
        clients = [Mock() for _ in range(3)]
        clients[0].call.return_value = {'sink': 'tip'}
        for index, client in enumerate(clients[1:]):
            client.call.return_value = {'p2pId': str(index)}
        advance = Mock()
        with patch('paid_live_launch.paid_gc_origin', return_value=None), self.assertRaisesRegex(TimeoutError, 'block budget'):
            wait_for_paid_gc(paid, clients, {}, iter(range(2)), advance)
        self.assertEqual(advance.call_count, 2)

    def test_reorg_of_original_observation_refuses_completion(self):
        origin = dict(acceptedBlock='carrier', observedTip='observed', observedDaa=10, observedHeaderRoot='root')
        selected = dict(verboseData=dict(isChainBlock=True))
        replaced = dict(verboseData=dict(isChainBlock=False))
        with patch('paid_live_launch.block_read', side_effect=[selected, replaced]), self.assertRaisesRegex(
                Exception, 'left selected history'):
            check_gc_lineage(Mock(), origin, 'tip')

    def test_origin_requires_agreed_claim_and_does_not_read_either_capture_slot(self):
        import json
        from paid_live_launch import paid_gc_origin
        from unittest.mock import patch
        accepted, claim, cls, tip, root = [f'{i:0128x}' for i in range(1, 6)]
        row = dict(claimId=claim, acceptedDaa=10, freePrompt=True, classId=cls, executorBond='bond', acceptedBlock=accepted)
        def call(method, args=None):
            if method == 'getPalwClaims':
                return dict(available=True, bondKnown=True, claims=[dict(isFreePrompt=True, acceptedDaa=10, claimId=claim)])
            if method == 'getPalwClaimDetail':
                return dict(available=True, found=True, viewJson=json.dumps(
                    dict(tipBlock=tip, claim=row, courtClocks=dict(traceRetentionDaa=20))))
            return dict(sink=tip)
        clients = [Mock() for _ in range(3)]
        for peer in clients:
            peer.call.side_effect = call
        with patch('paid_live_launch.block_read', return_value=dict(header=dict(daaScore=11, palwStateRoot=root))):
            origin = paid_gc_origin(clients, ['bond'], tip)
            self.assertEqual((origin['claim'], origin['acceptedBlock'], origin['observedHeaderRoot']), (claim, accepted, root))
            clients[-1].call.side_effect = lambda *_: dict(available=True, found=False)
            self.assertIsNone(paid_gc_origin(clients, ['bond'], tip))
