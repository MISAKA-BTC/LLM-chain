"""Native v6 market rows and payout queue. RPC transport, headers and UTXOs are fixtures."""
from contextlib import redirect_stdout
from copy import deepcopy
from hashlib import sha256
import io
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from test_auction_round import h
from test_auction_mdc import POLICY
import auction_four as collector
import auction_mdc as mdc
import auction_payments as payments
from auction_round import verify_pair


class SwitchSettlement(unittest.TestCase):
    def setUp(self):
        self.views, self.markets, self.images, self.blocks = {}, {}, [], {}
        rows = json.loads(Path(__file__).with_name("auction_switch_native.json").read_text())
        self.chain = [h(i) for i in range(215, 221)]
        self.tip = (("startup", None, None, 0), h(220), h(1), "1"*64)
        for image in rows:
            daa = image["daa"]
            block, pin = image["block"], h(201+daa)
            self.assertEqual(block, h(200+daa))
            header = dict(selected=block, committedBy=pin, root=image["root"], explicitHeader=True,
                          paramsId=self.tip[3], daa=daa)
            view = self.views[pin] = dict(header, auction=image["auction"])
            market = self.markets[pin] = dict(header, auction=image["market"])
            # Identity and RPC wrapper fields are synthetic. The controlled
            # balanced auction has no net trade against the seed pool.
            positions = {owner: dict(parent=block, root=image["root"], model=h(10), quantityProfile="MOE3",
                         decimals=8, balanceAtoms=balance, nextNonce=nonce, allowanceAtoms="0",
                         virtualSompi="950000", realSompi="0", seedFloorSompi="0", inventoryAtoms="100",
                         holderAtoms="100", retiredAtoms="0", issuedAtoms="200")
                         for owner, balance, nonce in image["wallets"]}
            peers = [deepcopy(dict(peer=str(i), genesis=h(1), order=view, position=positions, market=market))
                     for i in range(4)]
            self.images.append(collector.compare(peers))
            self.blocks[block] = dict(header=dict(daaScore=daa), verboseData=dict(selectedParentHash=h(199+daa)))
        self.a, self.b = self.images[:2]
        self.points = {}
        self.accepted = []
        for i in range(217, 220):
            txid = h(i+100)
            outs = []
            for row in self.views[h(i)]["auction"]["payouts"]:
                if row["scheduled"]:
                    key = f"{txid}:{len(outs)}"
                    script = "000076c440"+row["owner"]+"88a6"
                    self.points[key] = dict(isCoinbase=True, amount=row["sompi"], blockDaaScore=i-199, scriptPublicKey=script)
                    outs.append(dict(scriptPublicKey=script, value=row["sompi"]))
            self.blocks[h(i)]["transactions"] = [dict(verboseData=dict(transactionId=txid), outputs=outs)]
            self.accepted.append(dict(acceptingBlockHash=h(i+1), acceptedTransactionIds=[txid]))
        self.blocks[h(220)] = dict(header=dict(daaScore=20), verboseData=dict(selectedParentHash=h(219)))

    def read(self, mode):
        def rpc_path(conn, base, limit, **opts):
            return dict(addedChainBlockHashes=self.chain[self.chain.index(base)+1:], acceptedTransactionIds=self.accepted)

        def query(cmd, timeout):
            self.assertEqual(cmd[-2], "--commitment-block")
            if "--model" in cmd:
                self.assertEqual(cmd[cmd.index("--model")+1], h(10))
                self.assertNotIn("--round", cmd)
                return json.dumps(self.markets[cmd[-1]])
            self.assertIn("--round", cmd)
            return json.dumps(self.views[cmd[-1]])

        class Peer:
            def __init__(self, host, port):
                self.identity = str(port-2000)

            def call(self, method):
                return {"p2pId": self.identity}

            def close(self):
                pass

        module = payments if mode == "payments" else mdc
        with TemporaryDirectory() as folder:
            profile = Path(folder)/"profile.json"
            profile.write_text(json.dumps({"version":6, "market":{"max_orders":8, "max_tick":150,
                               "listing":dict(reference=100, low=95,
                               high=105, max_matches=4), "mdc":POLICY}}))
            args = ["auction_four.py", "--cli", __file__, "--genesis", h(1), "--params", self.tip[3],
                    "--order", h(51), "--order", h(52), "--paid-devnet-profile", "a", "b", "c",
                    "--gc2-isolated-profile", "d", "e", "--minimal-gc2-activation", str(profile),
                    sha256(profile.read_bytes()).hexdigest(), "--verify-"+mode]
            for name, image in (("last", self.a), ("switch", self.b)):
                path = Path(folder)/name
                path.write_text(json.dumps(image))
                args.append(str(path))
            for i in range(4):
                args.extend(["--peer", str(1000+i), str(2000+i)])
            with patch.object(sys, "argv", args), patch.object(collector, "WsRpc", Peer), \
                 patch.object(collector, "read_generation", return_value=self.tip), \
                 patch.object(module, "read_generation", return_value=self.tip), \
                 patch.object(module, "chain_read", side_effect=rpc_path), \
                 patch.object(module, "block_read", side_effect=lambda _, key, **kwargs: self.blocks[key]), \
                 patch.object(collector.subprocess, "check_output", side_effect=query), \
                 patch.object(payments, "rfc12_state_value", return_value=dict(
                     virtualSelectedParent=self.tip[1], pointStates=self.points)), redirect_stdout(io.StringIO()) as out:
                collector.main()
                report = json.loads(out.getvalue())
                self.assertEqual(report["stage"], mode)
                self.assertEqual(len(report["observations"]), 4)
                return report["observations"][0]

    def test_native_switch_pays_once_and_releases_first_slice(self):
        clearing = verify_pair(self.a, self.b)
        self.assertEqual((clearing["period"], clearing["refundSompi"], clearing["burnSompi"]), (39, 100, 975))
        self.assertEqual(clearing["sellerProceedsSompi"], {h(22):9025})
        paid = self.read("payments")["settlement"]
        credit = self.read("credit")["credit"]
        self.assertEqual(clearing["receipt"], paid["receipt"])
        self.assertEqual(paid["receipt"], credit["receipt"])
        self.assertEqual(paid["utxos"], self.points)
        self.assertEqual(len(self.points), 2)
        self.assertEqual(credit["admitted"], h(218))
        self.assertEqual(credit["generation"], 302)
        self.assertEqual(credit["observations"][-1]["generated"], 780)
        self.assertEqual(credit["observations"][-1]["extra"], 1)

    def audit_stage(self, image):
        from auction_stage import check_stage
        order = image["order"]
        check_stage(h(10), list(order["auction"]["orders"]), order, image["market"], image["position"])

    def test_open_owners_include_omitted_orders_without_double_reservation(self):
        image = self.a["observations"][0]
        snap = image["order"]["auction"]
        self.audit_stage(image)
        key, buyer = next((k, r) for k, r in snap["orders"].items() if r["buy"])
        second = dict(buyer, tick=100)
        snap["orders"][h(77)] = second
        snap["openOrders"] = 3
        with self.assertRaisesRegex(ValueError, "reservation mismatch"):
            self.audit_stage(image)
        buyer["ownerReservedSompi"] = "20100"
        with self.assertRaisesRegex(ValueError, "different totals"):
            self.audit_stage(image)
        second["ownerReservedSompi"] = "20100"
        self.audit_stage(image)
        # Omit a buy of this owner. Cash may include omitted orders on
        # other markets but must cover the visible orders in this market.
        del snap["orders"][key]
        self.audit_stage(image)
        second["ownerReservedSompi"] = "9999"
        with self.assertRaisesRegex(ValueError, "reservation mismatch"):
            self.audit_stage(image)
        second["ownerReservedSompi"] = "20100"
        snap["openOrders"] = 2
        with self.assertRaisesRegex(ValueError, "reservation mismatch"):
            self.audit_stage(image)

    def test_open_quote_and_fee_bounds(self):
        image = self.a["observations"][0]
        snap = image["order"]["auction"]
        buyer = next(row for row in snap["orders"].values() if row["buy"])
        seller = next(row for row in snap["orders"].values() if not row["buy"])
        indication = image["market"]["auction"]["indication"]
        for row, field, wrong in [(seller, "tick", 94), (seller, "ownerReservedModelAtoms", "1"),
                                  (buyer, "maxFeeSompi", 504), (buyer, "registered", True),
                                  (buyer, "owner", seller["owner"]), (indication, "priceSompi", 9400)]:
            old = row[field]
            row[field] = wrong
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.audit_stage(image)
            row[field] = old
        buyer["maxFeeSompi"] = 505
        self.audit_stage(image)

    def test_indication_recalculated_even_on_unanimous_peers(self):
        for image in self.a["observations"]:
            # An in-band and correctly denominated quote at the wrong tick.
            image["market"]["auction"]["indication"].update(tick=101, priceSompi=9595)
        with self.assertRaisesRegex(ValueError, "aggregate indication"):
            verify_pair(self.a, self.b)

    def test_closed_rows_without_opening_capture(self):
        image = self.b["observations"][0]
        orders = image["order"]["auction"]["orders"]
        buyer = next(row for row in orders.values() if row["buy"])
        seller = next(row for row in orders.values() if not row["buy"])
        self.audit_stage(image)
        for row, field, wrong in [(buyer, "releasedSompi", 101), (buyer, "releasedAtoms", "1"),
                                  (seller, "releasedSompi", 1), (seller, "releasedAtoms", "0"),
                                  (buyer["clearing"], "receipt", h(80)), (seller["clearing"], "burnSompi", 974)]:
            old = row[field]
            row[field] = wrong
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.audit_stage(image)
            row[field] = old
        # No volume implies no price. All assets must be returned.
        for row in orders.values():
            row.update(filledLots=0, releasedSompi=10100 if row["buy"] else 0,
                       releasedAtoms="0" if row["buy"] else "2")
            row["clearing"].update(priceSompi=0, crossedLots=0, burnSompi=0)
        self.audit_stage(image)
        for row in orders.values():
            row["clearing"]["priceSompi"] = 9500
        with self.assertRaisesRegex(ValueError, "volume"):
            self.audit_stage(image)

    def test_never_mix_periods_or_replay_a_duplicate_credit(self):
        view = self.views[h(220)]["auction"]
        view["period"] = 101
        with self.assertRaisesRegex(ValueError, "clock"):
            self.read("credit")
        view["period"] = None
        view["mdcTrial"]["generated"] = "1560"
        with self.assertRaisesRegex(ValueError, "credit"):
            self.read("credit")

    def test_recheck_pinned_market_and_order_rows(self):
        for mode in ("credit", "payments"):
            for table in (self.views, self.markets):
                old = table[h(216)]["root"]
                table[h(216)]["root"] = h(666)
                with self.assertRaisesRegex(ValueError, "retained switch"):
                    self.read(mode)
                table[h(216)]["root"] = old

    def test_payment_rejects_detached_switch_or_duplicate(self):
        self.blocks[h(217)]["transactions"][0]["outputs"] *= 2
        with self.assertRaisesRegex(ValueError, "duplicate coinbase"):
            self.read("payments")
        self.chain.remove(h(216))
        with self.assertRaisesRegex(ValueError, "selected chain"):
            self.read("payments")

    def test_mixed_legacy_stage_or_peer_set_is_rejected(self):
        self.b["stage"] = "closed"
        with self.assertRaises(ValueError):
            verify_pair(self.a, self.b)
        self.b["stage"] = "continuous"
        self.b["observations"][0]["peer"] = "foreign"
        with self.assertRaises(ValueError):
            verify_pair(self.a, self.b)

    def test_earlier_round_uses_model_epoch_and_exact_transition(self):
        # Synthetic first round, independently of the native round 40 images.
        import auction_round as oracle
        from auction_stage import BASE, SPAN
        before, after = (deepcopy(x["observations"][0]) for x in (self.a, self.b))
        old = before["market"]["auction"]
        old.update(round=0, roundNumber=1, settledRounds=0, elapsedMs=SPAN-1, signedPeriod=str(BASE),
                   closeMs=old["openedMs"]+SPAN, cutoffElapsedMs=750_000)
        new = dict(old, round=1, roundNumber=2, settledRounds=1, elapsedMs=SPAN, signedPeriod=str(BASE+1),
                   phase="open", clockAllowsOrders=True, clockAllowsCancel=True, indication=dict(tick=None, lots=0),
                   closeMs=old["openedMs"]+2*SPAN, cutoffElapsedMs=None)
        after["market"]["auction"] = new
        for image, clock in ((before, old), (after, new)):
            image["order"]["auction"]["elapsedMs"] = clock["openedMs"] + clock["elapsedMs"]
        snap = before["order"]["auction"]
        for row in snap["orders"].values():
            row["period"] = BASE
        encoded = (bytes.fromhex(old["model"] + old["listingBlock"]) + oracle.le(old["openedMs"])
                   + oracle.le(old["openedMs"] + SPAN) + bytes([1, 0, 0]))
        root = oracle.book_commitment(snap, oracle.check_snapshot(before, "open", listing=True),
                                      next_clock=encoded, listing_period=0)
        receipt = oracle.digest(b"receipt", bytes.fromhex(after["order"]["selected"]+old["model"])
                                + bytes(8) + bytes.fromhex(root))
        for row in after["order"]["auction"]["orders"].values():
            row["clearing"].update(period=0, inputRoot=root, receipt=receipt)

        def capture(image):
            return collector.compare([dict(image, peer=str(i)) for i in range(4)])
        self.assertEqual(verify_pair(capture(before), capture(after))["period"], 0)
        after["market"]["auction"]["elapsedMs"] += 1
        after["order"]["auction"]["elapsedMs"] += 1
        with self.assertRaisesRegex(ValueError, "wrong book"):
            verify_pair(capture(before), capture(after))

    def test_version_six_never_uses_legacy_mdc_policy(self):
        with TemporaryDirectory() as folder:
            path = Path(folder)/"profile"
            valid = dict(reference=100, low=95, high=105, max_matches=4)
            for version, listing in [(6, valid), (6, {}), (6, dict(valid, max_matches=9)), (5, None), (6, None)]:
                path.write_text(json.dumps(dict(version=version, market=dict(mdc=POLICY, listing=listing,
                                                                            max_orders=8, max_tick=150))))
                for new in (False, True):
                    pin = path, sha256(path.read_bytes()).hexdigest()
                    if (new and version == 6 and listing == valid) or (not new and version == 5):
                        self.assertEqual(mdc.trial(pin, listing=new), POLICY)
                    else:
                        with self.assertRaises(ValueError):
                            mdc.trial(pin, listing=new)

    def test_reappearing_payout_after_a_clean_block(self):
        queue = self.views[h(217)]["auction"]["payouts"]
        self.views[h(219)]["auction"]["payouts"] = queue
        with self.assertRaisesRegex(ValueError, "reappeared"):
            self.read("payments")
        self.views[h(219)]["auction"]["payouts"] = []
        self.blocks[h(219)]["transactions"][0]["outputs"] = self.blocks[h(217)]["transactions"][0]["outputs"]
        with self.assertRaisesRegex(ValueError, "duplicate coinbase"):
            self.read("payments")

    def test_switch_cli_writes_reusable_pair(self):
        with TemporaryDirectory() as folder:
            opening = Path(folder)/"last.json"
            opening.write_text(json.dumps(self.a))
            args = ["auction_four.py", "--cli", __file__, "--genesis", h(1), "--params", self.tip[3],
                    "--order", h(51), "--order", h(52), "--paid-devnet-profile", "a", "b", "c",
                    "--gc2-isolated-profile", "d", "e", "--minimal-gc2-activation", "f", "g",
                    "--stage-model", h(10)]
            for i in range(4):
                args.extend(["--peer", str(1000+i), str(2000+i)])

            def collect(options, pair):
                self.assertEqual(options.opening, self.a)
                return self.b["observations"][pair[0]-1000]
            for flag in ("--verify-listing", "--verify-switch"):
                with patch.object(sys, "argv", args+[flag, str(opening)]), redirect_stdout(io.StringIO()) as out, \
                     patch.object(collector, "collect", side_effect=collect):
                    collector.main()
                    close = json.loads(out.getvalue())
                    self.assertEqual(close["stage"], "continuous")
                    self.assertEqual(verify_pair(self.a, close), close["verified"])
