"""Check independent replay against a retained, unmodified pair of native status rows."""
from copy import deepcopy
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import auction_round as audit
import auction_four as collector


def h(n):
    return (bytes(56) + n.to_bytes(8, "little")).hex()


def observations():
    images = json.loads(Path(__file__).with_name("auction_round_native.json").read_text())

    def capture(done):
        tip, root = (h(55), h(101)) if done else (h(50), h(100))
        view = dict(selected=tip, committedBy=h(56 if done else 51), explicitHeader=True, root=root, paramsId="1"*64, daa=11+done,
                    auction=images["after" if done else "before"])
        positions = {}
        for owner, balance, nonce in [(21, int(done), 1), (22, 99, 3)]:
            positions[h(owner)] = dict(parent=tip, root=root, model=h(10), quantityProfile="MOE3", decimals=8,
                balanceAtoms=str(balance), nextNonce=str(nonce), allowanceAtoms="0", virtualSompi="950000",
                realSompi="0", seedFloorSompi="0", inventoryAtoms="100", holderAtoms="100",
                retiredAtoms="0", issuedAtoms="200")
        rows = [dict(peer=str(i), genesis=h(1), order=deepcopy(view), position=deepcopy(positions)) for i in range(4)]
        return dict(stage="closed" if done else "open", genesis=h(1), observations=rows)

    return capture(False), capture(True)


class RoundReplay(unittest.TestCase):
    def test_burn_only_book_cannot_change_schedule_on_close(self):
        a, b = observations()
        for row in a["observations"]:
            row["order"]["auction"]["burnOnly"] = True
            for order in row["order"]["auction"]["orders"].values():
                order["registered"] = True
        with self.assertRaisesRegex(ValueError, "fee schedule"):
            audit.verify_pair(a, b)
        for row in b["observations"]:
            row["order"]["auction"]["burnOnly"] = True
        self.assertEqual(audit.verify_pair(a, b)["creatorSompi"], 0)

    def test_native_rust_receipt_including_refund_and_seller_payout(self):
        a, b = observations()
        result = audit.verify_pair(a, b)
        self.assertEqual((result["priceSompi"], result["crossedLots"], result["poolSoldLots"]), (9500, 1, 0))
        self.assertEqual((result["burnSompi"], result["creatorSompi"], result["refundSompi"]), (975, 0, 10000))
        self.assertEqual(result["sellerProceedsSompi"], {h(22): 9025})

    def test_identical_errors_on_all_four_are_detected(self):
        for stage, path, value in [
            (0, ["orders", h(54), "ownerReservedSompi"], "19999"),
            (0, ["orders", h(53), "maxFeeSompi"], 9999),
            (0, ["orders", h(53), "tick"], 99),
            (0, ["orders", h(53), "deadlineDaa"], 21),
            (0, ["openOrders"], 3),
            (1, ["orders", h(53), "releasedAtoms"], "1"),
            (1, ["orders", h(54), "releasedSompi"], 9999),
            (1, ["orders", h(54), "filledLots"], 2),
            (1, ["period"], 0),
            (1, ["rules", "maxTick"], 149),
        ]:
            with self.subTest(path=path):
                pair = observations()
                for row in pair[stage]["observations"]:
                    data = row["order"]["auction"]
                    for part in path[:-1]:
                        data = data[part]
                    data[path[-1]] = value
                with self.assertRaises(ValueError):
                    audit.verify_pair(*pair)
        for key, value in [("priceSompi", 9400), ("poolLots", 1), ("crossedLots", 0), ("burnSompi", 976),
                           ("creatorSompi", 1), ("inputRoot", h(8)), ("fillsRoot", h(9)), ("receipt", h(7))]:
            a, b = observations()
            for row in b["observations"]:
                for o in row["order"]["auction"]["orders"].values():
                    o["clearing"][key] = value
            with self.assertRaises(ValueError, msg=key):
                audit.verify_pair(a, b)

    def test_branch_owners_and_peer_set_must_match(self):
        for name, value in [("balanceAtoms", "0"), ("nextNonce", "2"), ("parent", h(42)), ("realSompi", "1")]:
            a, b = observations()
            for row in b["observations"]:
                for position in row["position"].values():
                    position[name] = value
            with self.assertRaises(ValueError, msg=name):
                audit.verify_pair(a, b)
        a, b = observations()
        b["observations"][0]["peer"] = "another"
        with self.assertRaises(ValueError):
            audit.verify_pair(a, b)

    def test_pool_limits_and_owner_remainders(self):
        pool = (0, 950000, 949999, 100, 100, 0, 200)
        buy = {"buy": True, "lots": 8, "tick": 102, "owner": "a"}
        sell = dict(buy, buy=False, tick=98)
        self.assertEqual(audit.price_grid({"a": buy}, pool, 1, 102, 95), (102, 0, 1))
        with self.assertRaises(ValueError):
            audit.price_grid({"b": sell}, pool, 1, 102, 95)
        self.assertEqual(audit.price_grid({"b": sell}, (0, 950000, 0, 100, 100, 0, 200), 1, 102, 95),
                         (98, 0, -2))
        orders = {"z": dict(buy, lots=1), "a": dict(buy, lots=1), "b": dict(buy, lots=2, owner="b")}
        self.assertEqual(audit.allocate(orders, True, 102, 1), {"z": 0, "a": 1, "b": 0})

    def test_reject_reorg_between_snapshots(self):
        a, b = observations()
        row = b["observations"][0]
        args = Mock(cli=Path(__file__), params="1"*64, order=[h(53), h(54)], genesis=h(1),
                    paid_devnet_profile=None, paid_falcon=None, common_role_release_v2=None, tb1_generation_rules=None,
                    gc2_isolated_profile=None, gc2_capacity=None, minimal_gc2_activation=None,
                    capture_open=False, original_parent=a["observations"][0]["order"]["selected"])
        stamp = (("stable",), row["order"]["selected"], args.genesis, args.params)
        for path in ([h(33)], [h(55)]):
            current = (stamp[0], h(56), *stamp[2:])
            preview = dict(row["order"], selected=h(54), committedBy=h(55), explicitHeader=False)
            with patch.object(collector, "WsRpc") as wire, patch.object(collector, "read_generation",
                 side_effect=[stamp, stamp, current, current]), patch.object(collector.subprocess, "check_output",
                 side_effect=[json.dumps(preview), json.dumps(row["order"])]) as cli, patch.object(collector, "chain_read",
                 side_effect=[dict(addedChainBlockHashes=path), dict(addedChainBlockHashes=[h(56)])]), patch.object(
                 collector, "block_read", return_value=dict(verboseData=dict(selectedParentHash=h(55),isChainBlock=True))):
                def answer(method, request=None):
                    return {"p2pId": "p1"} if method == "getInfo" else row["position"][request["owner"]]
                wire.return_value.call.side_effect = answer
                if path == [h(55)]:
                    self.assertEqual(collector.collect(args, (9991, 9992))["position"], row["position"])
                else:
                    with self.assertRaisesRegex(ValueError, "outside the selected interval"):
                        collector.collect(args, (9991, 9992))
                self.assertEqual(cli.call_count, 2 if path == [h(55)] else 1)
                self.assertIn("--round", cli.call_args.args[0])
                wire.return_value.close.assert_called_once()
