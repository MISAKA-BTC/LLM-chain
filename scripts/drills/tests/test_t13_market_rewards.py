"""Generated receipts only. No test here counts as live Devnet evidence."""
from copy import deepcopy
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import t13_market_rewards as m
import test_observe_successor_four as fixtures
sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_paid_model_admission_fleet as fleet

h = fixtures.h
MODEL = h(15)


def example(paid=1):
    _, _, views, claim, successor, _, cfg = fixtures.fixture()
    first, later = views[1:3]
    for view in (first, later):
        view["state"]["original"]["model"] = MODEL
    state = first["state"]
    state["expiredUnissuedRight"] = None
    state["nominalReward"] = dict(reservedSompi="100", rewardSompi="99", unconsumedSompi="1")
    state["feeFinalization"]["paidServiceSompi"] = str(paid)
    refund = min(4, paid)
    quote = dict(version=2, offer=h(131), claim=claim, payer=h(17), fee_finalization=h(192),
                 nominal_sompi=99, panel_budget_sompi=4, paid_service_sompi=paid,
                 reimbursement_sompi=refund, unissued_sompi=4-refund, issued_sompi=95+refund)
    state["actualIssuance"]["quote"] = quote
    state["finalizedEconomics"] = deepcopy(quote)
    proof = state["retainedSourceConfirmation"]
    proof["issuanceDaa"] = "35"
    proof["confirmations"][0].update(acceptedDaa="34", work=h(1600), certificate=h(1601), attempt=h(1602),
                                     originalBlock=h(1603), executionAnchor=h(1604), acceptedBlock=h(1605))
    funding = dict(transactionId=h(1001), index=0, outputSompi=str(95+refund), sourcePolicy="market-expiry-burn-v2")
    service = dict(awardBlock=h(901), applied=True, sourceTransactionId=h(1001), sourceIndex=0,
                   amountSompi=str(4+refund), remainder=dict(transactionId=h(1002), index=1, sompi="91"))
    reserve = dict(reserveSompi="91", applied=True, marketFillBlock=h(1003), sourceTransactionId=h(1002),
                   sourceIndex=1, remainder=None)
    receipt = dict(block=h(901), source=h(902), work=h(141), reservation=h(138), model=MODEL,
                   workConsumed=True, coinbaseSompi="99", purchaseSompi="72", lpSompi="19", bftSompi="4",
                   panelSompi="4", bftPaid=True, bftHeldSompi="0", unallocatedSompi="0",
                   marketTerminal=h(1003), grossAtoms="73", lpAtoms="19", minerAtoms="54")
    settlement = dict(version=2, offer=h(131), payer=h(17), feeFinalization=h(192), nominalSompi="99",
                      actualIssuedSompi=str(95+refund), panelBudgetSompi="4", paidServiceSompi=str(paid),
                      payerReimbursementSompi=str(refund), unissuedSompi=str(4-refund))
    award = dict(kind="palwMoe3Award", version=1, root=h(932), selectedBlock=h(931), claim=claim,
                 marketBurn=None, fundingOutput=funding, serviceFunding=service, marketReserveFunding=reserve,
                 receipt=receipt, minimalReviewSettlement=settlement)
    return first, later, award, cfg["network"]


