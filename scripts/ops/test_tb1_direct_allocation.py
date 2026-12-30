"""Synthetic W10 wallet projections, dummy witnesses and local journal regression."""
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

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
