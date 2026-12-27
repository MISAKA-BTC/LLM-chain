"""Synthetic two-checkpoint RPC histories, never live Devnet evidence."""
from contextlib import redirect_stdout
import hashlib
from io import StringIO
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import t13_payment_reuse as reuse
from test_t13_market_rewards import example, fixtures, h, MODEL
from test_paid_model_admission_fleet import Peer, MANIFEST

RUN = dict(MANIFEST, manifestSha256="a"*64)


class Observer(Peer):
    def __init__(self, index):
        super().__init__(index)
        self.first, self.later, _, _ = example(4)
        self.height = 39
        self.orphan = None
        self.credit_daa = 37
        self.refund = dict(claim=h(130), work=h(141), offer=h(131), reservation=h(138), **{"class":MODEL},
                           feeFinalization=h(192), payer=h(17), reimbursementSompi="4", allocationBlock=h(901),
                           allocationRoot=h(700), paymentBlock=h(9020), paymentDaa="36", transactionId=h(710),
                           paymentAcceptingBlock=h(9021), paymentUtxoDaa="37",
                           index=2, fundingTransactionId=h(1001), fundingIndex=0, directSpend=None)
        self.spend = dict(acceptedOffer=self.later["state"]["offer"], offer=h(231), job=h(233), carrierBlock=h(234), acceptingBlock=h(235), acceptingDaa="42",
                          transactionId=h(720), changeIndex=0, changeSompi="3", feeSompi="1",
                          payloadBytes=len(fixtures.PACKET), payloadSha256=hashlib.sha256(fixtures.PACKET).hexdigest())

    def call(self, method, params=None):
        tip = h(self.height)
        if method == "getBlockDagInfo":
            return dict(network="devnet-1", sink=tip, virtualDaaScore=self.height)
        if method == "getBlock":
            block = params["hash"]
            height, parent = {h(9020):(36, h(901)), h(9021):(37, h(9020)), h(234):(41, h(40)), h(235):(42,h(234))}.get(
                block, (int(block, 16), h(int(block, 16)-1)))
            daa = self.credit_daa if block == h(9021) else height
            return dict(block=dict(header=dict(hash=block, daaScore=daa, blueScore=height,
                                               palwStateRoot=h(7000+height), utxoCommitment=h(8000+height)),
                                   verboseData=dict(hash=block, isChainBlock=block != self.orphan,
                                                    selectedParentHash=parent)))
        if method == "getPalwStateCarriage":
            return dict(available=True, offset=0, totalBytes=1000, header=dict(hash=tip),
                        parentHeader=dict(hash=h(self.height-1)), stateRoot=h(7000+self.height))
        if method == "getPalwFenceSchedule":
            key = params["key"].split("/")
            assert key[0] == tip
            if params["view"] == reuse.VIEW:
                assert key[1:] == ([h(130)] if self.height == 39 else [h(130), "job", h(231)])
                row = dict(self.refund, directSpend=None if self.height == 39 else self.spend)
                doc = dict(self.first, kind=reuse.VIEW, state=row)
            else:
                assert params["view"] == reuse.CLAIM and key[1] in (h(130), h(230))
                doc = self.first if key[1] == h(130) else self.later
            return dict(available=True, found=True, nowDaa=self.height, viewJson=json.dumps(dict(
                doc, selectedBlock=tip, selectedBlue=str(self.height), selectedDaa=str(self.height),
                importEpoch=str(self.epoch), consensusParamsId=RUN["consensusParamsId"],
                consensusScheduleId=RUN["consensusScheduleId"])))
        return super().call(method, params)


class ServiceObserver(Observer):
    def __init__(self, index):
        super().__init__(index)
        self.income = {k:v for k,v in self.refund.items() if k not in ("feeFinalization", "payer", "offer", "reimbursementSompi")}
        self.income.update(awardBlock=h(900), allocationDaa="35", recipient=h(300), serviceSompi="4",
                           incomeId=h(301), protocolProfile=h(302), incomeJournalSha256=hashlib.sha256(b"earned").hexdigest())
        point = dict(block=h(901), daa="35")
        self.custody = dict(claim=h(130), awardBlock=h(900), maturity=point,
                            originalFunding=dict(transactionId=h(1001), index=0, sompi="99"),
                            serviceDebit=dict(applied=True, amountSompi="9", point=point))

    def call(self, method, params=None):
        if method == "getPalwFenceSchedule":
            if params["view"] == "moe3-award":
                assert params["key"] == h(130)
                receipt = dict(block=h(900), work=h(141), reservation=h(138), model=MODEL, workConsumed=True)
                doc = dict(version=1, kind="palwMoe3Award", selectedBlock=h(self.height), root=h(932), claim=h(130),
                           receipt=receipt, deferredCustody=self.custody, workerForfeiture=None,
                           fundingEvidence="authenticatedDeferredCustody")
                return dict(available=True, found=True, nowDaa=self.height+1, viewJson=json.dumps(doc))
            if params["view"] == reuse.SERVICE:
                tail = ["job", h(231)] if self.height == 100 else []
                assert params["key"].split("/") == [h(self.height), h(130), h(300)] + tail
                self.refund = self.income
                reply = super().call(method, dict(view=reuse.VIEW, key="/".join([h(self.height),h(130)]+tail)))
                doc = json.loads(reply["viewJson"])
                reply["viewJson"] = json.dumps(dict(doc, kind=reuse.SERVICE))
                return reply
        return super().call(method, params)