def order(side, terminal):
    buy = side != "sell"
    tick = {"sell": 3, "buy": 4, "cancel": 2}[side]
    status = ("cancelled" if side == "cancel" else "filled") if terminal else "resting"
    filled = "2" if status == "filled" else "0"
    gross = (600 if buy else 570) if filled == "2" else 0
    fill = dict(block=h(3000), maker=SPEC["sell"], taker=SPEC["buy"], tick="3", lots="2",
                costSompi="600", sellerNetSompi="542", burnSompi="58", creatorSompi="0") if gross else None
    return dict(singleFill=fill, orderId=SPEC[side], owner=SPEC["buyer" if buy else "seller"], buy=buy, model=MODEL,
                status=status, tick=str(tick), lots="2", filledLots=filled, remainingLots="0" if terminal else "2",
                lotAtoms="25", heldSompi="400" if buy and not terminal else "0",
                heldAtoms="50" if not buy and not terminal else "0", releasedAtoms="0",
                releasedSompi=str(200*tick-gross) if terminal and buy else "0",
                grossSompi=str(gross), burnSompi=str(gross//20), creatorSompi="0",
                walletAtoms=("55" if terminal else "5") if buy else "10", settlement="provisional",
                expiresMs=None if terminal else "30000100", deadlineDaa=None if terminal else "111",
                marketOriginElapsedMs="0", marketElapsedMs="30000000", marketLagMs="0", marketMaxStepMs="500")


SPEC = dict(buyer=h(400), seller=h(401), sell=h(402), cancel=h(403), buy=h(404), claim=h(130), successor=h(230))


class MarketRewardTests(unittest.TestCase):
    def test_non_divisible_and_both_sides_of_cap(self):
        for paid, issued in [(0, 95), (1, 96), (4, 99), (55, 99)]:
            view, _, award, _ = example(paid)
            self.assertEqual(m.settlement(view["state"], award, MODEL)["issuedSompi"], str(issued))

    def test_terminal_is_not_enough(self):
        for field, key, bad in [
            ("receipt", "lpAtoms", "20"), ("receipt", "bftPaid", False),
            ("receipt", "workConsumed", False), ("receipt", "purchaseSompi", "71"),
            ("receipt", "model", h(666)), ("receipt", "reservation", h(111)),
            ("serviceFunding", "amountSompi", "8"), ("marketReserveFunding", "applied", False),
            ("marketReserveFunding", "sourceIndex", 2), ("fundingOutput", "outputSompi", "99"),
            ("minimalReviewSettlement", "unissuedSompi", "0"),
        ]:
            with self.subTest(key=key):
                view, _, award, _ = example()
                award[field][key] = bad
                with self.assertRaises(ValueError):
                    m.settlement(view["state"], award, MODEL)

    def test_bad_maturity_and_forged_quote(self):
        for key in ("work", "unused", "paid", "zero", "expiry"):
            view, _, award, _ = example()
            state = view["state"]
            proof = state["retainedSourceConfirmation"]
            if key == "work":
                proof["confirmations"][0]["work"] = proof["ownWork"]
            if key == "unused":
                state["nominalReward"]["unconsumedSompi"] = "0"
            if key == "paid":
                state["feeFinalization"]["paidServiceSompi"] = "2"
            if key == "zero":
                proof["confirmations"][0]["weightLittleEndianHex"] = proof["totalWorkLittleEndianHex"] = "0"*128
            if key == "expiry":
                state["expiredUnissuedRight"] = {}
            with self.assertRaises(ValueError):
                m.settlement(state, award, MODEL)

    def setUp(self):
        self.start = dict(wallets=dict(buyer=5, seller=60))
        self.book = {k: order(k, False) for k in ("sell", "cancel")}
        self.end = {k: order(k, True) for k in ("sell", "cancel", "buy")}
        for row in list(self.book.values()) + list(self.end.values()):
            m.orders.check_state(row, row["orderId"], 30000000)
        self.open = m.market("open", MODEL, SPEC, dict(buyer=5, seller=10), self.book, self.start)

    def test_wallet_maker_price_and_release(self):
        result = m.market("settled", MODEL, SPEC, dict(buyer=55, seller=10), self.end, self.open)
        self.assertEqual(result["sellerNetSompi"], "542")
        for side, key, value in [("cancel", "status", "expired"), ("cancel", "releasedSompi", "399"),
                                 ("sell", "burnSompi", "29"), ("sell", "grossSompi", "600"),
                                 ("buy", "creatorSompi", "1"), ("buy", "owner", SPEC["seller"]),
                                 ("sell", "tick", "2"), ("buy", "walletAtoms", "105")]:
            with self.subTest(key=key):
                end = deepcopy(self.end)
                end[side][key] = value
                with self.assertRaises(ValueError):
                    m.market("settled", MODEL, SPEC, dict(buyer=55, seller=10), end, self.open)
        with self.assertRaises(ValueError):
            m.market("open", MODEL, SPEC, dict(buyer=5, seller=10), self.book, dict(wallets=dict(buyer=5, seller=10)))

    def test_unrelated_trades_with_identical_amounts(self):
        for side in ("buy", "sell"):
            self.end[side]["singleFill"]["maker"] = h(888)
        with self.assertRaisesRegex(ValueError, "maker/taker"):
            m.market("settled", MODEL, SPEC, dict(buyer=55, seller=10), self.end, self.open)

    def test_pinned_native_views_and_later_job(self):
        first, later, award, network = example()
        node = dict(network, importEpoch=0)
        point = dict(block=h(931), blue=100, daa=100, nowDaa=101, openBlue=18, startBlue=10)
        replies = {SPEC["claim"]: first, SPEC["successor"]: later, "moe3-award": award}
        for side, row in self.end.items():
            replies[SPEC[side]] = dict(first, kind=m.orders.VIEW, state=row, orderId=SPEC[side])
        for side, atoms in (("seller", "10"), ("buyer", "55")):
            replies[SPEC[side]] = dict(version=1, kind="palwMoe3Wallet", selectedBlock=h(931), model=MODEL,
                                       payer=SPEC[side], atoms=atoms, marketExists=True)

        class Peer:
            def call(self, method, params):
                assert method == "getPalwFenceSchedule"
                key = params["key"].split("/")[-1]
                status = params["view"] in ("moe3-award", "moe3-wallet")
                doc = replies["moe3-award" if params["view"] == "moe3-award" else key]
                return dict(available=True, found=True, nowDaa=101 if status else 100, viewJson=json.dumps(doc))

        def read():
            return m.read_model(Peer(), node, ("settled", point, network), MODEL, SPEC, self.open)
        chain = {h(3000): 19, h(134): 21, h(901): 35, h(1003): 38, h(234): 41}
        with patch.object(m, "selected", side_effect=lambda _, block: dict(blue=chain[block], daa=chain[block])):
            self.assertEqual(read()["economics"]["issuedSompi"], "96")
            chain[h(1003)] = 41
            with self.assertRaisesRegex(ValueError, "follow settlement"):
                read()
            chain[h(1003)] = 38
            award["root"] = h(9999)
            with self.assertRaisesRegex(ValueError, "roots differ"):
                read()
            first["importEpoch"] = "1"
            with self.assertRaisesRegex(ValueError, "current checkpoint"):
                read()


class FleetTests(unittest.TestCase):
    def setUp(self):
        self.plan = dict(genesis=h(1), minimalActivation=h(2),
                         models={k:dict(buyer=h(99), seller=h(98)) for k in fleet.IDS if k != m.BASE})
        self.peers = [fleet.Peer(i) for i in range(4)]

    def collect(self):
        return m.collect(self.peers, fleet.MANIFEST, "0"*64, self.plan, "before", None, None)

    def test_six_markets_and_recovery_class(self):
        def observe(peer, node, ctx, model, spec, previous):
            return dict(wallets=dict(buyer=0, seller=5))
        with patch.object(m, "read_model", side_effect=observe) as reader:
            report = self.collect()
            self.assertEqual(reader.call_count, 24)
            self.assertEqual(report["unattended"], "not_checked")
            self.assertEqual(len(report["rows"]), 6)
            self.peers[3].classes.pop()
            with self.assertRaisesRegex(ValueError, "admissions"):
                self.collect()

    def test_eight_markets_no_fallback_to_four(self):
        self.peers.extend(fleet.Peer(i) for i in range(4, 8))
        with patch.object(m, "read_model", return_value=dict(atoms=10)) as reader:
            result = self.collect()
            self.assertEqual(len(result["nodes"]), 8)
            self.assertEqual(reader.call_count, 48)
        with patch.object(m, "read_model", side_effect=lambda p, *args: dict(atoms=10+(p.index==7))):
            with self.assertRaisesRegex(ValueError, "replicas disagree"):
                self.collect()
        with self.assertRaisesRegex(ValueError, "four or eight"):
            m.pin(self.peers[:7], fleet.h(2), fleet.MANIFEST)

    def test_single_replica_differs(self):
        with patch.object(m, "read_model", side_effect=lambda peer, *args:dict(atoms=10+(peer.index==3))):
            with self.assertRaisesRegex(ValueError, "replicas disagree"):
                self.collect()

    def test_stale_checkpoint_or_replaced_owner(self):
        before = dict(schema=m.SCHEMA, stage="before", manifest="1"*64, nodes=["a"], plan=self.plan, point=dict(blue=8))
        for nodes, blue in [(["a"], 8), (["b"], 10)]:
            with self.assertRaisesRegex(ValueError, "checkpoint"):
                m.link("open", before, self.plan, before["manifest"], nodes, dict(blue=blue))
        plan = deepcopy(self.plan)
        plan["models"][h(11)]["buyer"] = h(88)
        with self.assertRaisesRegex(ValueError, "subjects"):
            m.link("open", before, plan, before["manifest"], ["a"], dict(blue=9))

    def test_missing_model_and_duplicate_order(self):
        spec = deepcopy(self.plan)
        spec["models"].pop(h(11))
        with self.assertRaises(ValueError):
            m.subjects(spec, "before")
        for row in self.plan["models"].values():
            row.update(sell=h(9), cancel=h(10))
        with self.assertRaisesRegex(ValueError, "reused order"):
            m.subjects(self.plan, "open")


if __name__ == "__main__":
    unittest.main()
