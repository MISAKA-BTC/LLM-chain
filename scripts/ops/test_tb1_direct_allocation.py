"""Synthetic W10 wallet projections, dummy witnesses and local journal regression."""
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from test_testnet12_tb1_edge_paid_inputs import Fixture, addr, h, packet, record
from testnet12_tb1_edge_worker import direct_allocation as a

f = a.f


def purpose(daa):
    return dict(availableSompi=100_000_000, capSompi=2_000_000, matureDaa=daa)


def lane(i=0, **override):
    spec = dict(join=purpose(12), registration=purpose(14), ready=[purpose(16)])
    return a._lane(i, dict(premineTxid=h(90)), dict(feeCapSompi=4_000_000), dict(spec, **override),
                   (addr(i+1),addr(i+5),addr(i+9)), 30)


class W10Allocation(unittest.TestCase):
    def test_only_selected_owner_change_can_fund_next_request(self):
        seats = [lane(i) for i in range(4)]
        self.assertEqual([s["root"]["outpoint"]["index"] for s in seats], list(range(41,45)))
        self.assertEqual(len({r["transactionId"] for s in seats for r in s["rows"]}), 12)
        for i,s in enumerate(seats):
            rows = s["rows"]
            self.assertEqual([r["address"] for r in rows], [addr(i+5),addr(i+5),addr(i+9)])
            self.assertEqual([r["source"] for r in rows[1:]], [f.out(r["transactionId"],1) for r in rows[:-1]])
            self.assertEqual(s["registration"]["join"]["transactionId"], rows[0]["transactionId"])
            self.assertEqual(s["registration"]["registration"]["transactionId"], rows[1]["transactionId"])
            self.assertEqual(s["ready"][0]["transactionId"], rows[2]["transactionId"])

    def test_late_underfunded_shared_or_oversized_payments_rejected(self):
        for changes in (dict(ready=[]), dict(ready=[purpose(30)]), dict(join=purpose(15)),
                        dict(join=dict(purpose(12), capSompi=2_000_001)),
                        dict(ready=[dict(purpose(16), availableSompi=10**10)]),
                        dict(ready=[dict(purpose(16), availableSompi=100, capSompi=50)])):
            with self.assertRaises(ValueError):
                lane(**changes)

    def test_funding_round_competes_for_the_same_physical_block(self):
        seats = [lane(i) for i in range(4)]
        batches = a.funding_rounds(seats)
        self.assertEqual([(b['transactions'], b['childDaa']) for b in batches], [(4,2),(4,4),(4,6)])
        small = dict(purpose(12), availableSompi=20_000_000)
        with self.assertRaisesRegex(ValueError, "round 1 storageMass"):
            a.funding_rounds([lane(i, join=small) for i in range(4)])
        for field in ("feeSompi", "changeSompi"):
            with patch.dict(seats[0]["rows"][1], {field:1}), self.assertRaisesRegex(ValueError, "projected"):
                a.funding_rounds(seats)
        with patch.dict(seats[1],root=seats[0]["root"]), self.assertRaisesRegex(ValueError,"reused"):
            a.funding_rounds(seats)

    def test_budget_excludes_the_legacy_49_transfers_and_preserves_shared_ceiling(self):
        rows = [r for i in range(4) for r in lane(i)["rows"]]
        fixed = dict(cumulativeCapSompi=16_000_000, exposureSompi=1_000_000)
        other = dict.fromkeys(a.CEILINGS, 0)
        report = a._budget(a.CEILINGS, other, fixed, rows)
        remaining = report["remainingSompi"]
        self.assertEqual(remaining["splitFees"], 18_500_000)
        self.assertEqual(remaining["allocationsIncludingSplit"], 41_222_000_000-1_206_000_000)
        self.assertEqual(remaining["roles"], 800_000_000-24_000_000)
        self.assertEqual(remaining["dedicatedGenesisFees"], 5_554_025)
        for prior in (dict(splitFees=24_500_000, allocationsIncludingSplit=38_366_000_000),
                      dict(roles=remaining["roles"]+1),dict(allocationsIncludingSplit=remaining["allocationsIncludingSplit"]+1)):
            with self.assertRaises(ValueError):
                a._budget(a.CEILINGS,dict(other,**prior),fixed,rows)
        with self.assertRaises(ValueError):
            a._budget(dict(a.CEILINGS, external=1),other,fixed,rows)

    def wallet(self, *, missing_ack=False):
        # Use the ordinary quote and journal serializers. Never call the CLI.
        t = Fixture()
        q = t.quote()
        tx = packet(q)
        tid = f.transaction_hash(tx, identifier=True)
        row = dict(t.p["chain"]["requirements"][0], capSompi=2_000_000, matureDaa=200)
        row.update(a._transfer(t.utxos[0], t.p["payer"], row))
        self.assertEqual(row["transactionId"], tid)
        files = record(q,tx,tid)
        root = Path(self.enterContext(TemporaryDirectory())).resolve()/"journal"
        a.pay._mkdir(root)
        command = ["dummy", "--rpc", "127.0.0.1:32001"]
        target = dict(version=1,purpose="ordinary-wallet-send-v1",subject=files["scope.json"]["binding"],
                      genesis=q["genesis"],parameters=q["consensusParamsId"],schedule=q["consensusScheduleId"],
                      endpoint=f.jd(["service-wrpc-v1","ws://"+command[-1]]),parent=q["checkpoint"],
                      headerCommitment=h(33),nativePostState=None,importEpoch=0)
        dispatch = dict(destination=target,binding=f.quote_binding(q),attempt=1,remaining=0,
                        signedPacket=f.jd(["ordinary-wallet-send-v1",list(f.packet_bytes(tx))]))
        files.update({"destination.json":target,"dispatch.json":dispatch})
        if not missing_ack:
            files["ack.json"] = dispatch
        terms = f.terms(t.p,row,t.utxos[0])
        a.pay._mkdir(root/q["genesis"])
        folder = root/terms["journalId"]
        def fake(argv, *, cwd, key_path):
            if key_path is None:
                a.pay._save(folder/"quote.json",q)
                return dict(ok=True,unsigned=True,withinLimits=True,quote=q,out=argv[-1],
                            privateKeysRead=0,signaturesCreated=0,transactionsSubmitted=0)
            self.assertTrue((folder/"dispatch.json").is_file())
            a.pay._mkdir(folder/"native")
            for filename,data in files.items():
                a.pay._save(folder/"native"/filename,data)
            raise TimeoutError("synthetic transport interruption")
        args = (command,terms,t.p,row,t.utxos[0],t.pin)
        with self.assertRaises(TimeoutError):
            a._issue(root,command,root/"dummy",*args[1:],[(q["checkpoint"],q["virtualDaaScore"],"0")],
                     lambda:None,lambda:None,fake)
        return (folder,*args,lambda block:dict(hash=block,palwStateRoot=h(33)))

    def test_missing_reply_keeps_original_packet_without_repeating_dispatch(self):
        for missing_ack in (True,False):
            args = self.wallet(missing_ack=missing_ack)
            self.assertEqual(a._original(*args), a._original(*args))
            self.assertFalse((args[0]/"reply.json").exists())
            with self.assertRaises(ValueError):
                a._original(*args[:-1], lambda block:dict(hash=block,palwStateRoot=h(44)))

    def test_missing_native_dispatch_is_not_a_fresh_request(self):
        args = self.wallet()
        (args[0]/"native"/"dispatch.json").unlink()
        with self.assertRaises(ValueError):
            a._original(*args)


