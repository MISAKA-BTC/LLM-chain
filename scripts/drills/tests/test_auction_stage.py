"""Only synthetic observations. No peers, funds, keys or network."""
from copy import deepcopy
from pathlib import Path
import json
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from auction_stage import BASE, CONTINUOUS, SPAN, check_selected_market, check_stage, stage_clock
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

    def test_committed_book_and_listing_share_one_fee_contract(self):
        def audit():
            check_stage(h(1), list(self.orders), self.report, self.quote, self.positions)
        snap = self.report["auction"]
        audit()  # historical capture without either field
        snap["burnOnly"] = False
        with self.assertRaisesRegex(ValueError, "fee schedule"):
            audit()
        self.market["burnOnly"] = False
        audit()
        del snap["burnOnly"]
        with self.assertRaisesRegex(ValueError, "fee schedule"):
            audit()
        for book, listing in [(False, True), (True, False), (0, False), (False, 0), (None, None)]:
            snap["burnOnly"], self.market["burnOnly"] = book, listing
            with self.assertRaisesRegex(ValueError, "fee schedule"):
                audit()
        snap["burnOnly"] = self.market["burnOnly"] = True
        with self.assertRaisesRegex(ValueError, "trading fees"):
            audit()  # matching flags cannot authorize a legacy creator payout
        self.orders[h(10)].update(grossSompi=9500, burnSompi=475, creatorSompi=0)
        self.orders[h(11)]["creatorSompi"] = 0
        for row in self.orders.values():
            row["fills"][0].update(sellerNetSompi=9025, burnSompi=975, creatorSompi=0)
        audit()

    def test_selected_market_must_match_the_committing_child(self):
        view = {key: self.quote[key] for key in ("selected", "root", "paramsId", "daa")}
        view["market"] = self.market
        reply = dict(available=True, found=True, nowDaa=101, viewJson=json.dumps(view))
        check_selected_market(reply, self.quote)
        for bad in [dict(available=1), dict(found=False), dict(nowDaa=102), dict(viewJson=" "*524289),
                    dict(viewJson=reply["viewJson"].replace('"lots": 1', '"lots": 1, "lots": 1'))]:
            with self.assertRaises(ValueError):
                check_selected_market(dict(reply, **bad), self.quote)
        for change in [dict(selected=h(9)), dict(root=h(9)), dict(paramsId="b"*64), dict(daa=100),
                       dict(market=dict(self.market, phase="open")), dict(market=dict(self.market, clockAllowsCancel=1)),
                       dict(market=dict(self.market, orders=self.orders))]:
            with self.assertRaises(ValueError):
                check_selected_market(dict(reply, viewJson=json.dumps(dict(view, **change))), self.quote)

    def test_priority_even_when_money_and_quantities_balance(self):
        def audit():
            check_stage(h(1), list(self.orders), self.report, self.quote, self.positions)
        seller, buyer = self.orders[h(10)], self.orders[h(11)]
        first = dict(seller["fills"][0], maker=h(12))
        self.orders[h(12)] = dict(seller, priority=1, lots=1, status="filled", remainingLots=0, heldAtoms="0", fills=[first])
        seller["priority"] = 2
        buyer.update(priority=3, lots=2, filledLots=2, releasedSompi=1000, grossSompi=20000, burnSompi=1000, creatorSompi=200)
        buyer["fills"].insert(0, first)
        audit()
        self.orders[h(12)]["priority"], seller["priority"] = 2, 1
        with self.assertRaisesRegex(ValueError, "FIFO|better resting"):
            audit()
        self.orders[h(12)]["priority"], seller["priority"] = 1, 2
        first["block"] = h(51)
        with self.assertRaisesRegex(ValueError, "multiple blocks"):
            audit()
        first["block"] = h(50)
        buyer["fills"].reverse()
        with self.assertRaisesRegex(ValueError, "unfilled maker"):
            audit()

    def test_price_and_time_in_named_subset(self):
        from auction_stage import check_priority
        for buy, ticks in ((True, (90,100)), (False, (100,90))):
            row = dict(priority=5, buy=buy, remainingLots=0, fills=[
                dict(block=h(20), maker=h(i), taker=h(9), tick=tick) for i, tick in enumerate(ticks)])
            check_priority({h(9):row})
            row["fills"].reverse()
            with self.assertRaisesRegex(ValueError, "worse price"):
                check_priority({h(9):row})
            row["fills"].reverse()
            earlier = dict(priority=1, tick=ticks[0], buy=not buy, remainingLots=1, fills=[])
            with self.assertRaisesRegex(ValueError, "better resting"):
                check_priority({h(9):row, h(5):earlier})
            check_priority({h(9):row, h(5):dict(earlier, priority=6)})

    def test_fully_consumed_maker_was_still_live_at_earlier_hit(self):
        from auction_stage import check_priority
        for buy in (True, False):
            def match(m, t, tick):
                return dict(maker=h(m), taker=h(t), tick=tick, block=h(50+t))
            for tick in (100, 99 if buy else 101):
                with self.subTest(buy=buy, tick=tick):
                    later, earlier = match(1, 4, tick), match(2, 3, 100)
                    rows = {h(i):dict(priority=i, tick=f["tick"], buy=buy if i >= 3 else not buy,
                                      remainingLots=0, fills=[f])
                            for i, f in enumerate([later, earlier, earlier, later], 1)}
                    with self.assertRaisesRegex(ValueError, "skipped better"):
                        check_priority(rows)
                    # With no current fill, a crossing limit cannot rest
                    # across the better maker either.
                    rows[h(3)].update(remainingLots=1, fills=[])
                    rows[h(2)]["fills"] = []
                    with self.assertRaisesRegex(ValueError, "rested across"):
                        check_priority(rows)
                    rows[h(3)]["tick"] = tick-1 if buy else tick+1
                    check_priority(rows)
                    # Put both trades in the legal order. Each maker ceases
                    # to constrain subsequent takers at its own last hit.
                    rows[h(3)].update(fills=[earlier], remainingLots=0, tick=100, priority=4)
                    rows[h(2)]["fills"] = [earlier]
                    rows[h(4)]["priority"] = 3
                    check_priority(rows)

    def test_rested_remainder_cannot_become_taker_or_reorder_hits(self):
        from auction_stage import check_priority
        prior = dict(maker=h(12), taker=h(9), tick=99, block=h(19))
        hits = [dict(maker=h(9), taker=h(i), tick=100, block=h(i+20)) for i in (10, 11)]
        row = dict(priority=1, buy=True, tick=100, remainingLots=0, fills=[prior, *hits])
        orders = {h(i):dict(priority=i, buy=False, remainingLots=0, fills=[]) for i in (10, 11)}
        orders[h(9)] = row
        check_priority(orders)
        row["fills"] = [prior, *reversed(hits)]
        with self.assertRaisesRegex(ValueError, "out of time order"):
            check_priority(orders)
        row["fills"] = [*hits, prior]
        with self.assertRaisesRegex(ValueError, "became taker"):
            check_priority(orders)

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

    def test_reserved_position_cannot_also_be_spendable(self):
        def audit():
            check_stage(h(1), list(self.orders), self.report, self.quote, self.positions)
        self.positions[h(2)]["balanceAtoms"] = "18"
        audit()  # 18 seller + 1 buyer + 1 resting
        self.positions[h(2)]["balanceAtoms"] = "19"
        with self.assertRaisesRegex(ValueError, "reserved POSITION"):
            audit()
        self.positions[h(2)].update(holderAtoms="21", inventoryAtoms="79")
        with self.assertRaisesRegex(ValueError, "inconsistent selected market"):
            audit()

    def test_consistent_but_misallocated_fees_and_levels(self):
        def audit():
            check_stage(h(1), list(self.orders), self.report, self.quote, self.positions)
        for offset in ("sellerNetSompi", "creatorSompi"):
            for row in self.orders.values():
                row["fills"][0]["burnSompi"] += 1
                row["fills"][0][offset] -= 1
            with self.assertRaisesRegex(ValueError, "inconsistent trading fees"):
                audit()
            for row in self.orders.values():
                row["fills"][0]["burnSompi"] -= 1
                row["fills"][0][offset] += 1
        audit()
        self.market.update(levels=[], bestAsk=None)
        with self.assertRaisesRegex(ValueError, "missing from price level"):
            audit()

    def test_counterpart_index_is_independent_of_response_order(self):
        def audit():
            check_stage(h(1), list(self.orders), self.report, self.quote, self.positions)
        self.report["auction"]["orders"] = dict(reversed(self.orders.items()))
        audit()
        maker, taker = self.orders[h(10)], self.orders[h(11)]
        maker["fills"][0]["block"] = h(51)
        with self.assertRaisesRegex(ValueError, "inconsistent counterpart"):
            audit()
        # The maker still names a fill. A fully refunded cancellation
        # is locally balanced on the other side, but cannot match it.
        taker.update(fills=[], status="cancelled", filledLots=0, releasedSompi=10500,
                     grossSompi=0, burnSompi=0, creatorSompi=0)
        with self.assertRaisesRegex(ValueError, "missing counterpart"):
            audit()

    def test_cumulative_rounding_at_second_partial_fill(self):
        from auction_stage import matches_fees
        # Two fills at tick one. The second pays both carried remainders.
        first = dict(costSompi=100, burnSompi=9, creatorSompi=1, sellerNetSompi=90)
        second = dict(costSompi=100, burnSompi=10, creatorSompi=2, sellerNetSompi=88)
        seller = dict(buy=False, grossSompi=188, burnSompi=9, creatorSompi=1, fills=[first, second])
        self.assertTrue(matches_fees(seller, True))
        self.assertFalse(matches_fees(seller, False))
        seller["fills"].reverse()
        self.assertFalse(matches_fees(seller, True))

    def test_boundaries_and_disagreement(self):
        view = {k:v for k,v in self.market.items() if k not in ("levels","bestBid","bestAsk")}
        view.update(elapsedMs=39*SPAN+750000,phase="intake-closed",signedPeriod=str(BASE+39),settledRounds=39,
                    clockAllowsOrders=False,clockAllowsCancel=False,round=39,roundNumber=40,closeMs=111+40*SPAN,
                    priceBand=[90,110],referenceTick=100,indication={"tick":None,"lots":0},cutoffElapsedMs=39*SPAN+750000)
        self.assertEqual(stage_clock(view),39)
        late = dict(view, elapsedMs=39*SPAN+765000, cutoffElapsedMs=39*SPAN+765000)
        missing = dict(view, phase="cancel-locked", clockAllowsOrders=True, cutoffElapsedMs=None)
        for forged in (late, missing):
            with self.assertRaisesRegex(ValueError, "v6 cutoff"):
                stage_clock(forged)
        for bad in [dict(view,clockAllowsOrders=True),dict(view,round=40),dict(view,orders=[])]:
            with self.assertRaises(ValueError):
                stage_clock(bad)
        rows = [dict(market=deepcopy(self.quote), order=self.report, peer=str(i), position=self.positions, genesis=h(9)) for i in range(4)]
        compare(rows)
        rows[-1]["market"]["auction"]["openedMs"] += 1
        with self.assertRaises(ValueError):
            compare(rows)

    def test_history_replay_checks_pinned_carriage_and_can_change_peer_ids(self):
        import json
        from types import SimpleNamespace
        from unittest.mock import Mock, patch
        from auction_four import retained_stage, replay_result
        from auction_stage import replay_stage

        genesis, params, model = h(9), self.report["paramsId"], h(1)
        rows = [dict(peer=f"old-{i}", genesis=genesis, order=self.report, market=self.quote,
                     position=self.positions) for i in range(4)]
        image = compare(rows)
        args = SimpleNamespace(genesis=genesis, params=params, stage_model=model, order=list(self.orders))
        args.retained = retained_stage(image, genesis, params, model, args.order)
        for field, value in (("stage", "listing"), ("genesis", h(30))):
            with self.assertRaises(ValueError):
                retained_stage(dict(image, **{field:value}), genesis, params, model, args.order)
        changed = deepcopy(image)
        changed["observations"][2] = dict(rows[2], order=dict(self.report, root=h(99)))
        with self.assertRaises(ValueError):
            retained_stage(changed, genesis, params, model, args.order)

        stamp = (h(90), h(6), 130, genesis, params, 3)
        start = (stamp, h(90), genesis, params)
        header = dict(parent=h(21), block=h(22))
        receipt = dict(parent=h(21), root=h(12), bytes=1, sha256="0"*64)
        def replay(i, *, selected=header, end=stamp, data=receipt, quote=None):
            rpc = Mock()
            rpc.call.return_value = dict(p2pId=f"new-{i}")
            with patch("palw_fleet_pin.selected", side_effect=[header, selected]), \
                 patch("palw_devnet_spent.pinned_carriage", return_value=data), \
                 patch("auction_stage.read_generation", return_value=(end, h(91), genesis, params)), \
                 patch("auction_stage.subprocess.check_output",
                       side_effect=map(json.dumps, (self.report, quote or self.quote))) as cli:
                result = replay_stage(rpc, ["cli", "auction-status"], args, start, f"new-{i}", [2*i+1, 2*i+2])
                for call in cli.call_args_list:
                    self.assertEqual(call.args[0][-2:], ["--commitment-block", h(22)])
                return result
        restored = [replay(i) for i in range(4)]
        self.assertEqual(replay_result(restored, args)["stage"], "replay")
        for scenario in (dict(selected=dict(header, parent=h(20))), dict(end=stamp[:-1]+(4,)),
                         dict(data=dict(receipt, root=h(44))), dict(quote=dict(self.quote, daa=111))):
            with self.assertRaises(ValueError):
                replay(0, **scenario)
        for peer in (None, True, 3, [], "", "  ", "new-0 "):
            with self.subTest(peer=peer), self.assertRaisesRegex(ValueError, "distinct peer IDs"):
                replay_result(restored[:3]+[dict(restored[3], peer=peer)], args)
        for fourth in [restored[0], replay(3, data=dict(receipt, sha256="1"*64))]:
            with self.assertRaises(ValueError):
                replay_result(restored[:3]+[fourth], args)

    def test_named_orders_and_market_use_identical_witness(self):
        import auction_four as probe
        import auction_stage as stage
        import json
        from unittest.mock import Mock, patch
        args = Mock(verify_switch=None, verify_listing=None, cli=Path(__file__), params=self.report["paramsId"], order=list(self.orders), genesis=h(9),
                    stage_model=h(1), paid_devnet_profile=None, paid_falcon=["/private/trial.json", "b"*64], common_role_release_v2=None,
                    tb1_generation_rules=None, gc2_isolated_profile=None, gc2_capacity=None, minimal_gc2_activation=None)
        start = (("init",), h(21), args.genesis, args.params)
        current = (("tip",), h(22), args.genesis, args.params)
        initial = dict(self.report, selected=h(20), committedBy=h(21), explicitHeader=False)
        def serve(method, params=None):
            if method == "getInfo":
                return {"p2pId": "isolated"}
            if method == "getPalwFenceSchedule":
                self.assertEqual(params, dict(view="moe3-listing-v1", key=h(21)+"/"+h(1)))
                quote = dict(selected=h(21), root=h(12), paramsId=args.params, daa=101, market=self.market)
                return dict(available=True, found=True, nowDaa=101, viewJson=json.dumps(quote))
            self.assertEqual(method, "getMoe3Position")
            self.assertEqual(params["parent"], h(21))
            return self.positions[params["owner"]]
        header = {"verboseData": dict(isChainBlock=True, selectedParentHash=h(21))}
        with patch.object(probe, "WsRpc") as rpc, patch.object(probe, "read_generation", side_effect=[start,current,current]), \
             patch.object(stage, "read_generation", side_effect=[start,current]), \
             patch.object(probe, "chain_read", return_value={"addedChainBlockHashes":[h(22)]}), \
             patch.object(probe, "block_read", return_value=header), patch.object(stage, "block_read", return_value=header), \
             patch.object(probe.subprocess, "check_output", side_effect=map(json.dumps, (initial, self.report, self.quote))) as cli:
            rpc.return_value.call.side_effect = serve
            result = probe.collect(args, (8800, 8801))
            self.assertEqual(result["market"], self.quote)
            for call in cli.call_args_list:
                argv = call.args[0]
                pos = argv.index("--paid-falcon")
                self.assertEqual(argv[pos+1:pos+3], args.paid_falcon)
            for call in cli.call_args_list[1:]:
                self.assertEqual(call.args[0][-2:], ["--commitment-block",h(22)])
            rpc.return_value.close.assert_called_once()

    def test_last_listing_replay_rejects_stale_release_clock_and_price(self):
        # Adapt a legacy trade pair to the v6 time encoding. Exercise the
        # reader and arithmetic only. This is not live four-peer evidence.
        import auction_round as oracle
        from test_auction_round import observations
        a,b = (data["observations"][0] for data in observations())
        orders = a["order"]["auction"]["orders"]
        model = next(iter(orders.values()))["model"]
        for row in orders.values():
            row.update(period=BASE+39,expiresMs=40*SPAN)
        current = dict(self.market, model=model, levels=[],bestAsk=None)
        initial = {k:v for k,v in current.items() if k not in ("levels","bestBid","bestAsk")}
        initial.update(phase="intake-closed",elapsedMs=40*SPAN-1,round=39,roundNumber=40,
                       settledRounds=39,clockAllowsOrders=False,clockAllowsCancel=False,
                       cutoffElapsedMs=39*SPAN+750000,closeMs=111+40*SPAN,
                       referenceTick=100,priceBand=[95,105],signedPeriod=str(BASE+39),indication=dict(tick=100,lots=1,priceSompi=9500))
        for image, view in ((a,initial),(b,current)):
            image["market"]=dict(image["order"], auction=view)
            image["order"]["auction"].update(contract="listing-clob-v1",period=None,elapsedMs=111+view["elapsedMs"])
        clock = bytes.fromhex(model+h(4))+oracle.le(111)+oracle.le(111+40*SPAN)+bytes([40,0,0])
        root = oracle.book_commitment(a["order"]["auction"], oracle.check_snapshot(a,"open",listing=True),
                                      next_clock=clock,listing_period=39)
        block = b["order"]["selected"]
        receipt = oracle.digest(b"receipt",bytes.fromhex(block+model)+int(39).to_bytes(8,"big")+bytes.fromhex(root))
        for row in b["order"]["auction"]["orders"].values():
            row["clearing"].update(inputRoot=root,receipt=receipt,block=block,period=39)
        self.assertEqual(oracle.audit(a,b,switch=True)["refundSompi"],10000)
        for bad in ("price","release","origin","carry"):
            trial = deepcopy(b)
            row = next(iter(trial["order"]["auction"]["orders"].values()))
            if bad=="price":
                row["clearing"]["priceSompi"] += 1
            elif bad=="release":
                row["releasedSompi"] += 1
            elif bad=="origin":
                trial["market"]["auction"]["listingBlock"]=h(27)
            else:
                trial["market"]["auction"].update(levels=[dict(buy=True,tick=88,lots=1)],bestBid=88)
            with self.assertRaises(ValueError):
                oracle.audit(a,trial,switch=True)

    def test_empty_book_and_visibility_comparison(self):
        from auction_visibility import compare, indication
        self.assertIsNone(indication({}))
        self.assertIsNone(indication({"1":dict(owner="1",buy=False,tick=102,lots=5)}))
        rows=compare()["rows"]
        self.assertEqual(rows["1ms-min0"]["different_indication"],0)
        self.assertEqual(rows["30000ms-min3"]["different_indication"],75)
        for mark in (9800,10400):
            baseline=rows["1ms-min0"]
            for row in rows.values():
                delta=(baseline["filled_lots"]-row["filled_lots"])*mark-baseline["paid_sompi"]+row["paid_sompi"]
                self.assertEqual(row["public_minus_display_sompi"][str(mark)], delta)
