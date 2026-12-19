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
