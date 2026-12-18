from copy import deepcopy
import json
import unittest
from unittest.mock import Mock, patch

import testnet12_mad2_tip as tip
from test_testnet12_public_fence_preflight import snapshot


class TestMad2Tip(unittest.TestCase):
    def setUp(self):
        self.before = snapshot(31200, 31201, "a"*128)
        for node in self.before["nodes"]:
            node["selectedDaa"] = 31200
        self.point = self.before["checkpoint"]
        self.node = self.before["nodes"][0]
        self.cut = dict(sink=self.point["block"], virtualDaa=31201,
                        importState=dict(importSessionEpoch=0), parents=["a"*128, "b"*128])
        self.header = dict(blueScore=31303, daaScore=31201, palwStateRoot="1"*128,
                           parentsByLevel=[list(reversed(self.cut["parents"]))])
        self.kernel = dict(totalRows=1, rowsSha256="f"*64, ledgerRoot="e"*128, auxRoot="9"*128,
                           rows=[dict(table=212, key=b"MAD2/member-activity/x".hex(), row="")])
        self.row = dict(kind=tip.VIEW, version=1, readOnly=True, found=True, selectedBlock="a"*128,
                        selectedDaa="31200", selectedBlue="31300", importEpoch="0",
                        genesis=self.point["genesis"], consensusParamsId=self.point["params"],
                        consensusScheduleId=self.point["schedule"], nativeMinimalActivation=None,
                        configuredMinimalActivation=None, nativePostStateRoot="1"*128)

    def reply(self, **changes):
        return dict(available=True, found=True, nowDaa=31200, viewJson=json.dumps(self.row | changes))

    def read(self, legacy=False, last=None):
        peer = Mock()
        template = dict(isSynced=True, block=dict(header=self.header))
        peer.call.side_effect = [self.reply(), template, self.reply() if last is None else last]
        with (patch.object(tip, "boundary", return_value=self.cut),
              patch.object(tip, "kernel_rows", return_value=self.kernel)):
            report = tip.sample(peer, self.node, self.point, legacy)
        self.assertEqual(peer.call.call_count, 0 if legacy else 3)
        return report

    def test_distinguish_tip_root_and_parent_commitment(self):
        report = self.read()
        self.assertEqual(report["nativePostStateRoot"], "1"*128)
        self.assertNotEqual(report["nativePostStateRoot"], self.point["parentStateRoot"])
        self.assertEqual(report["history"]["activity"], 1)
        self.assertIsNone(self.read(legacy=True)["nativePostStateRoot"])

    def test_empty_values_count_only_in_court_table(self):
        for name, key in (tip.gate.MAD2_EXACT | tip.gate.MAD2_PREFIX).items():
            self.kernel["rows"] = [dict(table=t, key=key.hex(), row="") for t in (211, 212)]
            self.kernel["totalRows"] = 2
            report = self.read()
            self.assertEqual(report["courtRows"], 1)
            self.assertEqual(report["history"][name], 1)

    def test_reject_native_drift_and_unavailable_root(self):
        for change in (dict(importEpoch="1"), dict(selectedDaa="31201"), dict(selectedBlue=31300),
                       dict(selectedBlock="b"*128), dict(consensusScheduleId="f"*64), dict(version=True),
                       dict(nativePostStateRoot="0"*128), dict(nativePostStateRoot="2"*128),
                       dict(configuredMinimalActivation="3"*128)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.read(last=self.reply(**change))
        with self.assertRaises(ValueError):
            self.read(last={"available": False})

    def test_read_candidate_with_blue_jump_and_flat_daa(self):
        self.cut["virtualDaa"] = self.node["virtualDaa"] = self.header["daaScore"] = 31200
        self.assertEqual(self.read()["candidate"], dict(blue=31303, daa=31200,
                         parents=self.cut["parents"], palwStateRoot="1"*128))
        self.assertIsNone(self.read(legacy=True)["candidate"])

    def test_candidate_requires_synced_direct_parents_and_post_state(self):
        for change in (dict(blueScore=31300), dict(daaScore=31202), dict(daaScore=True),
                       dict(palwStateRoot=self.point["palwCommitment"]), dict(parentsByLevel=[]),
                       dict(parentsByLevel=[["a"*128]*2]), dict(parentsByLevel=[["b"*128]]),
                       dict(parentsByLevel=[["a"*128, "c"*128]])):
            with self.subTest(change=change), self.assertRaises(ValueError):
                peer = Mock()
                peer.call.return_value = dict(isSynced=True, block=dict(header=self.header | change))
                tip.read_candidate(peer, self.point, "1"*128, self.cut)
        with self.assertRaisesRegex(ValueError, "unsynced"):
            peer = Mock()
            peer.call.return_value = dict(isSynced=False, block=dict(header=self.header))
            tip.read_candidate(peer, self.point, "1"*128, self.cut)

    def test_require_same_kernel_owner(self):
        with (patch.object(tip, "boundary", side_effect=[self.cut, self.cut | dict(parents=["e"*128])]),
              patch.object(tip, "kernel_rows", return_value=self.kernel), self.assertRaisesRegex(ValueError, "owner_changed")):
            tip.sample(Mock(), self.node, self.point, True)

    def test_compare_four_peers_and_refuse_import_or_history_changes(self):
        peers = [Mock() for _ in range(4)]
        peers[0].call.return_value = dict(sink=self.point["block"])
        view = self.read()
        after = deepcopy(self.before)
        for mode in ("equal", "different", "import"):
            views = [deepcopy(view) for _ in peers]
            if mode == "different":
                views[-1]["history"]["activity"] = 0
            if mode == "import":
                after["nodes"][0]["importEpoch"] += 1
            with (patch.object(tip, "observe", side_effect=[self.before, after]),
                  patch.object(tip, "sample", side_effect=lambda peer, *_: views[peers.index(peer)])):
                if mode == "equal":
                    report = tip.collect(peers)
                    self.assertEqual(report["matchingPeers"], 4)
                    self.assertEqual(report["peerViews"], [dict(peer=str(i), importEpoch=0, **view) for i in range(4)])
                    for key in ("atomicSnapshot", "activationAllowed", "signingAuthorized", "crossingVerified"):
                        self.assertFalse(report[key])
                else:
                    with self.assertRaises(ValueError):
                        tip.collect(peers)
