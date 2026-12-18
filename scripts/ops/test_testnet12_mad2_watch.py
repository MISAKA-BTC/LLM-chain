import json
import unittest
from hashlib import sha256

from testnet12_mad2_watch import IDENTITY, snapshot


class LocalSeat(unittest.TestCase):
    def setUp(self):
        self.tip = "a1"*64
        self.parents = [self.tip]
        self.generation = 2
        self.authority = dict(rosterMarker="c1"*64, policy="d1"*64, version=1, block="e1"*64)
        self.config = dict(slot=2, peer=sha256(b"peer").hexdigest(), models=[f"{i:0128x}" for i in range(1, 8)],
                           **IDENTITY, **self.authority)
        self.proposal = dict(anchor="ef"*64, deadlineExclusive=105, generation=1, state="VOTING")
        self.move = False

    def call(self, method, args=None):
        if method == "getInfo":
            return dict(isSynced=True, p2pId="peer")
        if method == "getBlockDagInfo":
            return dict(sink=self.tip, network="testnet-12", virtualDaaScore=101, virtualParentHashes=self.parents)
        if method == "getPalwNodeStatus":
            return dict(genesisHash=IDENTITY["genesis"], consensusParamsId=IDENTITY["params"],
                        consensusScheduleId=IDENTITY["schedule"], importSessionAvailable=True,
                        pruningImportStable=True, importSessionPhase="idle", importSessionEpoch=self.generation)
        if method == "getBlock":
            return dict(block=dict(header=dict(hash=self.tip, daaScore=100), verboseData=dict(isChainBlock=True)))
        self.assertEqual(method, "getPalwFenceSchedule")
        self.assertEqual(args["view"], "mad2-admission")
        if self.move:
            self.generation += 1
        model = dict(model=args["key"], miningAuthorized=False, latestProposal=self.proposal)
        data = dict(kind="palwMad2Admission", selectedBlock=self.tip, selectedDaa=100, nowDaa=101,
                    authorityEnrolled=self.authority is not None, authority=self.authority, model=model)
        return dict(available=True, found=True, nowDaa=101, viewJson=json.dumps(data))

    def test_unenrolled(self):
        self.authority = self.proposal = None
        report = snapshot(self, self.config)
        self.assertIsNone(report["authority"])
        self.assertEqual(len(report["models"]), 7)

    def test_only_observed_proposal_fields(self):
        vote = snapshot(self, self.config)["models"][self.config["models"][0]]["voting"]
        self.assertEqual(vote, dict(anchor="ef"*64, generation=1, deadlineExclusive=105))

    def test_deadline_is_exclusive(self):
        self.proposal["deadlineExclusive"] = 101
        self.assertRaises(ValueError, snapshot, self, self.config)

    def test_wrong_committee(self):
        self.authority["rosterMarker"] = "ca"*64
        self.assertRaises(ValueError, snapshot, self, self.config)

    def test_stale_peer(self):
        self.config["peer"] = "f0"*32
        self.assertRaises(ValueError, snapshot, self, self.config)

    def test_generation_moved(self):
        self.move = True
        self.assertRaises(ValueError, snapshot, self, self.config)

    def test_wrong_successor_epoch_and_unconfirmed_activation(self):
        self.config.update(importEpoch=2, activationDaa=100)
        self.assertEqual(snapshot(self, self.config)["epoch"], 2)
        self.config.update(importEpoch=True)
        self.assertRaisesRegex(ValueError, "import_changed", snapshot, self, self.config)
        self.config.update(importEpoch=2, activationDaa=101)
        self.assertRaisesRegex(ValueError, "before_activation", snapshot, self, self.config)

    def test_once_rejects_generation_change_without_rpc_error_details(self):
        import contextlib
        import io
        from unittest.mock import patch
        import testnet12_mad2_watch as watcher
        self.move = True
        self.close = lambda: None
        out = io.StringIO()
        with patch.object(watcher, "WsRpc", return_value=self), contextlib.redirect_stdout(out):
            self.assertEqual(watcher.watch(self.config, once=True), 1)
        self.assertEqual(json.loads(out.getvalue()), dict(slot=2, reason="import_changed", unavailable="WatchError"))
        with patch.object(watcher, "WsRpc", side_effect=ValueError("private RPC detail")):
            self.assertEqual(watcher.poll(self.config), dict(slot=2, unavailable="ValueError"))

    def test_changed_virtual_clock_and_tip_are_distinct(self):
        from unittest.mock import patch
        from testnet12_mad2_watch import point
        current = point(self)
        for index, value, reason in ((1, 102, "virtual_daa_moved"), (0, "99"*64, "selected_tip_moved")):
            after = list(current)
            after[index] = value
            with patch("testnet12_mad2_watch.point", side_effect=[current, tuple(after)]):
                self.assertRaisesRegex(ValueError, reason, snapshot, self, self.config)

    def test_virtual_parent_set_is_pinned_independent_of_order(self):
        from unittest.mock import patch
        from testnet12_mad2_watch import point
        for self.parents in ([], [self.tip, self.tip], ["ee"*64], [self.tip, "bad"]):
            self.assertRaisesRegex(ValueError, "invalid_virtual_parents", snapshot, self, self.config)
        self.parents = [self.tip, "ee"*64]
        current = point(self)
        self.parents.reverse()
        self.assertEqual(point(self), current)
        self.parents = [self.tip, "bb"*64]
        with patch("testnet12_mad2_watch.point", side_effect=[current, point(self)]):
            self.assertRaisesRegex(ValueError, "virtual_parents_moved", snapshot, self, self.config)

    def test_profile_change_without_activation_and_epoch_is_refused(self):
        from unittest.mock import patch
        from testnet12_mad2_watch import point
        current = list(point(self))
        current[2] = self.config["params"] = "c3"*32
        with patch("testnet12_mad2_watch.point", return_value=tuple(current)):
            self.assertRaisesRegex(ValueError, "missing_successor_pins", snapshot, self, self.config)
