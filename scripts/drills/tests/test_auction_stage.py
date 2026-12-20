"""Only synthetic observations. No peers, funds, keys or network."""
from copy import deepcopy
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from auction_stage import BASE, CONTINUOUS, SPAN, check_stage, stage_clock
from auction_four import compare


def h(n):
    return f"{n:0128x}"


class Stage(unittest.TestCase):
    def setUp(self):
        self.market = dict(model=h(1), listingBlock=h(4), openedMs=111, switchMs=111+40*SPAN, elapsedMs=40*SPAN,
                           phase="continuous", signedPeriod=str(CONTINUOUS), settledRounds=40,
                           settlement="provisional", clockAllowsOrders=True, clockAllowsCancel=True,
                           levels=[dict(buy=False, tick=100, lots=1)], bestBid=None, bestAsk=100, lotAtoms="1")
        fill = dict(maker=h(10), taker=h(11), lots=1, tick=100, block=h(50), costSompi=10000,
                    sellerNetSompi=8836, burnSompi=970, creatorSompi=194)
        one = dict(owner=h(2), model=h(1), status="partial", lots=2, filledLots=1, remainingLots=1,
                   buy=False, tick=100, releasedSompi=0, releasedAtoms="0", heldAtoms="1", grossSompi=9400,
                   burnSompi=470, creatorSompi=94, priority=1, settlement="provisional", fills=[fill])
        two = dict(one, owner=h(3), status="filled", lots=1, remainingLots=0, buy=True, tick=105, heldAtoms="0",
                   grossSompi=10000, releasedSompi=500, burnSompi=500, creatorSompi=100, priority=2, fills=[dict(fill)])
        self.orders = {h(10):one, h(11):two}
        self.positions = {h(i):dict(parent=h(21), root=h(12), model=h(1), quantityProfile="MOE3", decimals=8,
                          inventoryAtoms="80", holderAtoms="20", retiredAtoms="0", issuedAtoms="100",
                          seedFloorSompi="500", realSompi="510", balanceAtoms="1", nextNonce="1") for i in (2,3)}
        base = dict(root=h(12), selected=h(21), committedBy=h(22), paramsId="a"*64, daa=101, explicitHeader=True)
        self.quote = dict(base, auction=self.market)
        self.report = dict(base, auction=dict(contract="listing-clob-v1", period=None, orders=self.orders,
                           elapsedMs=111+40*SPAN, rules=dict(lotAtoms="1")))

    def test_continuous_and_corrupt_ledger(self):
        def audit():
            check_stage(h(1), list(self.orders), self.report, self.quote, self.positions)
        audit()
        for row, name, value in [(self.orders[h(10)],"priority",3),(self.orders[h(11)],"releasedSompi",501),
                    (self.orders[h(10)]["fills"][0],"sellerNetSompi",9000), (self.quote,"root",h(11)),
                    (self.orders[h(10)],"heldAtoms","0"),(self.market,"bestAsk",101),
                    (self.positions[h(2)],"realSompi","499"),(self.orders[h(11)],"owner",h(2))]:
            old = row[name]
            row[name] = value
            with self.assertRaises(ValueError):
                audit()
            row[name] = old

    def test_boundaries_and_disagreement(self):
        view = {k:v for k,v in self.market.items() if k not in ("levels","bestBid","bestAsk")}
        view.update(elapsedMs=39*SPAN+750000,phase="intake-closed",signedPeriod=str(BASE+39),settledRounds=39,
                    clockAllowsOrders=False,clockAllowsCancel=False,round=39,roundNumber=40,closeMs=111+40*SPAN,
                    priceBand=[90,110],referenceTick=100,indication={"tick":None,"lots":0},cutoffElapsedMs=39*SPAN+750000)
        self.assertEqual(stage_clock(view),39)
        for bad in [dict(view,clockAllowsOrders=True),dict(view,round=40),dict(view,orders=[])]:
            with self.assertRaises(ValueError):
                stage_clock(bad)
        rows = [dict(market=deepcopy(self.quote), order=self.report, peer=str(i), position=self.positions, genesis=h(9)) for i in range(4)]
        compare(rows)
        rows[-1]["market"]["auction"]["openedMs"] += 1
        with self.assertRaises(ValueError):
            compare(rows)
