from pathlib import Path
import socket
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from misaka_wrpc_json import PaidPeerRpc


class PaidPeerRpcTests(unittest.TestCase):
    def test_timed_out_identity_read_uses_a_new_socket(self):
        first, second = Mock(), Mock()
        first.call.side_effect = socket.timeout()
        second.call.return_value = {'sink': 'tip'}
        with patch('misaka_wrpc_json.WsRpc', side_effect=[first, second]):
            peer = PaidPeerRpc('localhost', 1)
            self.assertEqual(peer.call('getBlockDagInfo'), {'sink': 'tip'})
            first.close.assert_called_once()
            second.call.assert_called_once_with('getBlockDagInfo', None)
            peer.close()
            second.close.assert_called_once()

    def test_uncertain_submission_is_never_repeated(self):
        with patch('misaka_wrpc_json.WsRpc') as create:
            create.return_value.call.side_effect = socket.timeout()
            peer = PaidPeerRpc('localhost', 1)
            with self.assertRaises(socket.timeout):
                peer.call('submitBlock', {'block': 'signed'})
            create.assert_called_once()
            create.return_value.call.assert_called_once()

    def test_capacity_observation_timeout_keeps_budget_guard_active(self):
        from paid_qf1_bootstrap import PaidBootstrap
        paid = Mock(max_total_blue=800, next_storage_sample=0)
        paid.sample_storage.side_effect = socket.timeout()
        with patch('paid_qf1_bootstrap.block_read', return_value={'header': {'blueScore': 450, 'daaScore': 225}}):
            for _ in range(2):
                PaidBootstrap.check_head(paid, [Mock()], {'sink': 'fixture'})
        paid.sample_storage.assert_called_once()
        self.assertEqual(paid.check.call_count, 2)
