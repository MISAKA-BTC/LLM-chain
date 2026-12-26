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

    def test_compare_only_same_process_samples(self):
        def sample(route, block, start):
            return dict(host="test", pid=3, invocation="run",
                        message=f"HB_LOCAL_V1 block={block*128} route={route} entry_ns={start}:{start+2} "
                                f"entry_sink={'b'*128} post_relay_ns=20:21 post_relay_sink={'a'*128} announced=true")
        local = sample("submit", "a", 5)
        remote = sample("relay", "b", 1)
        self.assertEqual(t.sibling_order(local, remote),
                         dict(entrySampleOrder="relayFirst", remoteWasEntrySink=True, relayMinusSubmitNs=[-6, -2]))
        for start, order in [(7, "overlapping"), (8, "submitFirst")]:
            self.assertEqual(t.sibling_order(local, sample("relay", "b", start))["entrySampleOrder"], order)
        for key, value in [("invocation", "new"), ("host", "other"), ("pid", 8)]:
            self.assertRaises(ValueError, t.sibling_order, local, dict(remote, **{key: value}))
        self.assertRaises(ValueError, t.sibling_order, local, sample("relay", "b", 22))

    def test_acceptance_binds_ids_parent_and_child(self):
        from test_testnet12_selected_carrier import h, sample_tx
        from testnet12_selected_carrier import transaction_hash, chained
        cb = dict(sample_tx(), subnetworkId="01"+"00"*19)
        tx = dict(sample_tx(), payload="010032"+"11"*68+h(23)+"00"*9)
        ids = [transaction_hash(x, identifier=True) for x in (cb, tx)]
        parent = dict(header=dict(acceptedIdMerkleRoot=h(7)), transactions=[cb, tx])
        header = dict(acceptedIdMerkleRoot=chained(h(7), ids))
        child = dict(header=header, verboseData=dict(selectedParentHash=h(1)))
        group = dict(acceptingBlockHash=h(2), acceptedTransactionIds=ids)
        args = [[(h(1),), (h(2),)], {h(1): parent, h(2): child}, [group], {h(23):"model"}]
        self.assertEqual(t.accepted_readiness(*args), dict(edges=1, acceptedIds=2, readiness={"model":1}))
        header["acceptedIdMerkleRoot"] = h(9)
        self.assertRaisesRegex(ValueError, "edge", t.accepted_readiness, *args)
        ids[1] = h(8)
        header["acceptedIdMerkleRoot"] = chained(h(7), ids)
        self.assertRaisesRegex(ValueError, "sources", t.accepted_readiness, *args)
