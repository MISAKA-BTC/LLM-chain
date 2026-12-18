"""Run the fast T12 read path against synthetic peers, including parent drift."""
from copy import deepcopy
from hashlib import sha256
from unittest import TestCase
from unittest.mock import Mock, patch

import test_testnet12_mad2_prepare as fixture
import testnet12_mad2_window as w
import testnet12_mad2_window_worker as worker


class Peer:
    def __init__(self, report, index):
        self.calls = []
        self.node = deepcopy(report["before"]["nodes"][index])
        self.cp = deepcopy(report["before"]["checkpoint"])
        self.view = {k: deepcopy(report[k]) for k in ("candidate", "nativePostStateRoot", "kernel", "courtRows", "history")}
        self.scan = dict(daa=self.cp["daa"], virtual=self.node["virtualDaa"], block=self.cp["block"],
                         parents=self.view["candidate"]["parents"])
        self.last = deepcopy(self.scan)

    def read(self, action, block=None):
        self.calls.append(action)
        if action == "scan":
            return self.scan if len(self.calls) == 1 else self.last
        assert block == self.cp["block"]
        if action == "open":
            return {k:v for k,v in self.node.items() if k not in ("sink","virtualDaa","selectedDaa")}, self.cp
        if action == "confirm":
            return self.node
        assert action == "view"
        return self.view