class ServiceTests(unittest.TestCase):
    def setUp(self):
        self.peers = [ServiceObserver(i) for i in range(4)]
        self.prior = reuse.collect(self.peers, RUN, MODEL, h(130), h(2), recipient=h(300))
        for peer in self.peers:
            peer.height = 100
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.packet = Path(root.name) / f"resident-job-{h(93)}-2.signed"
        self.packet.write_bytes(fixtures.PACKET)
        self.income = self.packet.with_name(f"autonomous-income-{h(94)}-1")
        self.income.write_bytes(b"earned")

    def collect(self):
        return reuse.collect(self.peers, RUN, MODEL, h(130), h(2), recipient=h(300), successor=h(230),
                             previous=self.prior, packet=self.packet, income_journal=self.income)

    def test_payment_acceptance_can_share_or_skip_daa(self):
        for daa in [36, 38]:
            for peer in self.peers:
                peer.height = 39
                peer.credit_daa = daa
                peer.income["paymentUtxoDaa"] = str(daa)
            self.prior = reuse.collect(self.peers, RUN, MODEL, h(130), h(2), recipient=h(300))
            for peer in self.peers:
                peer.height = 100
            result = self.collect()["observation"]
            self.assertEqual(result["payment"]["daa"], 36)
            self.assertEqual(result["paymentAcceptance"]["daa"], daa)

    def test_one_node_loses_the_accepting_child(self):
        self.peers[2].orphan = h(9021)
        with self.assertRaisesRegex(ValueError, "not selected"):
            self.collect()

    def test_acceptance_daa_must_match_both_native_headers(self):
        peer = self.peers[1]
        peer.income["paymentUtxoDaa"] = "36"
        with self.assertRaisesRegex(ValueError, "wrong payment acceptance"):
            self.collect()
        peer.income["paymentUtxoDaa"] = "37"
        peer.spend["acceptingDaa"] = "41"
        with self.assertRaisesRegex(ValueError, "Job carrier"):
            self.collect()

    def test_verified_service_source_and_journals(self):
        result = self.collect()
        self.assertEqual(result["source"], "earned_service")
        self.assertEqual(result["phase"], "direct_job_fee")
        self.assertEqual(result["incomeJournal"]["bytes"], 6)
        self.assertEqual(result["signingAuthority"], "not_checked")

    def test_cli_preserves_unspent_receipt_and_checks_its_digest(self):
        root = self.packet.parent
        manifest = root / "manifest"
        manifest.write_bytes(b"session")
        digest = hashlib.sha256(manifest.read_bytes()).hexdigest()
        (root / "manifest-summary.json").write_text(json.dumps(dict(MANIFEST, manifestSha256=digest)))
        stores = []
        for i, peer in enumerate(self.peers):
            peer.height = 39
            peer.close = lambda: None
            store = root / str(i)
            store.mkdir()
            stores.append(dict(argv=[f"--appdir={store}"], ports=dict(json=10000+i)))
        (root / "local-nodes.json").write_text(json.dumps(dict(
            profile=["devnet-1", str(manifest), digest, None], node=stores)))

        def connect(host, port, timeout):
            self.assertEqual(host, "127.0.0.1")
            return self.peers[port-10000]

        def run(output, *args):
            argv = ["observe", str(root), MODEL, h(130), h(2), str(output), "--service-recipient", h(300), *args]
            with patch.object(sys, "argv", argv), patch.object(reuse, "PaidPeerRpc", connect), redirect_stdout(StringIO()) as log:
                reuse.main()
            return json.loads(log.getvalue())

        first, second = root / "first.json", root / "second.json"
        receipt = run(first)
        before = first.read_bytes()
        self.assertEqual(receipt["sha256"], hashlib.sha256(before).hexdigest())
        with self.assertRaises(FileExistsError):
            run(first)
        for peer in self.peers:
            peer.height = 100
        args = ["--offer", h(231), "--income-journal", str(self.income), "--packet", str(self.packet),
                "--previous", str(first), "--previous-sha256", receipt["sha256"]]
        self.assertEqual(run(second, *args)["phase"], "direct_job_fee")
        report = json.loads(second.read_bytes())
        self.assertEqual(report["previousSha256"], receipt["sha256"])
        self.assertFalse(report["successorFinalChecked"])
        self.assertEqual(first.read_bytes(), before)
        first.write_bytes(before + b" ")
        with self.assertRaisesRegex(ValueError, "digest differs"):
            run(root / "invalid.json", *args)
        self.assertFalse((root / "invalid.json").exists())

    def test_no_early_service_or_wrong_source(self):
        peer = self.peers[2]
        for field, value in [("serviceSompi", "10"), ("recipient", h(77)), ("allocationDaa", "34"),
                             ("fundingIndex", 5), ("awardBlock", h(799))]:
            with self.subTest(field=field):
                old = peer.income[field]
                peer.income[field] = value
                with self.assertRaises(ValueError):
                    self.collect()
                peer.income[field] = old
        peer.custody["serviceDebit"]["applied"] = False
        with self.assertRaisesRegex(ValueError, "mature debit"):
            self.collect()

    def test_cannot_use_reimbursement_as_earned_income(self):
        self.prior["source"] = "expense_refund"
        with self.assertRaisesRegex(ValueError, "prior run"):
            self.collect()

    def test_replaced_income_journal_is_rejected(self):
        self.income.write_bytes(b"other")
        with self.assertRaisesRegex(reuse.resident.Refusal, "hash changed"):
            self.collect()

    def test_different_custody_root_is_rejected(self):
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.income = Path(root.name) / self.income.name
        self.income.write_bytes(b"earned")
        with self.assertRaisesRegex(ValueError, "custody directories"):
            self.collect()


