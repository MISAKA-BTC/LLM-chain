import json
import unittest
from unittest.mock import Mock, patch

from misaka_wrpc_json import WsRpc, WsRpcError
import testnet12_paid_producer as producer


def moved(method="getPalwProducerFacts"):
    return WsRpcError(method, {"code": 0, "message": "inconsistent PALW producer snapshot, retry the request", "data": None})


class ProducerObservation(unittest.TestCase):
    def test_same_sink_still_requires_the_complete_virtual_parent_set(self):
        tip, side, other = ("01"*64, "02"*64, "03"*64)
        dag = dict(network="testnet-12", sink=tip, virtualDaaScore=33519)
        peer = Mock()
        peer.call.return_value = dag
        who = dict(producer.IDENTITY, peer="p", importEpoch=1)
        with patch.object(producer, "identity", return_value=who), \
                patch.object(producer, "selected", return_value=dict(block=tip, daa=33519)):
            for parents in (None, [], [side], [tip, side, side], [tip, "00"*64], [tip, {}], tip):
                with self.subTest(parents=parents), self.assertRaisesRegex(ValueError, "virtual parent"):
                    dag["virtualParentHashes"] = parents
                    producer._pin(peer)
            dag["virtualParentHashes"] = [side, tip]
            before = producer._pin(peer)
            self.assertEqual((before[1]["virtualDaa"], before[1]["nowDaa"]), (33519, 33520))
            dag["virtualParentHashes"] = [tip, side]
            self.assertEqual(producer._pin(peer), before)
            dag["virtualParentHashes"] = [tip, other]
            self.assertNotEqual(producer._pin(peer), before)
            who["importEpoch"] = True
            with self.assertRaisesRegex(ValueError, "import epoch"):
                producer._pin(peer)

    def test_allocation_clock_requires_an_integer_in_both_views(self):
        peer = Mock()
        for outer, inner in ((33520, 33520.0), (33520.0, 33520), (1, True), (33520, 33519)):
            peer.call.return_value = dict(available=True, found=True, nowDaa=outer, viewJson=json.dumps(dict(nowDaa=inner)))
            with self.subTest(outer=outer, inner=inner), self.assertRaisesRegex(ValueError, "capital clock"):
                producer._view(peer, "model-allocation", "")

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