class Window(TestCase):
    def setUp(self):
        self.f = fixture.Standalone()
        self.f.setUp()
        self.original = w.canonical(self.f.old)
        self.enterContext(patch.object(w.tip.gate, "PROFILE_SHA256", sha256(self.original).hexdigest()))
        self.peers = {u: Peer(self.f.tip, i) for i, u in enumerate(w.PORTS)}
        self.one = next(iter(self.peers.values()))

    def test_same_profile_and_terms_as_existing_path(self):
        result = w.capture(self.peers, self.original, 31001)
        profile, review = self.f.prepare()
        self.assertEqual(result["profile"], profile)
        self.assertEqual(result["review"] | {"tipSha256": review["tipSha256"]}, review)
        for peer in self.peers.values():
            self.assertEqual(peer.calls, ["scan", "open", "confirm", "view", "open", "confirm", "scan"])

    def test_three_peers_never_qualify(self):
        self.peers.popitem()
        self.assertRaisesRegex(ValueError, "four live", w.capture, self.peers, self.original, 31001)
        self.assertEqual(self.one.calls, [])

    def test_disagreement_in_scan_does_not_fetch_views(self):
        self.one.scan["virtual"] = 31001
        self.assertIsNone(w.capture(self.peers, self.original, 31001))
        self.assertEqual(self.one.calls, ["scan"])

    def test_unchanged_score_does_not_keep_the_window_open(self):
        self.one.last["block"] = "f"*128
        self.assertRaisesRegex(ValueError, "window moved", w.capture, self.peers, self.original, 31001)

    def test_mixed_kernel_or_peer_rejected(self):
        with patch.dict(self.one.node, peer="1"):
            self.assertRaisesRegex(ValueError, "duplicate node", w.capture, self.peers, self.original, 31001)
        self.one.view["kernel"]["rowsSha256"] = "3"*64
        self.assertRaisesRegex(ValueError, "different_tip_views", w.capture, self.peers, self.original, 31001)

    def test_no_sample_before_confirmation_and_no_reuse(self):
        rpc = Mock()
        who, cp = self.one.read("open", self.one.cp["block"])
        key = cp["block"]
        with patch.object(worker, "identity", return_value=who), \
             patch.object(worker, "read_checkpoint", return_value=(who, cp)), \
             patch.object(worker, "confirm_checkpoint", return_value=self.one.node), \
             patch.object(worker.tip, "sample", return_value=self.one.view) as sample:
            reader = worker.Reader(rpc, sha256(who["peer"].encode()).hexdigest())
            self.assertRaises(ValueError, reader.read, "confirm", key)
            reader.read("open", key)
            self.assertRaises(ValueError, reader.read, "view", key)
            self.assertRaises(ValueError, reader.read, "confirm", "9"*128)
            reader.read("confirm", key)
            self.assertEqual(reader.read("view", key), self.one.view)
            self.assertRaises(ValueError, reader.read, "view", key)
            self.assertRaises(ValueError, reader.read, "submit", key)
            self.assertEqual(sample.call_count, 1)
            self.assertEqual(sample.call_args.args, (rpc, self.one.node, cp, False))
            self.assertTrue(callable(sample.call_args.kwargs["phase"]))

    def final_reader(self):
        who, cp = self.one.read("open", self.one.cp["block"])
        pin = sha256(who["peer"].encode()).hexdigest()
        request = {"outpoints": ["fixture"]}
        clock = dict(sink=cp["block"], virtualDaa=self.one.node["virtualDaa"],
                     importState=dict(importSessionEpoch=who["importEpoch"]), parents=[cp["block"]])
        self.enterContext(patch.object(worker, "identity", return_value=who))
        self.enterContext(patch.object(worker, "read_checkpoint", return_value=(who, cp)))
        self.enterContext(patch.object(worker, "confirm_checkpoint", return_value=self.one.node))
        self.enterContext(patch.object(worker.balances, "QUERY", worker.balances.digest(request)))
        self.enterContext(patch.object(worker.balances, "read", return_value={"digest": "fixed"}))
        self.enterContext(patch.object(worker.tip, "sample", return_value=self.one.view))
        self.enterContext(patch.object(worker.tip, "boundary", return_value=clock))
        self.enterContext(patch.object(worker, "check_inputs", return_value={"consent": 4, "enrollment": 7}))
        self.enterContext(patch.object(worker, "FEE_INPUTS", worker.balances.digest(worker.check_inputs.return_value)))
        self.assertRaisesRegex(ValueError, "unexpected reward", worker.Reader, Mock(), pin, tracked={})
        reader = worker.Reader(Mock(), pin, tracked=request)
        reader.read("open", cp["block"])
        reader.read("confirm", cp["block"])
        return reader, cp["block"]

    def test_final_requires_both_grants_and_consumes_confirmation(self):
        reader, key = self.final_reader()
        result = reader.read("final", key)
        self.assertFalse(result["signingAuthorized"])
        self.assertEqual(result["feeInputsSha256"], worker.FEE_INPUTS)
        self.assertEqual(result["viewSha256"], worker.balances.digest(self.one.view))
        worker.check_inputs.assert_called_once_with(reader.rpc, self.one.cp, self.one.node["virtualDaa"],
                                                    worker.MATURITY_DAA)
        self.assertRaisesRegex(ValueError, "missing confirmed", reader.read, "final", key)

    def test_changed_grant_refused_even_if_all_nodes_agree(self):
        reader, key = self.final_reader()
        worker.check_inputs.return_value["extra"] = 5
        self.assertRaisesRegex(ValueError, "different fee inputs", reader.read, "final", key)
        worker.tip.sample.assert_not_called()
        self.assertRaisesRegex(ValueError, "missing confirmed", reader.read, "final", key)

    def test_final_rejects_parent_moving_during_balance_checks(self):
        reader, key = self.final_reader()
        clock = worker.tip.boundary.return_value
        worker.tip.boundary.side_effect = [clock, dict(clock, parents=[key, "2"*128])]
        self.assertRaisesRegex(ValueError, "changed during final", reader.read, "final", key)

    def test_final_rejects_expired_import_before_balance_checks(self):
        reader, key = self.final_reader()
        worker.tip.boundary.return_value["importState"]["importSessionEpoch"] += 1
        self.assertRaisesRegex(ValueError, "expired before final", reader.read, "final", key)
        worker.balances.read.assert_not_called()
        worker.check_inputs.assert_not_called()

    def test_only_tracked_reader_gets_more_cpu_with_same_confinement(self):
        ordinary = w.Channel.command(b"fixed")
        tracked = w.TrackedChannel.command(b"fixed")
        self.assertIn("CPUQuota=10%", ordinary)
        self.assertEqual(tracked, ordinary.replace("CPUQuota=10%", "CPUQuota=65%"))
        self.assertFalse(w.Channel.tracked)
        self.assertTrue(w.TrackedChannel.tracked)
        for item in ("DynamicUser=yes", "NoNewPrivileges=yes", "IPAddressAllow=localhost",
                     "MemoryMax=192M", "Nice=15", "RuntimeMaxSec=900"):
            self.assertIn(item, tracked)

    def test_final_remote_error_cannot_expose_rpc_data(self):
        reader, block = self.final_reader()
        worker.check_inputs.side_effect = ValueError("untrusted remote details")
        row = worker.reply(reader, 8, dict(action="final", block=block))
        self.assertEqual(row, dict(seq=8, rejected="fees"))
        self.assertIsNone(reader.confirmed)

    def test_view_failure_reports_stage_only(self):
        reader, block = self.final_reader()
        def reject(*args, phase):
            phase("kernel")
            raise RuntimeError("sensitive RPC data")
        worker.tip.sample.side_effect = reject
        self.assertEqual(worker.reply(reader, 1, dict(action="view", block=block)), dict(seq=1, rejected="kernel"))

    def test_template_error_categories_are_fixed(self):
        reader = Mock()
        for exc, code in [(worker.WsRpcError("getBlockTemplate", "private"), "template_rpc"),
                          (TimeoutError(), "template_timeout"),
                          (ValueError("unsynced_mad2_template"), "template_unsynced"),
                          (ValueError("private"), "candidate")]:
            def fail(*args):
                reader.phase = "candidate"
                raise exc
            reader.read.side_effect = fail
            self.assertEqual(worker.reply(reader, 0, dict(action="view", block=None)), dict(seq=0, rejected=code))

    def test_distinct_change_codes_on_confirmation_and_sample(self):
        reader = Mock()
        for phase, reason, expected in [
                ("observation", "new tip", "sink_changed"),
                ("import_changed", "kernel_owner_changed", "import_changed"),
                ("virtual_changed", "different_kernel_owner", "virtual_changed"),
                ("balances", "virtual_parents_moved", "parents_changed")]:
            def fail(*args):
                reader.phase = phase
                raise ValueError(reason)
            reader.read.side_effect = fail
            self.assertEqual(worker.reply(reader, 0, dict(action="confirm", block=None)), dict(seq=0, rejected=expected))

    def test_only_known_clock_failures_are_reported_as_movement(self):
        reader, block = self.final_reader()
        worker.check_inputs.side_effect = ValueError("PALW lock observation differs from selected sink or virtual DAA")
        self.assertEqual(worker.reply(reader, 9, dict(action="final", block=block)), dict(seq=9, rejected="moved"))

    def test_remote_controller_rejects_ambiguous_or_arbitrary_categories(self):
        channel = Mock(seq=3)
        channel.receive.return_value = dict(seq=3, rejected="balances")
        self.assertRaisesRegex(ValueError, "window rejected: balances", w.Channel.read, channel, "final")
        channel.receive.return_value = dict(seq=4, rejected="unknown")
        self.assertRaisesRegex(ValueError, "invalid window rejection", w.Channel.read, channel, "final")
        channel.receive.return_value = dict(seq=5, rejected="fees", result={})
        self.assertRaisesRegex(ValueError, "invalid window rejection", w.Channel.read, channel, "final")