class UnsignedAllocation(unittest.TestCase):
    def setUp(self):
        self.t = t = Fixture()
        self.quote = q = t.quote()
        self.row = row = dict(t.p["chain"]["requirements"][0], capSompi=2_000_000, matureDaa=200)
        row.update(a._transfer(t.utxos[0], t.p["payer"], row))
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.home = a._directory(self.root/"node-1")
        self.cwd = a._directory(self.home/"journal")
        self.terms = f.terms(t.p, row, t.utxos[0])
        a._directory(self.cwd/q["genesis"])
        self.folder = self.cwd/self.terms["journalId"]
        self.history = self.home/f"direct-quotes-{row['label']}"
        self.marker = self.home/f"direct-dispatch-{row['label']}.json"
        self.cut = q["checkpoint"], q["virtualDaaScore"], "0"
        self.calls = []

    def invoke(self, argv, *, cwd, key_path):
        self.assertEqual(cwd, self.cwd)
        self.calls.append("sign" if key_path else "quote")
        if key_path is not None:
            self.assertTrue(self.marker.is_file())
            self.assertTrue((self.folder/"dispatch.json").is_file())
            raise TimeoutError("synthetic handoff with unknown outcome")
        self.assertFalse(self.marker.exists())
        a.pay._save(self.folder/"quote.json", self.quote)
        return dict(ok=True, unsigned=True, withinLimits=True, quote=self.quote, out=argv[-1],
                    privateKeysRead=0, signaturesCreated=0, transactionsSubmitted=0)

    def issue(self, *, cut=None, pin=None, check=lambda:None):
        a._issue(self.cwd, ["dummy"], self.home/"dummy", self.terms, self.t.p, self.row, self.t.utxos[0],
                 pin or self.t.pin, [cut or self.cut], lambda:None, check, self.invoke)

    def moved(self):
        with self.assertRaises(a.Pending):
            self.issue(cut=(h(99), self.cut[1], "0"))
        self.assertEqual(self.calls, ["quote"])
        self.assertFalse(self.folder.exists())
        self.assertFalse(self.marker.exists())
        return self.history/"0"/self.terms["journalId"]

    def test_moving_parent_preserves_original_and_only_one_handoff(self):
        old = self.moved()
        original = {file.name:file.read_bytes() for file in old.iterdir()}
        self.assertEqual(set(original), {"review.json", "quote.json", "quote-reply.json"})
        self.quote = dict(self.quote, checkpoint=h(102), virtualDaaScore=157)
        with self.assertRaises(TimeoutError):
            self.issue(cut=(h(102), 157, "1"))
        self.assertEqual(original, {file.name:file.read_bytes() for file in old.iterdir()})
        self.assertEqual(a.pay._read(self.folder/"quote.json"), self.quote)
        with self.assertRaises(ValueError):
            self.issue()
        self.assertEqual(self.calls, ["quote","quote","sign"])

    def test_advance_requotes_on_one_changed_peer_epoch_before_signing(self):
        t = self.t
        cfg = dict(workerBinary="dummy", sourceCommit=t.p["identity"]["sourceCommit"])
        node = dict(ports=dict(borsh=32001), argv=["--rpclisten-borsh=127.0.0.1:32001"])
        prepared = dict(launch=cfg, topology=dict(node=[node]*8, profile=["devnet-1"]))
        a.pay._save(self.root/"direct-predecessor-launch.json", prepared)
        allocation = dict(launchSha256=f.pin(prepared), identity=t.p["identity"],
                          lanes=[dict(seat=0, payer=t.p["payer"], root=t.utxos[0], rows=[dict(self.row,source=t.utxos[0]["outpoint"])])])
        cuts = [self.cut]*8
        changed = cuts[:-1]+[(*self.cut[:2],"1")]
        self.enterContext(patch.object(a, "plan", return_value=allocation))
        self.enterContext(patch.object(a, "common_tip", return_value=(t.p["peers"],self.cut[0])))
        self.enterContext(patch.object(a, "sponsor_public", return_value=bytes([1])*2592))
        self.enterContext(patch.object(a.launch, "executable", return_value="dummy"))
        self.enterContext(patch.object(a, "_alive", side_effect=[cuts,cuts,changed,changed,changed,changed]))
        free = self.enterContext(patch.object(a, "_free"))
        def step():
            return a.advance(self.root, t.p["identity"], approved_sha256=f.pin(allocation),
                             rpc=None, guard=lambda:None, invoke=self.invoke)
        with self.assertRaises(a.Pending):
            step()
        self.assertEqual(self.calls, ["quote"])
        self.assertEqual(a.pay._read(self.history/"0"/"moved.json")["after"], list(changed[-1]))
        with self.assertRaises(TimeoutError):
            step()
        self.assertEqual(self.calls, ["quote","quote","sign"])
        self.assertEqual([c.args[1] for c in free.call_args_list], [cuts,cuts,changed,changed])

    def test_no_changed_approval_input_budget_or_deadline(self):
        self.moved()
        with self.assertRaises(ValueError):
            self.issue(pin="b"*64)
        with self.assertRaises(ValueError):
            self.issue(cut=(self.cut[0], self.row["matureDaa"], "1"))
        with patch.dict(self.row, capSompi=1_000_000):
            with self.assertRaises(ValueError):
                self.issue()
        with patch.dict(self.t.utxos[0], outpoint=f.out(h(15),0)):
            with self.assertRaises(ValueError):
                self.issue()
        self.assertEqual(self.calls, ["quote"])

    def test_moving_utxo_read_still_rejects_locked_or_malformed_coins(self):
        coin = self.t.utxos[0]
        entry = coin["utxoEntry"]
        token = a.pay.gate._token(coin["outpoint"])
        output = dict(outpoint=token, present=True, isCoinbase=False, amount=entry["amount"],
                      blockDaaScore=entry["blockDaaScore"], scriptVersion=0, scriptHex=entry["scriptPublicKey"][4:])
        facts = dict(available=True, chainPoint=h(102), daaScore=157, lockedBondOutpoints=[])
        replies = dict(getPalwAcceptanceReads=dict(available=True, sink=h(102), virtualDaa=157, outpoints=[output]),
                       getStakeBond=dict(available=False), getPalwProducerFacts=facts,
                       getMempoolEntries=dict(mempoolEntries=[]))
        peer = a.SimpleNamespace(call=lambda method, args:replies[method])
        with self.assertRaises(a.Pending):
            a._free([peer], [self.cut], [coin])
        with patch.dict(facts, lockedBondOutpoints=[token]):
            with self.assertRaises(ValueError):
                a._free([peer], [self.cut], [coin])
        with patch.dict(output, amount=entry["amount"]-1):
            with self.assertRaises(ValueError):
                a._free([peer], [self.cut], [coin])

    def test_corrupt_history_or_partial_retirement_cannot_retry(self):
        old = self.moved()
        with (old/"quote.json").open("ab") as stream:
            stream.write(b" ")
        with self.assertRaises(ValueError):
            self.issue()
        (self.history/"0"/"moved.json").unlink()
        with self.assertRaises(ValueError):
            self.issue()
        self.assertEqual(self.calls, ["quote"])

    def test_native_intent_during_review_cannot_be_retired(self):
        def conflict():
            a.pay._mkdir(self.folder/"native")
            a.pay._save(self.folder/"native"/"wallet-send.intent.json", {})
            raise a._QuoteMoved(self.cut, (*self.cut[:2], "1"))
        with self.assertRaises(ValueError):
            self.issue(check=conflict)
        with self.assertRaises(ValueError):
            self.issue()
        self.assertTrue((self.folder/"native"/"wallet-send.intent.json").is_file())
        self.assertEqual(self.calls, ["quote"])

    def test_dispatch_marker_or_ambiguous_pending_is_not_a_retry(self):
        def ambiguous():
            raise a.Pending("no verified cut change")
        with self.assertRaises(a.Pending):
            self.issue(check=ambiguous)
        self.assertTrue(self.folder.exists())
        with self.assertRaises(ValueError):
            self.issue()
        self.assertEqual(self.calls, ["quote"])

    def test_external_dispatch_marker_blocks_requote_even_without_wallet_folder(self):
        self.moved()
        a.pay._save(self.marker, {})
        with self.assertRaises(ValueError):
            self.issue()
        self.assertEqual(self.calls, ["quote"])
