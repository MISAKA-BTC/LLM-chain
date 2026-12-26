"""Read-only fee arithmetic for the public EDGE-316 contract."""
from unittest import TestCase

from testnet12_tb1_edge_fence import INITIAL
from testnet12_tb1_public_float import bounds, estimate, offer_minimum


class PublicFloat(TestCase):
    def setUp(self):
        self.rounds = {p: dict(vssAndFreezeBlue=cuts)
                       for p, cuts in zip(('EXEC', 'PANEL', 'ROLE'), INITIAL, strict=True)}
        self.quote = estimate(self.rounds)
        self.cap = self.quote['feeCapSompi']

    def test_fee_table(self):
        self.assertEqual(self.cap, 652062)
        self.assertEqual(self.quote['perActionSompi']['batch'], 483412)
        self.assertEqual(self.quote['seatPerGeneration'], 72)
        self.assertEqual(self.quote['actions'], 601)
        self.assertEqual(self.quote['successorKeys'], 6)

    def test_missing_role(self):
        del self.rounds['ROLE']
        with self.assertRaises(ValueError):
            estimate(self.rounds)

    def test_dedicated_payer(self):
        b = bounds(self.quote, [68_000_000]*8, 1_000_000)
        self.assertEqual(b['maximum_total_fees_sompi'], 391889262)
        self.assertEqual(b['maximum_reserved_input_sompi'], 601*68_000_000)
        self.assertEqual(b['confirmed_change']['maximum_outputs'], 601)
        self.assertLess(b['confirmed_change']['maximum_depth'], 601)

    def test_invalid_inputs(self):
        for values in ([], [True], [2**64], [2**64-1], [68_000_000]*5):
            with self.subTest(values=values), self.assertRaises(ValueError):
                bounds(self.quote, values, self.cap)

    def test_cap_not_raised(self):
        with self.assertRaises(ValueError):
            bounds(self.quote, [6_081_608_351]*4, self.cap-1)

    def test_separate_root_remainders(self):
        edge = offer_minimum(self.cap)
        q = dict(self.quote, actions=3)
        with self.assertRaises(ValueError):
            bounds(q, [edge+self.cap-1]*2, self.cap)
        self.assertEqual(bounds(q, [edge, edge+self.cap], self.cap)['confirmed_change']['maximum_depth'], 2)
