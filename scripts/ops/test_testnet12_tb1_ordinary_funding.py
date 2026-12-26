"""In-memory readers and synthetic ordinary coins. No signing or network."""
from itertools import permutations, product
from unittest import TestCase
from unittest.mock import patch

from test_testnet12_tb1_selected_funding import FeePeer, PROFILE
import testnet12_tb1_ordinary_funding as offer


class OrdinaryInputs(TestCase):
    def setUp(self):
        reference, self.protected = offer.resources._reference()
        self.payer = "ab"*64
        self.cap = reference["ordinaryKeyEstimateSompi"]
        self.requests = [dict(seat=s["seat"], bond=s["bond"], payer=self.payer,
                              feeCapSompi=self.cap, inputLimitsSompi=[self.cap+20])
                         for s in reference["seats"]]
        self.points = [dict(transactionId="ac"*64, index=i) for i in range(4)]
        self.peers = [FeePeer(i, self.payer, []) for i in range(4)]
        self.pins = [dict(peer.pin) for peer in self.peers]
        self.opening = offer.funding.opening_inputs()
        for key, (payer, amount, daa) in self.opening.items():
            self.coin(key, payer, amount, daa)
        for i, item in enumerate(self.points):
            self.coin(offer.point(item), self.payer, self.cap+i+1)
        _, cp, parents = offer.funding._pin(self.peers[0], PROFILE)
        self.args = dict(point_at_review=cp, virtual_parents=parents, requests=self.requests,
                         pools={self.payer:self.points}, excluded=[])

    def coin(self, key, payer, amount, daa=123):
        for peer in self.peers:
            peer.coins[key] = dict(amount=amount, blockDaaScore=daa, isCoinbase=False,
                                   scriptPublicKey="000076c440"+payer+"88a6")

    def propose(self, **opts):
        def index(peer, address, script):
            return {k:v for k,v in peer.coins.items() if v["scriptPublicKey"] == script}, peer.pending
        with patch.object(offer.funding, "index", side_effect=index):
            return offer.propose(self.peers, self.pins, PROFILE, **(self.args | opts))

    def test_shared_payer_matches_tightest_limit_first_reordering_does_not_matter(self):
        self.requests[-1]["inputLimitsSompi"] = [self.cap+1]
        seat = self.requests[-1]["seat"]
        report = self.propose()
        self.assertTrue(report["complete"] and report["openingInputsVerified"])
        self.assertFalse(any(report[k] for k in ("signingAuthorized", "paymentAuthorized", "inputsReserved",
                                                 "journalReservationsVerified", "nativeAdmissionConfirmed", "submitted")))
        seats = report["worksheet"]["seats"]
        self.assertEqual(next(s["authorizedSources"] for s in seats if s["seat"] == seat), [self.points[0]])
        self.assertEqual(len({offer.point(s["authorizedSources"][0]) for s in seats}), 4)
        self.requests.reverse()
        self.points.reverse()
        self.assertEqual(report["worksheet"], self.propose()["worksheet"])

    def test_protected_and_external_holds_cannot_cover_missing_slots(self):
        for key in self.protected:
            txid, index = key.split(":")
            self.points.append(dict(transactionId=txid, index=int(index)))
        report = self.propose(excluded=[self.points[0]])
        self.assertEqual(report["protectedExcluded"], len(self.protected)+1)
        self.assertEqual(report["matched"], 3)
        self.assertFalse(report["complete"])
        self.assertIsNone(report["worksheet"])

    def test_positive_change_at_cap_and_whole_coin_limit_and_multiple_slots(self):
        self.requests[0]["inputLimitsSompi"].append(self.cap+20)
        self.assertEqual(self.propose()["matched"], 4)
        self.points.append(dict(transactionId="ac"*64, index=4))
        for delta, matches in [(0, 4), (21, 4), (20, 5)]:
            self.coin(offer.point(self.points[-1]), self.payer, self.cap+delta)
            self.assertEqual(self.propose()["matched"], matches)

    def test_bad_request(self):
        for mod in (dict(seat=False), self.requests[1], dict(feeCapSompi=self.cap-1),
                    dict(inputLimitsSompi=[]), dict(inputLimitsSompi=[self.cap]),
                    dict(inputLimitsSompi=[2**63, 2**63]), dict(unknown=None)):
            with patch.dict(self.requests[0], mod), self.assertRaises(ValueError):
                self.propose()
        with self.assertRaises(ValueError):
            self.propose(excluded=[dict(transactionId="ac"*64,index=False)])
        with self.assertRaises(ValueError):
            self.propose(pools={self.payer:self.points*2})

    def test_payers_never_borrow_or_offer_same_coin_twice(self):
        other = "ad"*64
        self.requests[0]["payer"] = other
        pools = {self.payer:self.points[1:], other:[]}
        self.assertEqual(self.propose(pools=pools)["matched"], 3)
        for item in self.points[:2]:
            with self.assertRaises(ValueError):
                self.propose(pools=pools | {other:[item]})
        self.coin(offer.point(self.points[0]), other, self.cap+3)
        self.assertTrue(self.propose(pools=pools | {other:self.points[:1]})["complete"])

    def test_four_way_exact_reads(self):
        key = offer.point(self.points[0])
        peer = self.peers[3]
        for change in (dict(locked=[key]), dict(pending={key}), dict(stake=True), dict(lock_daa=34241)):
            with patch.dict(peer.__dict__, change), self.assertRaises(ValueError):
                self.propose()
        for change in (dict(isCoinbase=True,blockDaaScore=34240), dict(amount=self.cap+2)):
            with patch.dict(peer.coins[key], change), self.assertRaises(ValueError):
                self.propose()
        key, (payer, amount, daa) = next(iter(self.opening.items()))
        self.coin(key, payer, amount+1, daa)
        with self.assertRaisesRegex(ValueError, "initial funding"):
            self.propose()

    def test_pins_and_reorg_rejected(self):
        with self.assertRaises(ValueError):
            self.propose(virtual_parents=[])
        with self.assertRaises(ValueError):
            self.propose(point_at_review=self.args["point_at_review"] | dict(virtualDaa=34241))
        with patch.dict(self.pins[0], self.pins[1]), self.assertRaises(ValueError):
            self.propose()
        peer = self.peers[-1]
        original = peer.call
        def change(method, args=None):
            if method == "getStakeBond":
                peer.pin["importEpoch"] += 1
            return original(method, args)
        with patch.object(peer, "call", side_effect=change), self.assertRaises(ValueError):
            self.propose()

    def test_mutable_caller_does_not_change_review(self):
        peer = self.peers[2]
        self.pins[2] = peer.pin
        original = peer.call
        def change(method, args=None):
            if method == "getStakeBond":
                peer.pin["importEpoch"] += 1
            return original(method, args)
        with patch.object(peer, "call", side_effect=change), self.assertRaises(ValueError):
            self.propose()
        report = self.propose()
        self.requests[0]["inputLimitsSompi"].clear()
        self.assertTrue(report["assignments"][0]["inputLimitsSompi"])
        self.assertEqual(report["requestSha256"], offer.funding.digest(dict(
            requests=[r | dict(inputLimitsSompi=[self.cap+20]) for r in self.requests],
            pools={self.payer:self.points}, excluded=[])))

    def test_interval_matching_against_brute_force(self):
        for windows in product(((1, 2), (1, 4), (2, 4), (3, 4)), repeat=3):
            slots = {"p":[(*w, i, 0) for i, w in enumerate(windows)]}
            for amounts in product(range(1, 5), repeat=3):
                best = max(sum(low < v <= high for (low, high), v in zip(windows, perm))
                           for perm in permutations(amounts))
                coins = {"p":[(v, i) for i, v in enumerate(amounts)]}
                self.assertEqual(len(offer._assign(slots, coins)), best)

    def test_reservation_changes_without_new_block(self):
        for key in (offer.point(self.points[0]),next(iter(self.opening))):
            peer=self.peers[2]
            original=peer.call
            calls=0
            def change(method,args=None):
                nonlocal calls
                answer=original(method,args)
                if method=='getPalwProducerFacts':
                    calls+=1
                    if calls==2:
                        answer=dict(answer,lockedBondOutpoints=[key])
                return answer
            with self.subTest(key=key),patch.object(peer,'call',side_effect=change),self.assertRaisesRegex(ValueError,'changed fee lock'):
                self.propose()
            self.assertEqual(calls,2)
