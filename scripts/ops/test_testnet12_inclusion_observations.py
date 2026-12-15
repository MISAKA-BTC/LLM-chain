"""Synthetic inclusion fixtures. Public observations remain outside the checkout."""
import unittest

from testnet12_inclusion_observations import credited, reconcile


def identifier(number):
    return f"{number:0128x}"


def fixture():
    candidates = [[identifier(i), identifier(i + 100), i + 2] for i in range(29)]
    candidates[9][0] = "1ae1e671" + "0" * 120
    pairs = [dict(source=source, origin=origin, selectedSource=identifier(i + 200),
                  selectedId=identifier(i + 300), acceptedAt=merge - 1, mergeAt=merge,
                  outs=[[600_000 if i < 5 else 799_913, "ab" * 71]], spent=[])
             for i, (source, origin, merge) in enumerate(candidates[:6])]
    ordinary = dict(tx="572d6c14" + "1" * 120, src="2fb75fc7" + "2" * 120, source=candidates[9][0],
                    hash=identifier(400), acceptedAt=10, mergeAt=11, fee=806_462)
    spent = {identifier(i + 500) + ":0": identifier(i + 501) for i in range(31)}
    spent[identifier(531) + ":0"] = ordinary["tx"]
    spent[ordinary["tx"] + ":0"] = identifier(532)
    return dict(coinbases=candidates, overlap=pairs, nonCoin=[ordinary], amount=3_799_913, spent=spent)


class InclusionTests(unittest.TestCase):
    def test_equal_amounts_to_same_script_keep_only_distinct_selected_outpoints(self):
        data = fixture()
        result = reconcile(data)
        self.assertEqual(result["acceptedOutputs"], {p["selectedId"] + ":0": p["outs"][0][0]
                                                      for p in data["overlap"]})
        self.assertEqual(result["amountSompi"], 3_799_913)
        self.assertFalse(result["maturityChecked"])
        self.assertFalse(result["currentUtxoSetChecked"])
        ordinary = result["ordinary"]
        self.assertEqual(ordinary["reportedAcceptedSource"], data["nonCoin"][0]["src"])
        self.assertEqual(ordinary["laterInclusion"], data["nonCoin"][0]["source"])
        self.assertEqual((ordinary["accountingEntries"], ordinary["feeSompi"]), (1, 806_462))

    def test_source_match_is_required_even_when_duplicate_appears_first(self):
        self.assertEqual(credited([("later", "tx", 9), ("original", "tx", 4)], {"tx": "original"}), {"tx": 4})
        for sources in [["later"], ["original", "original"]]:
            with self.assertRaises(ValueError):
                credited([(src, "tx", 4) for src in sources], {"tx": "original"})

    def test_reject_confused_pairs_and_spending(self):
        for change in [
            lambda d, p, q, t: p.update(selectedId=q["origin"]),
            lambda d, p, q, t: p.update(selectedId=q["selectedId"]),
            lambda d, p, q, t: p.update(origin=q["origin"]),
            lambda d, p, q, t: p.update(selectedSource=p["source"]),
            lambda d, p, q, t: p.update(outs=[[600_000, "00" * 71]]),
            lambda d, p, q, t: p.update(outs=[[600_001, "ab" * 71]]),
            lambda d, p, q, t: p.update(spent=[0]),
            lambda d, p, q, t: d["spent"].update({p["selectedId"] + ":0": d["spent"].pop(identifier(500) + ":0")}),
            lambda d, p, q, t: t.update(src=t["source"]),
            lambda d, p, q, t: t.update(acceptedAt=t["mergeAt"]),
            lambda d, p, q, t: d["spent"].update({identifier(531) + ":0": identifier(533)}),
            lambda d, p, q, t: d["nonCoin"].append(t),
        ]:
            with self.subTest(line=change.__code__.co_firstlineno):
                data = fixture()
                change(data, *data["overlap"][:2], data["nonCoin"][0])
                with self.assertRaises(ValueError):
                    reconcile(data)


class ArchivedAddressTests(unittest.TestCase):
    def test_acceptance_window_does_not_include_extension(self):
        from testnet12_inclusion_replay import check_coverage

        accepted = {i: (148 if i < 181 else 149, {}) for i in range(197)}
        self.assertEqual(check_coverage(accepted, 181), 181)
        with self.assertRaises(ValueError):
            check_coverage(accepted, 197)
        accepted[181] = (148, {})
        with self.assertRaises(ValueError):
            check_coverage(accepted, 181)

    def test_address_limit_is_independent_of_exact_utxo_reads(self):
        from copy import deepcopy
        from testnet12_inclusion_replay import check_views

        tip = dict(daa=30624, h=identifier(1))
        query = dict(available=True, sink=tip["h"], virtualDaa=30624, outpoints=[
            dict(outpoint="a:0", present=False),
            dict(outpoint="b:0", present=True, amount=10, blockDaaScore=30546,
                 isCoinbase=True, scriptVersion=0, scriptHex="ad"),
        ])
        info = dict(virtualDaaScore=30624, networkId="testnet-12", hasUtxoIndex=True, isSynced=True)
        baseline = dict(v=query, end=tip["h"], info=info, error="reply exceeds audit budget")
        expected = {"a:0": None, "b:0": (10, 30546, 0, "ad")}
        peers = {name: deepcopy(baseline) for name in "abcd"}
        check_views(peers, tip, expected)
        for change in [
            lambda r: r.pop("error"),
            lambda r: r.update(count=0),
            lambda r: r["v"].update(available=False),
            lambda r: r["v"]["outpoints"][0].update(present=True),
            lambda r: r["v"]["outpoints"][1].update(blockDaaScore=30624),
            lambda r: r["v"]["outpoints"].append(r["v"]["outpoints"][1]),
        ]:
            for count in [1, 4]:
                with self.subTest(line=change.__code__.co_firstlineno, count=count):
                    altered = deepcopy(peers)
                    for name in "abcd"[:count]:
                        change(altered[name])
                    with self.assertRaises(ValueError):
                        check_views(altered, tip, expected)