class RefundTests(unittest.TestCase):
    def setUp(self):
        self.peers = [Observer(i) for i in range(4)]
        self.prior = reuse.collect(self.peers, RUN, MODEL, h(130), h(2))
        for peer in self.peers:
            peer.height = 100
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.packet = Path(root.name) / f"resident-job-{h(93)}-2.signed"
        self.packet.write_bytes(fixtures.PACKET)

    def collect(self):
        return reuse.collect(self.peers, RUN, MODEL, h(130), h(2), successor=h(230),
                             previous=self.prior, packet=self.packet)

    def test_pins_four_selected_histories_and_exact_payload(self):
        result = self.collect()
        self.assertEqual(result["phase"], "direct_job_fee")
        self.assertEqual(result["journal"]["sha256"], self.peers[0].spend["payloadSha256"])
        self.assertEqual(result["profitReinvestment"], "not_checked")
        self.assertEqual(result["unattended"], "not_checked")

    def test_record_queued_offer_before_original_and_final(self):
        for peer in self.peers:
            peer.spend["acceptedOffer"]["phase"] = {"kind": "queued"}
            peer.later = None
        result = reuse.collect(self.peers, RUN, MODEL, h(130), h(2), offer=h(231),
                               previous=self.prior, packet=self.packet)
        self.assertFalse(result["successorFinalChecked"])
        self.assertNotIn("successor", result["observation"])
        self.assertEqual(result["phase"], "direct_job_fee")

    def test_unexecuted_or_unrelated_offer_is_not_a_successor(self):
        self.peers[0].spend["acceptedOffer"]["phase"] = {"kind": "unexecuted"}
        with self.assertRaisesRegex(ValueError, "different successor"):
            self.collect()

    def test_changed_import_generation(self):
        self.peers[1].epoch += 1
        with self.assertRaisesRegex(ValueError, "prior run"):
            self.collect()

    def test_reorg_detaches_earlier_snapshot(self):
        self.peers[3].orphan = h(39)
        with self.assertRaisesRegex(ValueError, "not selected"):
            self.collect()

    def test_multiple_similar_payments_cannot_replace_original_outpoint(self):
        for peer in self.peers:
            peer.refund["index"] = 3
        with self.assertRaisesRegex(ValueError, "payment changed"):
            self.collect()

    def test_wrong_amount_or_recipient(self):
        for key, bad in [("payer", h(800)), ("reimbursementSompi", "3"), ("work", h(2000))]:
            with self.subTest(key=key):
                peer = self.peers[0]
                old = peer.refund[key]
                peer.refund[key] = bad
                with self.assertRaises(ValueError):
                    self.collect()
                peer.refund[key] = old

    def test_split_change_or_wrong_acceptance_point(self):
        for key, bad in [("changeSompi","2"),("feeSompi","0"),("changeIndex",False),("acceptingBlock",h(43))]:
            with self.subTest(key=key):
                peer = self.peers[0]
                old = peer.spend[key]
                peer.spend[key] = bad
                with self.assertRaises(ValueError):
                    self.collect()
                peer.spend[key] = old

    def test_four_nodes_must_agree_on_spender(self):
        self.peers[1].spend["transactionId"] = h(5000)
        with self.assertRaisesRegex(ValueError, "disagreement"):
            self.collect()

    def test_replaced_signed_packet_is_rejected(self):
        self.packet.write_bytes(fixtures.PACKET+b"x")
        with self.assertRaisesRegex(reuse.resident.Refusal, "hash changed"):
            self.collect()

    def test_forged_native_message_does_not_match_packet(self):
        for peer in self.peers:
            peer.later["state"]["offer"]["signingMessageSha256"] = "a"*64
        with self.assertRaisesRegex(ValueError, "native Job message"):
            self.collect()


if __name__ == "__main__":
    unittest.main()
