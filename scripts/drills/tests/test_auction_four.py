from copy import deepcopy
from pathlib import Path
import sys
import unittest
from unittest.mock import Mock, patch
import json

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import auction_four as probe


class FourPeerObservation(unittest.TestCase):
    def setUp(self):
        h = lambda i: f"{i:0128x}"
        self.params = "1"*64
        self.tx = h(3)
        self.pos = dict(parent=h(1), root=h(2), model=h(4), quantityProfile="MOE3",
                        decimals=8, balanceAtoms="1", allowanceAtoms="0", nextNonce="1",
                        inventoryAtoms="80", holderAtoms="20", retiredAtoms="0", issuedAtoms="100",
                        seedFloorSompi="500", realSompi="510", virtualSompi="100")
        self.view = dict(selected=h(1), root=h(2), paramsId=self.params, auction=dict(
            requestedId=self.tx, period=1, order=dict(status="closed", owner=h(5), buy=True, lots=2,
            filledLots=1, releasedSompi=10000, releasedAtoms="0", clearing=dict(
            model=h(4), block=h(6), receipt=h(7), inputRoot=h(8), fillsRoot=h(9), period=0,
            priceSompi=9400, crossedLots=1, poolLots=0, burnSompi=970, creatorSompi=194))))

    def test_four_distinct_peers_same_receipt(self):
        probe.check(self.view, self.pos, self.tx, self.params)
        rows = [dict(peer=str(i), order=deepcopy(self.view), position=deepcopy(self.pos)) for i in range(4)]
        self.assertEqual(len(probe.compare(rows)["observations"]), 4)
        for key, replacement in (("peer", "1"), ("position", dict(self.pos, balanceAtoms="2")),
                                ("order", dict(self.view, root="3"*128))):
            bad = deepcopy(rows)
            bad[0][key] = replacement
            with self.assertRaises(ValueError):
                probe.compare(bad)

    def test_bad_reserves_parent_or_supply(self):
        for k, v in (("realSompi","499"), ("root","4"*128), ("holderAtoms","12"), ("decimals",9)):
            with self.assertRaises(ValueError):
                probe.check(self.view, dict(self.pos, **{k:v}), self.tx, self.params)

    def test_reject_import_or_tip_change(self):
        args = Mock(cli=Path(__file__), params=self.params, order=self.tx, genesis="f"*128,
                    paid_devnet_profile=None, paid_falcon=None, common_role_release_v2=None, tb1_generation_rules=None,
                    gc2_isolated_profile=None, gc2_capacity=None, minimal_gc2_activation=None)
        stamp = (("initial",), self.view["selected"], args.genesis, self.params)
        with patch.object(probe, "WsRpc") as wire, patch.object(probe, "read_generation",
             side_effect=[stamp, (("changed",), *stamp[1:])]), patch.object(
             probe.subprocess,"check_output", return_value=json.dumps(dict(self.view, committedBy=stamp[1], explicitHeader=False))):
            wire.return_value.call.side_effect = [{"p2pId":"p1"}, self.pos]
            with self.assertRaisesRegex(ValueError, "import changed"):
                probe.collect(args, (9991, 9992))
            wire.return_value.close.assert_called_once()
