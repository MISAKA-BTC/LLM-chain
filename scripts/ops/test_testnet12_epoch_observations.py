import base64
from copy import deepcopy
import unittest

from testnet12_epoch_observations import CARVE, boundary, budget_prefix, digest, expected, le


class EpochObservations(unittest.TestCase):
    def setUp(self):
        self.prefix = b"\x01\x00" + le(18400) + bytes(64) + b"\x01"
        self.past = dict(blocksPrior=1440, amounts=[CARVE*n for n in (1440, 1, 2, 3)])
        self.a = dict(rows=[])
        for i, (daa, count) in enumerate([(29919, 1440), (29920, 1), (29920, 2), (29921, 3)]):
            index, start = (16, 29920) if i else (15, 29200)
            budget = digest(self.prefix + le(index) + le(start) + bytes(64) + le(count * CARVE))
            self.a["rows"].append(dict(available=True, j=i, daa=daa, count=count, time=i,
                                       point=f"{i+1:0128x}", child=f"{i+2:0128x}", state=f"{i+5:0128x}",
                                       budget=budget.hex()))

    def test_boundary_uses_each_position_including_second_equal_daa(self):
        other = deepcopy(self.a)
        other["rows"][0]["time"] += 1
        rows = boundary(self.prefix, self.a, other, self.past)
        self.assertEqual([r["index"] for r in rows], [15, 16, 16, 16])
        self.assertEqual([r["accruedSompi"] for r in rows], self.past["amounts"])
        self.assertEqual(rows[1]["daa"], rows[2]["daa"])
        self.assertNotEqual(rows[1]["point"], rows[2]["point"])

    def test_mismatched_peer_removed_child_and_previous_amount_are_detected(self):
        other = deepcopy(self.a)
        other["rows"][1]["state"] = "0"*128
        with self.assertRaises(ValueError):
            boundary(self.prefix, self.a, other, self.past)
        for field in ("point", "child", "budget", "count", "j"):
            changed = deepcopy(self.a)
            changed["rows"][2][field] = self.a["rows"][1][field]
            with self.subTest(field=field), self.assertRaises(ValueError):
                boundary(self.prefix, changed, changed, self.past)

    def test_reference_header_requires_a_single_matching_digest(self):
        body = self.prefix + le(16) + le(29920) + bytes(64) + le(123)
        ref = dict(proof=dict(statePreimage=b"bond_budget/v1" + digest(body)))
        ref["carriage"] = base64.b64encode(le(29920) + body)
        self.assertEqual(budget_prefix(ref), self.prefix)
        for malformed in [body * 2, body[:-1], bytes(len(body))]:
            ref["carriage"] = base64.b64encode(malformed)
            with self.assertRaises(ValueError):
                budget_prefix(ref)
