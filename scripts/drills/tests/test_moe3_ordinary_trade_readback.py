import copy
import hashlib
import json
from pathlib import Path
import struct
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import moe3_ordinary_trade_readback as drill


def h(tag):
    return hashlib.sha512(str(tag).encode()).hexdigest()


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def fixture():
    model, owner = h("model"), h("owner")
    ledger = dict(genesis=h("genesis"), params=h("params")[:64], schedule=h("schedule")[:64])
    points = [dict(ledger, block=h(i), parent=h(i-1), blue=40+i, daa=20+i//2,
                   palwCommitment=h(i+30), parentStateRoot=h(i+30), utxoCommitment=h(i+50)) for i in range(7)]
    def fleet(pt):
        return dict(checkpoint=pt, nodes=[dict(ledger, peer=f"peer-{n}", sink=pt["block"]) for n in range(4)])
    # A seeded market with an existing holder exercises nonzero initial reserves.
    opening = dict(realCash=200, virtualCash=800, inventory=10000, holders=26, issued=10026, retired=0, seedFloor=9)
    model_view = dict(kind="palwMoe3Market", model=model, creator="genesis", selectedBlock=points[0]["block"],
                      authorized=True, tradingAuthorized=True, stopped=False, market=opening)
    buy_gross, buy_net = 100, 95
    atoms = 10000*buy_net//(1000+buy_net)
    sell_gross = (1000+buy_net)*atoms//10000
    sell_net = sell_gross - sell_gross*50//1000
    real = opening["realCash"]+buy_net-sell_gross
    rows = dict(baseline=dict(fourPeersAgreed=True, market=model_view, checkpoint=fleet(points[0])))
    position = dict(model=model, quantityProfile="MOE3", decimals=8, seedFloorSompi=9, issuedAtoms=10026,
                    retiredAtoms=0, virtualSompi=800)
    for side,point,gross,net in [("buy",1,buy_gross,buy_net),("sell",3,sell_gross,sell_net)]:
        buying = side == "buy"
        details = (f"Buy {{ gross: {gross}, min_atoms: {atoms}, sink_index: 0 }}" if buying
                   else f"Sell {{ atoms: {atoms}, min_net: {net} }}")
        desc = f"MOE3 {details}, model {model}, owner {owner}, bond None, deadline 40, quote {atoms} atoms, gross {gross} sompi, net {net}, burn {gross-net}, creator 0"
        sent = dict(move=desc, txid=h(side), fee_sompi=3, ok=True, submitted=True)
        pos = dict(position, parent=points[point+1]["block"], root=points[point+2]["parentStateRoot"],
                   balanceAtoms=5+(atoms if buying else 0), holderAtoms=26+(atoms if buying else 0),
                   inventoryAtoms=10000-(atoms if buying else 0), realSompi=200+buy_net if buying else real)
        rows[side+"Preview"] = dict(checkpoint=points[point-1], preview=dict(move=desc, dry_run=True, fee_sompi=3))
        rows[side+"Sent"] = sent
        rows[side+"Selected"] = dict(transaction=sent, verifiedPeers=4, position=pos,
                                     checkpoint=points[point], witness=points[point+1])
    rows["sellIncluded"] = dict(checkpoint=points[3], transaction=rows["sellSent"], verifiedPeers=4)
    move_index = 2
    key = hashlib.blake2b(bytes.fromhex(model+h("sell")) + struct.pack("<QI",points[4]["daa"],move_index) + b"moe3-sell",
                          key=b"misaka-palw/state-v2/model-payout/v1")
    key = "ff"+key.hexdigest()[2:]
    outpoint = dict(transactionId=h("payout"), index=1)
    rows["payoutSelected"] = dict(verifiedPeers=4, receipt=points[3], checkpoint=points[5], amountSompi=sell_net,
                                  queueKey=key, outpoint=outpoint)
    rows["payoutConsumed"] = dict(verifiedPeers=4, paidBlock=points[5]["block"], checkpoint=points[6],
                                  amountSompi=sell_net, queueKey=key, remainingPoolSompi=real)
    rows["closingPin"] = dict(pin=fleet(points[6]), payoutOutpoint=outpoint)
    rows = {name:copy.deepcopy(value) for name,value in rows.items()}
    return dict(profile=drill.PROFILE, ledger=ledger, model=model, owner=owner, sellMoveIndex=move_index), rows


class OrdinaryReadbackTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def materialize(self, spec, rows):
        files = {}
        for name in [*sorted(rows.keys()-{"closingPin"}), "closingPin"]:
            if name=="closingPin":
                rows[name]["evidenceSha256"] = {files[k]["name"]:files[k]["sha256"] for k in ("payoutSelected","payoutConsumed")}
            path = self.root/(name+".json")
            path.write_text(json.dumps(rows[name]))
            files[name] = dict(name=path.name, sha256=digest(path))
        manifest = self.root/"manifest.json"
        manifest.write_text(json.dumps(dict(spec, files=files)))
        return manifest, digest(manifest), self.root

    def test_normal_control(self):
        result = drill.reconcile(*self.materialize(*fixture()))
        self.assertEqual(result["inferredTradeBurnSumSompi"],9)
        self.assertEqual(result["cumulativeLedgerTradeBurn"], "NOT_OBSERVED")

        self.assertEqual(result["ordinaryControl"], dict(tradeCashDeltaSompi=-10, creatorPaidToTraderSompi=0,
                         carrierFeesSompi=6, pairedCashDeltaSompi=-16, outcome="LOSS"))
        self.assertEqual(result["publicProfitBound"], "NOT_ESTABLISHED")

    def test_creator_receipts_and_strict_boundary(self):
        for paid, expected, outcome in [((1, 0), -1, "LOSS"), ((1, 1), 0, "BREAK_EVEN"), ((2, 1), 1, "GAIN")]:
            with self.subTest(paid=paid):
                flow = drill.paired_cash_flow(100, 100, 1, 1, creator_entitlements=(2, 1), creator_paid_to_trader=paid)
                self.assertEqual((flow["pairedCashDeltaSompi"], flow["outcome"]), (expected, outcome))

    def test_creator_entitlement_is_not_a_receipt(self):
        opts = dict(creator_entitlements=(3, 0), creator_paid_to_trader=(0, 0))
        flow = drill.paired_cash_flow(100, 100, 1, 1, **opts)
        self.assertEqual(flow["pairedCashDeltaSompi"], -2)
        for paid in [(0, 1), (4, 0), (True, 0), (-1, 0), (1,)]:
            with self.subTest(paid=paid), self.assertRaises(ValueError):
                drill.paired_cash_flow(100, 100, 1, 1, **dict(opts, creator_paid_to_trader=paid))

    def test_manifest_and_evidence_digest(self):
        manifest, pin, root = self.materialize(*fixture())
        with self.assertRaisesRegex(ValueError,"digest mismatch"):
            drill.reconcile(manifest, "0"*64, root)
        (root/"buySent.json").write_text("{}")
        with self.assertRaisesRegex(ValueError,"digest mismatch"):
            drill.reconcile(manifest, pin, root)

    def test_repinned_inconsistent_evidence(self):
        cases = [
            ("baseline", ("market","creator"), "registered"),
            ("buySelected", ("transaction","submitted"), False),
            ("sellSent", ("txid",), h("another-tx")),
            ("sellSelected", ("position","realSompi"), 999),
            ("sellSelected", ("position","root"), h("other-root")),
            ("buySelected", ("position","quantityProfile"), "MOE2"),
            ("buyPreview", ("checkpoint","genesis"), h("other-chain")),
            ("sellIncluded", ("verifiedPeers",), 3),
            ("sellSelected", ("checkpoint","parent"), h("sibling")),
            ("payoutSelected", ("queueKey",), h("other-queue")),
            ("payoutConsumed", ("amountSompi",), 1),
            ("closingPin", ("payoutOutpoint","transactionId"), h("unrelated")),
            ("closingPin", ("pin","nodes",1,"peer"), "peer-0"),
        ]
        for name,keys,value in cases:
            with self.subTest(name=name,keys=keys):
                spec,rows = fixture()
                obj=rows[name]
                for key in keys[:-1]:
                    obj=obj[key]
                obj[keys[-1]]=value
                with self.assertRaises(ValueError):
                    drill.reconcile(*self.materialize(spec,rows))
        for field,value in [("profile","registered-market"),("owner",h("wrong-wallet")),("sellMoveIndex",1)]:
            with self.subTest(field=field):
                spec,rows=fixture()
                spec[field]=value
                with self.assertRaises(ValueError):
                    drill.reconcile(*self.materialize(spec,rows))


if __name__=="__main__":
    unittest.main()
