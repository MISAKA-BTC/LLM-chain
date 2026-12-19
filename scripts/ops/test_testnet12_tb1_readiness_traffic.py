from unittest import TestCase
import testnet12_tb1_readiness_traffic as t


class Readiness(TestCase):
    def test_selected_and_side_are_separate(self):
        def body(h):
            return dict(header=dict(hash=h), transactions=[dict(subnetworkId="01"+"00"*19),
                dict(subnetworkId="4b"+"00"*19, payload="010032"+"11"*68+"22"*64+"01"+"00"*8)])
        args = [[["base"], ["a"]], [False, True], [dict(child="a", sideBlues=[dict(block="b")])],
                {k: body(k) for k in "ab"}, {"22"*64: "model"}]
        result = t.classify(*args)
        self.assertEqual(result["selected"], {"model": 1})
        self.assertEqual(result["side"], {"model": 1})
        self.assertEqual(result["spans"], [1])
        args[1][1] = False
        self.assertRaisesRegex(ValueError, "occupancy", t.classify, *args)
        args[1][1] = True
        args[3]["b"]["transactions"][1]["payload"] = "010032"
        self.assertRaisesRegex(ValueError, "carrier", t.classify, *args)

    def test_new_merges_are_counted(self):
        traffic = t.read(t.E/"tb1-traffic-636.json")
        result = t.projections()
        self.assertEqual(result, t.read(t.E/"tb1-rolling-636.json"))
        self.assertEqual(result["source"], traffic["source"])
        latest = result["cases"]["316"]
        self.assertEqual(latest["blue"]-latest["edges"], traffic["extraBlue"])
        self.assertEqual(latest["occupied"], traffic["occupied"])
        self.assertEqual((latest["edges"], latest["daa"], latest["blue"]), (42, 21, 44))

    def test_attribution_requires_one_hit_per_block(self):
        keys = ["a", "b"]
        hits = dict(IBM=[1], seat7=[0], seat5=[], Host95=[])
        self.assertEqual(t.assign(keys, hits), dict(a="seat7", b="IBM"))
        for bad in ([], [0], [1, 1], [2], [-1], [True]):
            self.assertRaises(ValueError, t.assign, keys, dict(hits, IBM=bad))
        self.assertRaises(ValueError, t.assign, ["a", "a"], hits)

    def test_same_height_is_not_sufficient(self):
        def body(h, stamp):
            return dict(header=dict(hash=h, timestamp=stamp, parentsByLevel=[["p"]]),
                        verboseData=dict(blockKind="LEGACY_HEARTBEAT", selectedParentHash="p"),
                        transactions=[dict(subnetworkId="01"+"00"*19, payload=h), dict(payload="1234")])
        blocks = dict(a=body("a", 20), b=body("b", 22))
        args = [[dict(parent="a", childDaa=1, sideBlues=[dict(block="b", offsetFromParentMs=2)])],
                blocks, dict(a="seat7", b="IBM")]
        row, = t.sibling_pairs(*args)
        self.assertTrue(row["sameParents"] and row["sameNonCoinbase"])
        blocks["b"]["header"]["parentsByLevel"][0].append("q")
        blocks["b"]["transactions"][1]["payload"] = "1235"
        row, = t.sibling_pairs(*args)
        self.assertFalse(row["sameParents"])
        self.assertFalse(row["sameNonCoinbase"])
        blocks["b"]["header"]["timestamp"] += 1
        self.assertRaises(ValueError, t.sibling_pairs, *args)
