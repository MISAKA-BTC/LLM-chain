"""Synthetic continuous books. Run this file directly to print the comparison."""
from copy import deepcopy
import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from auction_depth import analyze
from auction_four import compare
from auction_stage import CONTINUOUS, SPAN


def h(i):
    return f"{i:0128x}"


PARAMS = dict(genesis=h(9), params="1"*64, model=h(1), seller=h(2), lots=30,
              floor=90, cap=4, registered=True, purchase=70_000, lp=20_000)


def capture(bids):
    orders, positions = {}, {}
    levels = { (False, 120): 10 }
    for i, (tick, n) in enumerate([(120, 10), *bids]):
        owner = h(i+3)
        positions[owner] = dict(parent=h(20), root=h(21), model=h(1), quantityProfile="MOE3", decimals=8,
                                virtualSompi="500000", realSompi="500000", seedFloorSompi="0",
                                inventoryAtoms="200", holderAtoms="100", retiredAtoms="0", issuedAtoms="300",
                                balanceAtoms="0" if i else "60", nextNonce="1")
        if i:
            levels[True, tick] = levels.get((True, tick), 0)+n
        orders[h(i+100)] = dict(status="resting", model=h(1), owner=owner, buy=bool(i), tick=tick,
                                priority=i+1, lots=n, filledLots=0, remainingLots=n, grossSompi=0,
                                heldSompi=tick*100*n if i else 0, heldAtoms="0" if i else str(n),
                                releasedSompi=0, releasedAtoms="0", settlement="provisional",
                                expiresMs=41*SPAN, deadlineDaa=110, burnSompi=0, creatorSompi=0, fills=[])
    rules = dict(lotAtoms="1", maxTick=512, maxLots=4096, maxOrders=64)
    snap = dict(contract="listing-clob-v1", rules=rules, elapsedMs=40*SPAN+111, orders=orders, period=None)
    view = dict(phase="continuous", model=h(1), openedMs=111, listingBlock=h(22), elapsedMs=40*SPAN,
                switchMs=40*SPAN+111, bestBid=max((t for t, n in bids), default=None), bestAsk=120,
                levels=[dict(buy=b, tick=t, lots=q) for (b,t),q in levels.items()],
                lotAtoms="1", signedPeriod=str(CONTINUOUS), settlement="provisional", settledRounds=40,
                clockAllowsCancel=True, clockAllowsOrders=True)
    base = dict(selected=h(20), root=h(21), committedBy=h(23), daa=100, paramsId="1"*64, explicitHeader=True)
    return compare([deepcopy(dict(peer=str(i), genesis=h(9), order=dict(base, auction=snap),
                                  market=dict(base, auction=view), position=positions)) for i in range(4)])


def study():
    cases = dict(no_buyer=[], below_limit=[(89, 40)], thin=[(90, 7), (100, 5)],
                 deep=[(91, 20), (100, 15), (100, 10)], fragmented=[(100, 6)]*5)
    return dict(scope="synthetic, same input pool, independent scenarios, no node or order",
                inputs=PARAMS, bids=cases, results={k:analyze(capture(v), **PARAMS) for k,v in cases.items()})


