"""Synthetic two-checkpoint RPC histories, never live Devnet evidence."""
from contextlib import redirect_stdout
import hashlib
from io import StringIO
import json
from pathlib import Path
import struct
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
            height, parent = {h(901):(35,h(34)), h(9020):(36, h(901)), h(9021):(37, h(9020)), h(234):(41, h(40)), h(235):(42,h(234))}.get(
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


def receipt_bytes(credit, pooled=True, recipient=h(300)):
    """Independent layout of the fixed fixture, with no values read from the response."""
    def keys(*ids):
        return b"".join(bytes.fromhex(h(n)) for n in ids)

    def event(claim, work, award, tx, share):
        return (keys(claim, work, 302, award, tx) + struct.pack("<I", 0) + keys(901)
                + struct.pack("<Q", 35) + bytes.fromhex(recipient) + struct.pack("<Q", share))

    prefix = keys(1) + bytes.fromhex(recipient) + keys(901, 700, 9020, 710) + struct.pack("<IQQI", 2, 4, credit, 2 if pooled else 1)
    if not pooled:
        return prefix + event(130, 141, 900, 1001, 4)
    return prefix + event(129, 140, 899, 1000, 3) + event(130, 141, 900, 1001, 1)


class ServiceObserver(Observer):
    def __init__(self, index, recipient=h(300)):
        self.recipient = recipient
        super().__init__(index)
        self.income = {k:v for k,v in self.refund.items() if k not in ("feeFinalization", "payer", "offer", "reimbursementSompi")}
        self.income.update(awardBlock=h(900), allocationDaa="35", recipient=recipient, protocolProfile=h(302))
        self.spend.update(carrierIndex=1, changeLive=False)
        self.envelope = dict(version=2, spendingAuthorized=False, virtualGeneration="12")
        self.age_policy = dict(genesis=h(1), baseDaa=1, longDaa=2, withoutAnchorDaa=2)
        self.configure()
        self.backlog = False
        point = dict(block=h(901), daa="35")
        self.custody = dict(claim=h(130), awardBlock=h(900), maturity=point,
                            originalFunding=dict(transactionId=h(1001), index=0, sompi="99"),
                            serviceDebit=dict(applied=True, amountSompi="9", point=point))

    def configure(self, credit=37, pooled=True):
        self.credit_daa = credit
        body = receipt_bytes(credit, pooled, self.recipient)
        items = [dict(claim=h(130), work=h(141), awardBlock=h(900), fundingTransactionId=h(1001),
                      fundingIndex=0, serviceSompi="1" if pooled else "4")]
        if pooled:
            items.insert(0, dict(claim=h(129), work=h(140), awardBlock=h(899), fundingTransactionId=h(1000),
                                 fundingIndex=0, serviceSompi="3"))
        self.income.update(serviceSompi=items[-1]["serviceSompi"], paymentUtxoDaa=str(credit),
                           outputSompi="4", contributions=items, incomeJournalSha256=hashlib.sha256(body).hexdigest(),
                           incomeId=hashlib.sha3_512(b"MISAKA/autonomous/native-service-income/v1" + body).hexdigest())

    def call(self, method, params=None):
        if method == "getPalwFenceSchedule":
            if params["view"] == "fence-schedule":
                assert params["key"] == ""
                doc = dict(kind="palwFenceSchedule", network="devnet-1", version=1,
                           nowDaa=self.height, coinbaseSpendPolicy=self.age_policy)
                return dict(available=True, found=True, nowDaa=self.height, viewJson=json.dumps(doc))
            if params["view"] == "moe3-award":
                assert params["key"] == h(130)
                receipt = dict(block=h(900), work=h(141), reservation=h(138), model=MODEL, workConsumed=True)
                doc = dict(version=1, kind="palwMoe3Award", selectedBlock=h(self.height), root=h(932), claim=h(130),
                           receipt=receipt, deferredCustody=self.custody, workerForfeiture=None,
                           fundingEvidence="authenticatedDeferredCustody")
                return dict(available=True, found=True, nowDaa=self.height+1, viewJson=json.dumps(doc))
            if params["view"] in (reuse.SERVICE, reuse.SINGLE):
                tail = ["job", h(231)] if self.height >= 100 else []
                assert params["key"].split("/") == [h(self.height), h(130), self.recipient] + tail
                self.refund = self.income
                reply = super().call(method, dict(view=reuse.VIEW, key="/".join([h(self.height),h(130)]+tail)))
                doc = json.loads(reply["viewJson"])
                if params["view"] == reuse.SERVICE:
                    doc["state"].setdefault("sourceLive", self.height == 39)
                    doc.update(self.envelope)
                else:
                    for key in ("outputSompi", "contributions"):
                        del doc["state"][key]
                reply["viewJson"] = json.dumps(dict(doc, kind=params["view"]))
                return reply
        result = super().call(method, params)
        if method == "getBlock" and self.backlog:
            if params["hash"] == h(9020):
                result["block"]["verboseData"]["selectedParentHash"] = h(35)
            if params["hash"] == h(901):
                result["block"]["header"]["blueScore"] = 34
        return result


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
        self.income.write_bytes(receipt_bytes(37))

    def collect(self):
        return reuse.collect(self.peers, RUN, MODEL, h(130), h(2), recipient=h(300), successor=h(230),
                             previous=self.prior, packet=self.packet, income_journal=self.income)

    def test_payment_acceptance_can_share_or_skip_daa(self):
        for daa in [36, 38]:
            for peer in self.peers:
                peer.height = 39
                peer.configure(daa)
            self.income.write_bytes(receipt_bytes(daa))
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
        self.assertEqual(result["incomeJournal"]["bytes"], 1344)
        row = result["observation"]["receipt"]
        self.assertEqual((row["serviceSompi"], row["outputSompi"]), ("1", "4"))
        self.assertFalse(row["sourceLive"])
        self.assertFalse(row["directSpend"]["changeLive"])
        self.assertEqual(result["signingAuthority"], "not_checked")

    def prior_again(self):
        for peer in self.peers:
            peer.height = 39
        self.prior = reuse.collect(self.peers, RUN, MODEL, h(130), h(2), recipient=h(300))
        for peer in self.peers:
            peer.height = 100

    def test_queued_drain_and_single_credit(self):
        for peer in self.peers:
            peer.configure(pooled=False)
            peer.backlog = True
        self.income.write_bytes(receipt_bytes(37, False))
        self.prior_again()
        event = self.collect()["observation"]
        self.assertNotEqual(event["payment"]["parent"], event["allocation"]["block"])
        self.assertEqual(len(event["receipt"]["contributions"]), 1)

    def test_existing_single_event_v1_observation(self):
        for peer in self.peers:
            peer.configure(pooled=False)
        self.income.write_bytes(receipt_bytes(37, False))
        self.prior_again()
        old = self.prior["observation"]
        del old["allocation"]
        for field in ("contributions", "outputSompi", "sourceLive"):
            del old["receipt"][field]
        self.assertEqual(self.collect()["phase"], "direct_job_fee")

    def test_v2_envelope_and_disposition(self):
        peer = self.peers[0]
        for key, val in [("version", 1), ("spendingAuthorized", True), ("walletReview", None),
                         ("virtualGeneration", "01"), ("network", "mainnet")]:
            with self.subTest(key=key), patch.dict(peer.envelope, {key: val}), self.assertRaises(reuse.resident.Refusal):
                self.collect()
        with patch.dict(peer.income, sourceLive=True), self.assertRaisesRegex(ValueError, "disposition"):
            self.collect()
        for key, val in [("changeLive", 0), ("carrierIndex", 0), ("carrierIndex", True)]:
            with self.subTest(key=key), patch.dict(peer.spend, {key: val}), self.assertRaises(ValueError):
                self.collect()

    def test_bundle_integrity_even_if_peers_agree(self):
        from copy import deepcopy
        for mutate, reason in [
            (lambda row, a, b: row["contributions"].reverse(), "unordered"),
            (lambda row, a, b: a.update(claim=b["claim"]), "duplicate"),
            (lambda row, a, b: a.update(work=b["work"]), "duplicate"),
            (lambda row, a, b: a.update(fundingTransactionId=b["fundingTransactionId"]), "duplicate"),
            (lambda row, a, b: a.update(fundingIndex=False), "outpoint"),
            (lambda row, a, b: a.update(serviceSompi="0"), "invalid"),
            (lambda row, a, b: row.update(outputSompi="1"), "partition"),
            (lambda row, a, b: b.update(awardBlock=h(800)), "partition"),
            (lambda row, a, b: a.update(awardBlock=h(800)), "receipt differs"),
            (lambda row, a, b: row.update(incomeId=h(888)), "receipt differs"),
            (lambda row, a, b: row.update(incomeJournalSha256="a"*64), "receipt differs"),
            (lambda row, a, b: row.update(contributions=[a]*65), "size"),
        ]:
            row = deepcopy(self.prior["observation"]["receipt"])
            mutate(row, *row["contributions"])
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                reuse.service_output(row, h(1))
        with self.assertRaisesRegex(ValueError, "receipt differs"):
            reuse.service_output(self.prior["observation"]["receipt"], h(2))

    def test_redistributed_shares_with_unchanged_total(self):
        row = self.prior["observation"]["receipt"]
        row["serviceSompi"] = "2"
        for item in row["contributions"]:
            item["serviceSompi"] = "2"
        with self.assertRaisesRegex(ValueError, "receipt differs"):
            reuse.service_output(row, h(1))

    def test_live_change_does_not_grant_spending_authority(self):
        for peer in self.peers:
            peer.spend["changeLive"] = True
        result = self.collect()
        self.assertTrue(result["observation"]["receipt"]["directSpend"]["changeLive"])
        self.assertEqual(result["signingAuthority"], "not_checked")

    def test_spend_must_use_entire_output(self):
        for peer in self.peers:
            peer.spend["changeSompi"] = "2"
        with self.assertRaisesRegex(ValueError, "fee and change"):
            self.collect()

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
        self.income.write_bytes(receipt_bytes(37))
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
