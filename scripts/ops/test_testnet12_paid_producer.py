import json
import unittest
from unittest.mock import Mock, patch

from misaka_wrpc_json import WsRpc, WsRpcError
import testnet12_paid_producer as producer


def moved(method="getPalwProducerFacts"):
    return WsRpcError(method, {"code": 0, "message": "inconsistent PALW producer snapshot, retry the request", "data": None})


class ProducerObservation(unittest.TestCase):
    def test_error_reply_preserves_method_and_legacy_text(self):
        client = WsRpc.__new__(WsRpc)
        client.next_id = 4
        client._send_text = Mock()
        error = moved()
        client._recv_frame = Mock(return_value=(1, json.dumps({"id": 4, "error": error.error}).encode()))
        with self.assertRaises(RuntimeError) as caught:
            client.call(error.method)
        self.assertIsInstance(caught.exception, WsRpcError)
        self.assertEqual(caught.exception.method, error.method)
        self.assertEqual(caught.exception.error, error.error)
        self.assertEqual(str(caught.exception), f"{error.method}: {error.error}")

    def run_samples(self, peers):
        with patch.object(producer, "sample", side_effect=lambda peer, label: peer()), patch.object(producer.time, "sleep"):
            return producer.collect(peers)

    def test_all_peers_are_sampled_again_without_mixing_generations(self):
        peers = [Mock(side_effect=[moved() if i == 2 else "old", i]) for i in range(4)]
        self.assertEqual(self.run_samples(peers), list(range(4)))
        self.assertEqual([p.call_count for p in peers], [2] * 4)

    def test_public_binding_is_scoped_to_exact_class(self):
        small = producer.producer_reference(producer.SMALL)
        large = producer.producer_reference(producer.LARGE)
        self.assertNotEqual(small["classId"], large["classId"])
        self.assertNotEqual(small["containerBinding"], large["containerBinding"])
        self.assertEqual(large["classId"], producer.CLASS)
        self.assertEqual(large["containerBinding"], dict(containerRoot=producer.CONTAINER, boundDaa=31891))
        self.assertRaises(ValueError, producer.producer_reference, "unknown")
        with patch.object(producer, "sample", side_effect=lambda peer, label: (peer, label)):
            self.assertEqual(producer.collect(range(3), label=producer.LARGE), [(i, producer.LARGE) for i in range(3)])

    def test_snapshot_retries_are_bounded(self):
        peers = [Mock(side_effect=moved()) for _ in range(3)]
        with self.assertRaises(WsRpcError):
            self.run_samples(peers)
        self.assertEqual([p.call_count for p in peers], [3] * 3)

    def test_peer_failure_takes_priority_over_concurrent_retry(self):
        for error in (moved("getBlockDagInfo"), WsRpcError("getPalwProducerFacts", {"message": "other"}),
                      RuntimeError(str(moved())), ValueError("wrong producer key"), TimeoutError()):
            with self.subTest(error=error):
                peers = [Mock(side_effect=moved()), Mock(side_effect=error), Mock()]
                with self.assertRaises(type(error)) as caught:
                    self.run_samples(peers)
                self.assertIs(caught.exception, error)
                self.assertEqual([p.call_count for p in peers], [1] * 3)