class Depth(unittest.TestCase):
    def test_registered_market_uses_the_selected_burn_only_book(self):
        image = capture([(100, 1)])
        for obs in image["observations"]:
            obs["order"]["auction"]["burnOnly"] = True
        with self.assertRaisesRegex(ValueError, "book fee schedule"):
            analyze(image, **PARAMS)
        for obs in image["observations"]:
            obs["market"]["auction"]["burnOnly"] = True
        sale = analyze(image, **PARAMS)["sale"]
        self.assertEqual((sale["buyerSompi"], sale["sellerSompi"], sale["burnSompi"], sale["creatorSompi"]),
                         (10000, 9025, 975, 0))

    def test_scenario_totals_and_prices(self):
        result = study()["results"]
        for name, row in result.items():
            self.assertEqual(row["internal"], dict(budgetSompi=70000, boughtAtoms=13, lpAtoms=3,
                             minerAtoms=10, finalHolderAtoms=110, finalInventoryAtoms=190, finalRealSompi=590000))
            sale = row["sale"]
            self.assertEqual(sale["soldLots"]+sale["restingLots"]+sale["unreservedLots"], 30)
            self.assertEqual(sale["sellerSompi"]+sale["creatorSompi"]+sale["burnSompi"], sale["buyerSompi"])
            if name in ("no_buyer", "below_limit", "fragmented"):
                self.assertIsNone(sale["sellerGapBps"])
                self.assertEqual(sale["fills"], [])
        self.assertEqual(result["fragmented"]["sale"]["outcome"], "match-limit")
        thin = result["thin"]["sale"]
        self.assertEqual((thin["soldLots"], thin["restingLots"], thin["buyerSompi"]), (12,18,113000))
        self.assertEqual(thin["sellerSompi"], 106220-5311-1062)
        self.assertEqual((thin["buyerGapBps"], thin["sellerGapBps"]), (7488,5452))
        discount = analyze(capture([(100, 30)]), **dict(PARAMS, purchase=2_000_000))["sale"]
        self.assertEqual(discount["sellerGapBps"], -4124)
        deep = result["deep"]["sale"]
        self.assertEqual([(f["priority"], f["lots"]) for f in deep["fills"]], [(3,15),(4,10),(2,5)])
        self.assertEqual(deep["soldLots"], 30)

    def test_self_match_capacity_and_cumulative_rounding(self):
        image = capture([(91, 1), (91, 1)])
        own = analyze(image, **dict(PARAMS, seller=h(5)))["sale"]
        self.assertEqual((own["soldLots"], own["unreservedLots"], own["outcome"]), (1,29,"self-match-prevented"))
        for registered in (True,False):
            sale = analyze(image, **dict(PARAMS, registered=registered))["sale"]
            gross = 182 * (94 if registered else 95)
            self.assertEqual(sale["sellerSompi"], gross-gross//20-(gross//100 if registered else 0))
        for obs in image["observations"]:
            obs["order"]["auction"]["rules"]["maxLots"] = 30
        sale = analyze(image, **PARAMS)["sale"]
        self.assertEqual((sale["outcome"],sale["soldLots"]), ("book-capacity",0))

    def test_cli_matches_report(self):
        import hashlib
        import subprocess
        import tempfile
        image = capture([(90, 7), (100, 5)])
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder)/"continuous.json"
            raw = json.dumps(image).encode()
            path.write_bytes(raw)
            cmd = [sys.executable, "-B", str(Path(__file__).resolve().parents[1]/"auction_depth.py"), str(path)]
            for name, value in PARAMS.items():
                cmd.append("--"+name)
                if name != "registered":
                    cmd.append(str(value))
            expected = analyze(image, **PARAMS)
            expected["captureSha256"] = hashlib.sha256(raw).hexdigest()
            self.assertEqual(json.loads(subprocess.check_output(cmd, timeout=15)), expected)

    def test_no_incomplete_or_mixed_capture(self):
        for kind in ("missing", "pool", "expiry", "header", "peer", "dust", "cap"):
            image, inputs = capture([(100,10)]), PARAMS.copy()
            for obs in image["observations"]:
                if kind == "missing":
                    del obs["order"]["auction"]["orders"][h(101)]
                if kind == "pool":
                    obs["position"][h(4)]["virtualSompi"] = "400000"
                if kind == "expiry":
                    obs["order"]["auction"]["orders"][h(101)]["expiresMs"] = 40*SPAN-1
            if kind == "peer":
                image["observations"][0]["peer"] = "3"
            if kind == "header":
                image["observations"][1]["market"]["root"] = h(40)
            if kind == "dust":
                inputs.update(purchase=5,lp=1)
            if kind == "cap":
                inputs.update(cap=0)
            with self.subTest(kind=kind), self.assertRaises(ValueError):
                analyze(image, **inputs)


if __name__ == "__main__":
    print(json.dumps(study(), indent=2))
