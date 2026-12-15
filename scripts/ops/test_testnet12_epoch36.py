"""Set T12_EPOCH_ROOT to the directory containing epoch36, epoch35, epoch25 and exec24."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_epoch36 import check_selected, convergence, load, observations, reconcile, verify_chain


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires the pinned epoch observations")
class Epoch36(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.prior, cls.data = load(Path(os.environ["T12_EPOCH_ROOT"]))
        cls.events, cls.records = verify_chain(cls.prior, cls.data)

    def changed(self, name):
        return {**self.data, name: deepcopy(self.data[name])}

    def test_same_daa_then_roll_with_late_parent(self):
        result = reconcile(self.prior, self.data)
        rows = result["boundary"]
        self.assertEqual([r["point"][:8] for r in rows], ["5513d4bc", "ef2a4ed2", "5dd35624"])
        self.assertEqual([(r["daa"], r["epoch"], r["count"], r["accrued"]) for r in rows], [
            (30639, 16, 1439, 460_601_811_465_120),
            (30639, 16, 1440, 460_921_896_115_200),
            (30640, 17, 1, 320_084_650_080),
        ])
        self.assertEqual(len({r["state"] for r in rows}), 3)
        self.assertFalse(result["lateSideSelected"])
        self.assertFalse(result["realNodePersistenceVerified"])
        self.assertFalse(result["realNodeRestoreVerified"])

    def test_cannot_drop_same_daa_or_count_side_twice(self):
        for position, count in [(-2, 1439), (-1, 2)]:
            data = self.changed("switch36-final.json")
            data["switch36-final.json"]["rows"][position]["count"] = count
            with self.assertRaisesRegex(ValueError, "boundary report"):
                verify_chain(self.prior, data)
        fleet = self.changed("switch36.json")
        fleet["switch36.json"]["d"]["seq"][-2] = self.events[-2]["point"]
        with self.assertRaisesRegex(ValueError, "selection"):
            observations(fleet, "switch36", "switch36-final", 6)

    def test_identical_fleet_digests_must_still_match_the_stored_response(self):
        data = self.changed("switch36.json")
        for peer in data["switch36.json"].values():
            peer["rows"][-1][0] = peer["rows"][-2][0]
        with self.assertRaisesRegex(ValueError, "response digest"):
            verify_chain(self.prior, data)

    def test_parent_preimage_cannot_be_shifted_one_step(self):
        name = self.events[-1]["header"] + ".gz"
        data = self.changed(name)
        data[name]["statePreimage"] = self.data[self.events[-2]["header"] + ".gz"]["statePreimage"]
        with self.assertRaisesRegex(ValueError, "child commitment"):
            verify_chain(self.prior, data)

    def test_non_selected_arrival_must_have_four_consistent_views(self):
        for mutation in [
            lambda obs: obs["b"]["verboseData"].update(isChainBlock=True),
            lambda obs: obs["b"]["verboseData"]["childrenHashes"].clear(),
            lambda obs: obs["q"]["removedChainBlockHashes"].clear(),
            lambda obs: obs["q"]["addedChainBlockHashes"].pop(),
        ]:
            with self.subTest(line=mutation.__code__.co_firstlineno):
                data = self.changed("later39.json")
                mutation(data["later39.json"]["b"])
                with self.assertRaises(ValueError):
                    convergence(data, self.events, self.records)

    def test_roll_does_not_grant_authority_or_mining(self):
        classes = self.prior["verified"]["classes"]
        for mutation in [
            lambda peer: peer["governance"]["data"].update(authorityEnrolled=True),
            lambda peer: peer["admission"][classes[0]]["data"]["model"].update(miningAuthorized=True),
            lambda peer: peer["alloc"]["data"].update(allocationRollPending=True),
        ]:
            with self.subTest(line=mutation.__code__.co_firstlineno):
                data = self.changed("direct40.json")
                for peer in data["direct40.json"].values():
                    mutation(peer)
                with self.assertRaises(ValueError):
                    check_selected(data, "direct40", self.events[-1], classes, data["convergence.json"]["side"])
