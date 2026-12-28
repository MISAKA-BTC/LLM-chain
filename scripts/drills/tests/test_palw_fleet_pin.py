import sys
from pathlib import Path
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from palw_fleet_pin import observe, observe_eight_local, recovery_boundary


def h(number):
    return f"{number:0128x}"


class Node:
    def __init__(self, peer):
        self.peer = str(peer)
        self.root = h(8)
        self.parent_daa = 27
        self.selected = iter([True, True])

    def call(self, method, params=None):
        if method == "getInfo":
            return dict(isSynced=True, p2pId=self.peer)
        if method == "getPalwNodeStatus":
            return dict(importSessionAvailable=True, pruningImportStable=True, importSessionPhase="idle",
                        genesisHash=h(1), consensusParamsId="12"*32, consensusScheduleId="34"*32, importSessionEpoch=2)
        if method == "getBlock":
            return dict(block=dict(header=dict(hash=h(2), daaScore=28, blueScore=56, palwStateRoot=h(3), utxoCommitment=h(4)),
                             verboseData=dict(hash=h(2), isChainBlock=next(self.selected), selectedParentHash=h(5))))
        if method == "getPalwStateCarriage":
            return dict(available=True, offset=0, totalBytes=2000, header=dict(hash=h(2)), parentHeader=dict(hash=h(5), daaScore=self.parent_daa),
                        stateRoot=self.root)
        if method == "getBlockDagInfo":
            return dict(sink=h(100+int(self.peer)), virtualDaaScore=29)
        raise AssertionError(method)


class FleetPinTest(unittest.TestCase):
    def setUp(self):
        self.nodes = [Node(i) for i in range(4)]

    def test_eight_local_requires_all_peers_without_changing_public_four(self):
        fleet = [Node(i) for i in range(8)]
        with self.assertRaises(ValueError):
            observe(fleet, h(2))
        with self.assertRaises(ValueError):
            observe_eight_local(self.nodes, h(2))
        result = observe_eight_local(fleet, h(2))
        self.assertEqual([node["selectedDaa"] for node in result["nodes"]], [28]*8)
        self.assertEqual(result["checkpoint"]["parentDaa"], 27)

    def test_eight_local_rejects_late_reorg_or_duplicate_across_halves(self):
        for key, value in (("peer", "1"), ("root", h(100)), ("selected", iter([True, False]))):
            fleet = [Node(i) for i in range(8)]
            setattr(fleet[7], key, value)
            with self.subTest(key=key), self.assertRaises(ValueError):
                observe_eight_local(fleet, h(2))

    def test_concurrent_tips_can_share_verified_parent_state(self):
        report = observe(self.nodes, h(2))
        self.assertEqual(report["checkpoint"]["parentStateRoot"], h(8))
        self.assertEqual(len({row["sink"] for row in report["nodes"]}), 4)

    def test_parent_score_must_agree_and_not_exceed_selected_child(self):
        for parent in (26, 29, True):
            nodes = [Node(i) for i in range(4)]
            nodes[-1].parent_daa = parent
            with self.subTest(parent=parent), self.assertRaises(ValueError):
                observe(nodes, h(2), include_parent_daa=True)
        for node in self.nodes:
            node.parent_daa = 28
        report = observe(self.nodes, h(2), include_parent_daa=True)
        self.assertEqual(report['checkpoint']['parentDaa'], 28)

    def test_same_header_with_different_native_state_is_rejected(self):
        self.nodes[2].root = h(9)
        with self.assertRaisesRegex(ValueError, "pinned ledger"):
            observe(self.nodes, h(2))

    def test_selected_score_changes_on_confirmation_with_the_same_parent(self):
        rpc = self.nodes[1]
        read = rpc.call
        scores = iter([28, 29])

        def observe_change(method, params=None):
            response = read(method, params)
            if method == "getBlock":
                response["block"]["header"]["daaScore"] = next(scores)
            return response

        rpc.call = observe_change
        with self.assertRaisesRegex(ValueError, "selected header changed"):
            observe(self.nodes, h(2), include_selected_daa=True)

    def test_pin_leaves_selected_branch_during_reads(self):
        self.nodes[0].selected = iter([True, False])
        with self.assertRaisesRegex(ValueError, "not selected"):
            observe(self.nodes, h(2))

    def test_parallel_observation_preserves_order_and_rechecks_selection(self):
        from concurrent.futures import ThreadPoolExecutor
        with ThreadPoolExecutor(4) as pool:
            result = observe(self.nodes, h(2), map_peers=pool.map, include_selected_daa=True)
            self.assertEqual([n["selectedDaa"] for n in result["nodes"]], [28] * 4)
            self.assertEqual([n["virtualDaa"] for n in result["nodes"]], [29] * 4)
            self.assertEqual([n["peer"] for n in result["nodes"]], ["0", "1", "2", "3"])
            changed = [Node(i) for i in range(4)]
            changed[2].selected = iter([True, False])
            with self.assertRaisesRegex(ValueError, "not selected"):
                observe(changed, h(2), map_peers=pool.map)

    def test_initial_recovery_uses_maximum_live_daa_and_reserves_never_sentinel(self):
        from tb1_recovery_request import GENESIS
        report = observe(self.nodes, h(2))
        with self.assertRaisesRegex(ValueError, "pre-recovery"):
            recovery_boundary(report)
        report["checkpoint"].update(genesis=GENESIS, params="4d2b4faf3ba1bfd740e374c7d6f9620bbd6a672ed87baad4700acb6d6fe14d9e")
        for node in report["nodes"]:
            node.update({k: report["checkpoint"][k] for k in ("genesis", "params")})
        report["nodes"][1]["virtualDaa"] = 33
        self.assertEqual(recovery_boundary(report), dict(maxVirtualDaa=33, leadDaa=512,
            currentProtocolActivationDaa=545, commonRolesActivationDaa=545, initialRecoveryActivationDaa=545))
        report["nodes"][1]["virtualDaa"] = 2**64 - 513
        with self.assertRaisesRegex(ValueError, "usable DAA"):
            recovery_boundary(report)

    def test_same_peer_seen_twice_is_rejected(self):
        self.nodes[3].peer = self.nodes[0].peer
        with self.assertRaisesRegex(ValueError, "duplicate"):
            observe(self.nodes, h(2))
