import sys
from pathlib import Path
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from check_moe3_award import recheck_payment_edges


class PaidPaymentAgeTests(unittest.TestCase):
    def test_late_cut_binds_earlier_payment_without_old_pruned_bodies(self):
        block, tip = 'a' * 128, 'b' * 128
        peers = [Mock() for _ in range(3)]
        header = dict(hash=block, daaScore=11)
        verbose = dict(hash=block, isChainBlock=True, isHeaderOnly=True)
        peers[0].call.return_value = dict(block=dict(header=header, verboseData=verbose))
        funding, service = dict(amount=10), dict(amount=1)
        early = dict(selectedTip=block, award=dict(committedRoot='old', claim='same'),
                     funding=dict(outpoint='source:0', utxoAtTip=funding),
                     servicePayments=dict(outputs={'panel:1': service}))
        award = dict(committedRoot='new', claim='same')
        points = dict(virtualSelectedParent=tip, pointStates={'source:0': funding, 'panel:1': service})
        with patch('check_moe3_award.rfc12_state_value', return_value=points) as current:
            recheck_payment_edges(peers, tip, award, early)
            self.assertEqual(current.call_count, 3)
            peers[0].call.assert_called_once_with('getBlock', {'hash': block, 'includeTransactions': False})
            for peer in peers[1:]:
                peer.call.assert_not_called()
            points['pointStates']['panel:1'] = None
            with self.assertRaisesRegex(ValueError, 'outputs differ'):
                recheck_payment_edges(peers, tip, award, early)
            verbose['isChainBlock'] = False
            with self.assertRaisesRegex(ValueError, 'outside the selected'):
                recheck_payment_edges(peers, tip, award, early)
            with self.assertRaisesRegex(ValueError, 'award changed'):
                recheck_payment_edges(peers, tip, dict(award, claim='other'), early)
