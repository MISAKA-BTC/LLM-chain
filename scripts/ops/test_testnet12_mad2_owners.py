"""No live material. Every test signature uses fresh keys and an isolated genesis."""
from copy import deepcopy
from hashlib import sha3_512
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import json

import smol_admission_carriers as c
import smol_fee_budget as budget
import testnet12_mad2_reservation as bridge
import testnet12_mad2_payments as fees
from unittest import TestCase, skipUnless
from unittest.mock import patch

import review_smol_committee_terms as terms
import testnet12_mad2_owners as op
from testnet12_mad2_consent import CONTEXT
import test_testnet12_mad2_receipt as receipt
try:
    from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA87PrivateKey
except ImportError:
    MLDSA87PrivateKey = None


@skipUnless(MLDSA87PrivateKey, "requires cryptography with ML-DSA-87")
class Owners(TestCase):
    def setUp(self):
        f = receipt.RegistrationReceipt()
        f.setUp()
        self.stage = f.stage
        self.enterContext(patch.object(terms, "TESTNET12_GENESIS", sha3_512(b"isolated signer route").hexdigest()))
        self.enterContext(patch.object(op, "compare"))
        self.keys = [MLDSA87PrivateKey.generate() for _ in range(4)]
        self.public = [k.public_key().public_bytes_raw() for k in self.keys]
        self.calls = []
        self.review = dict(serviceBondSompi=terms.SEAT_PRINCIPAL, serviceUntilExclusive=36096,
                           evidenceWindowDaa=64, admissionPlan=f.stage["admission_plan"],
                           seats=terms.consent_messages(32000, op.SERVICE_SEATS.read_bytes()))
        cut = dict(nodes=[dict(selectedDaa=f.child["daa"], virtualDaa=32002, sink=f.child["block"], importEpoch=1,
                               peer=h) for h in op.HOSTS], checkpoint=dict(f.child, parentDaa=f.parent["daa"]))
        self.live = dict(matchingPeers=4, matchedServices=4, before=cut, after=deepcopy(cut),
                         currentAuthority=None, serviceObservations={
                             h: dict(activationDaa=32000, service=dict(peer=h, importEpoch=1)) for h in op.HOSTS},
                         crossing=dict(f.parent, parent="01"*64, palwCommitment="02"*64),
                         parent=dict(f.parent, parent="01"*64, palwCommitment="02"*64),
                         history=dict(phase="boundary_only", counts=dict(op.gate.history_counts({}), boundary=1),
                                      stageId=sha3_512(op.DOMAIN + op.encoded(self.stage)).hexdigest()))

    def sign(self, host, tip, i, msg):
        self.calls.append((i, host))
        self.assertEqual(tip, "04"*64)
        signature = self.keys[i].sign(bytes.fromhex(msg), CONTEXT)
        return dict(slot=i, message=msg, signatureHex=signature.hex())

    def collect(self, **kwargs):
        return op.collect(self.stage, self.public, {}, observe=kwargs.get("observe", lambda: self.live),
                          review=kwargs.get("review", lambda host, tip: self.review), sign=kwargs.get("sign", self.sign))

    def test_order_and_host(self):
        self.assertEqual([row["slot"] for row in self.collect()], list(range(4)))
        self.assertEqual(sorted(self.calls), [(0, "IBM"), (1, "seat5"), (2, "seat7"), (3, "seat7")])

    def test_no_early_or_duplicate_requests(self):
        for phase in ("original", "awaiting_child_of_crossing", "registered"):
            self.live["history"]["phase"] = phase
            self.assertRaises(ValueError, self.collect)
        self.assertFalse(self.calls)

    def test_wrong_contract_or_service(self):
        self.stage["prior_identity_id"] = "00"*32
        self.live["history"]["stageId"] = sha3_512(op.DOMAIN + op.encoded(self.stage)).hexdigest()
        self.assertRaises(ValueError, self.collect)
        self.assertFalse(self.calls)

    def test_same_daa_cannot_substitute_anchor_or_import_epoch(self):
        for field, value in (("selectedDaa", 32000), ("importEpoch", 2), ("importEpoch", True)):
            with self.subTest(field=field, value=value), patch.dict(self.live["before"]["nodes"][0], {field:value}), \
                    patch.dict(self.live["after"]["nodes"][0], {field:value}):
                self.assertRaises(ValueError, self.collect)
        with patch.dict(self.live["serviceObservations"]["IBM"]["service"], importEpoch=2):
            self.assertRaises(ValueError, self.collect)
        anchor = self.stage["adoption_anchor"]["block"]
        for side in ("before","after"):
            self.live[side]["checkpoint"]["block"] = anchor
            for node in self.live[side]["nodes"]:
                node["sink"] = anchor
        self.assertRaises(ValueError, self.collect)
        self.assertFalse(self.calls)

    def test_same_tip_changed_header_during_review(self):
        for key, value in (("palwCommitment", "06"*64), ("blue", 60004), ("daa", 32002)):
            with self.subTest(key=key):
                moved = deepcopy(self.live)
                for side in ("before", "after"):
                    moved[side]["checkpoint"][key] = value
                    if key == "daa":
                        for node in moved[side]["nodes"]:
                            node["selectedDaa"] = value
                op.signing_point(self.stage, moved)
                self.assertRaisesRegex(ValueError, "during owner review", self.collect,
                                       observe=iter([self.live, moved]).__next__)
                self.assertFalse(self.calls)

    def test_peer_replacement(self):
        self.live["serviceObservations"]["IBM"]["service"]["peer"] = "unexpected"
        self.assertRaises(ValueError, self.collect)
        self.assertFalse(self.calls)

    def test_expired_candidate(self):
        for side in ("before", "after"):
            for node in self.live[side]["nodes"]:
                node["virtualDaa"] = 36096
        self.assertRaises(ValueError, self.collect)
        self.assertFalse(self.calls)

    def test_bad_fourth_review_stops_every_signature(self):
        self.assertRaises(ValueError, self.collect, review=lambda host, tip: dict(self.review, serviceBondSompi=0)
                          if host == "Host95" else self.review)
        self.assertFalse(self.calls)

    def test_changed_service_during_review_or_collection(self):
        moved = deepcopy(self.live)
        moved["serviceObservations"]["IBM"]["generation"] = "next"
        for n in (1, 2):
            snapshots = iter([self.live]*n + [moved])
            self.assertRaises(ValueError, self.collect, observe=lambda: next(snapshots))
            self.assertEqual(len(self.calls), 4 if n == 2 else 0)

    def test_bad_owner_signature(self):
        def sign(host, tip, i, msg):
            row = self.sign(host, tip, i, msg)
            return dict(row, signatureHex="00"*4627) if i == 2 else row
        self.assertRaisesRegex(ValueError, "wrong owner signature", self.collect, sign=sign)

    def test_controller_reserves_exact_issuer_pair_once(self):
        self.run_pair("timeout")

    def test_partial_consent_on_tip_change_preserves_original_only(self):
        self.run_pair("partial")

    def test_parent_set_change_between_fees_retains_only_consent(self):
        self.run_pair("merge")

    def test_existing_replies_cannot_bypass_another_issuance_point(self):
        self.run_pair("prior")

    def run_pair(self, fault):
        root = Path(self.enterContext(TemporaryDirectory())).resolve()
        db = root / "controller.db"
        budget.reserve(db, [("binding", bridge.BINDING, bridge.BINDING_INPUT, budget.LIMITS["binding"])])
        cp = self.live["before"]["checkpoint"]
        tip, parent = cp["block"], cp["parent"]
        keys = self.public
        rows = self.collect()
        manifest = json.loads(op.SERVICE_SEATS.read_bytes())
        body = op.verify_replies(keys, self.review["seats"], manifest, rows)
        self.enterContext(patch.object(bridge, "read_owners", return_value=(None, keys, [])))
        self.enterContext(patch.object(fees, "BASE", root))
        self.enterContext(patch.object(fees, "PACKET", root/"first"/"heartbeat.json"))
        self.enterContext(patch.object(fees, "check_cli"))
        self.enterContext(patch.object(fees, "check_profile", return_value=self.stage))
        args = SimpleNamespace(stage="enrollment", enrollment_parents=(tip,), parent=parent, header=cp["palwCommitment"], cli=root/"cli",
                               db=None, bond_consent_transaction=None, manifest=op.SERVICE_SEATS, borsh_port=1,
                               candidate=root/"candidate", override_params_file=root/"profile", mad2_release=root/"pins")
        args.cli.touch()
        args.mad2_release.write_text("{}")
        args.override_params_file.write_bytes(fees.canonical({fees.STAGE: self.stage}))
        args.candidate.write_text("{}")
        self.enterContext(patch.object(c, "CANDIDATE", fees.sha256(b"{}").hexdigest()))
        self.enterContext(patch.object(c, "snapshot", return_value=(32001, tip, 32002)))
        primary, other = bridge.ENROLLMENT_INPUT, c.CONSENT_FEE_INPUT
        coins = {source: dict(amount=value, scriptPublicKey=c.SCRIPT, blockDaaScore=22, isCoinbase=False)
                 for source, value in [(primary, c.ROOTS[primary]), (other, c.CONSENT_INPUT_SOMPI)]}
        self.enterContext(patch.object(c, "spendable", return_value=coins))
        review = dict(daa=32001, reviewDaa=32001, coinbaseSpendMaturityDaa=2, selectedParent=parent,
                      plan=manifest["planId"], version=1, policy=1, rosterMarker="14"*64,
                      genesisHash=c.TESTNET12_GENESIS, consensusParamsId="16"*32, consensusScheduleId="17"*32,
                      serviceUntilExclusive=36096, enrollmentEligibilityError=None,
                      bindingReview=dict(inventory=c.INVENTORY, container=c.CONTAINER, **{"class": c.CLASS},
                                         activeRegistrant=dict(outpoint=c.REGISTRANT_BOND, address=c.ADDRESS),
                                         registeredHex64MarketEligible=True))
        self.enterContext(patch.object(c.EnrollmentCli, "review_parent", return_value=review))
        self.enterContext(patch.object(c.EnrollmentCli, "review", return_value=dict(
            review, committeeConsentTransactionPresent=True, marketAndAuthorityPreflightPassed=True)))
        self.enterContext(patch.object(c.subprocess, "check_output", return_value=fees.canonical(self.review)))
        coin = dict(outpoint=other, present=True, amount=c.CONSENT_INPUT_SOMPI, scriptVersion=0, scriptHex=c.SCRIPT[4:])
        def call(method, *args):
            if method == "getServerInfo":
                return dict(isSynced=True)
            if method == "getBlockDagInfo":
                sink = "aa"*64 if fault == "partial" and issued else tip
                parents = [sink, "cc"*64] if fault == "merge" and issued else [sink]
                return dict(network="testnet-12", sink=sink, virtualParentHashes=parents, virtualDaaScore=32002)
            self.assertEqual(method, "getPalwAcceptanceReads")
            return dict(available=True, sink=tip, virtualDaa=32002, outpoints=[coin])

        rpc = SimpleNamespace(call=call)
        issued = []

        def native(command, **kw):
            grant = json.loads(Path(command[-3]).read_bytes())
            pair = "fund-mad2-enrollment" in command
            role = "enrollment" if pair else "consent"
            self.assertEqual(c.point(grant["point"]), primary if pair else other)
            if not pair:
                self.assertEqual(json.loads(Path(command[command.index("--signatures")+1]).read_bytes()), rows)
            tx = dict(inputs=[dict(previousOutpoint=grant["point"], signatureScript="01")],
                      outputs=[dict(value=grant["output"]["value"]-grant["fee_cap"], scriptPublicKey=c.SCRIPT)],
                      subnetworkId="4b"+"00"*19, payload=manifest["mad2EnrollmentPayloadHex"] if pair else body.hex())
            directory = root / (".testnet12-mad2-first-"+role)
            if not directory.exists():
                issued.append(role)
                directory.mkdir(mode=0o700)
            fees.retained(directory/"signature.completed.json", fees.canonical(dict(version=1, payload=tx)))
            result = dict(transactionId=("11" if pair else "12")*64, feeSompi=grant["fee_cap"])
            if pair:
                result.update(committeeConsentTransactionId="12"*64, pinnedBlock=tip)
                handoff = dict(id="11"*64, origin=dict(block=tip, parent=parent), companion=dict(consentId="12"*64))
                fees.retained(directory/"handoff.json", fees.canonical(handoff))
                support = json.loads((root/"first-consent-transaction.json").read_bytes())
                tx = dict(pinned_block=tip, source_parent=parent, genesis=c.TESTNET12_GENESIS, transactions=[tx, support])
            Path(command[-1]).write_bytes(fees.canonical(tx))
            return SimpleNamespace(stdout=fees.canonical(result))

        self.enterContext(patch.object(c.subprocess, "run", side_effect=native))

        def invoke(raw):
            with self.assertRaises(BlockingIOError), budget.fee_writer(db, preparing=True):
                self.fail("second fee writer")
            reply = bridge.issue(args, rpc, raw)
            if fault == "timeout":
                raise TimeoutError
            if fault == "tamper":
                packet = fees.document(reply)
                packet["signedStage"]["transactions"][1]["payload"] += "01"
                return fees.canonical(packet)
            if fault == "move":
                self.live["serviceObservations"]["seat7"]["generation"] = 2
            return reply

        def reserve():
            return bridge.reserve(db, self.stage, rows, peer=None, observe=lambda: self.live, invoke=invoke)

        if fault == "prior":
            prior = root / (db.name+".first-issue-"+"aa"*64+"-31998.json")
            prior.write_bytes(b"incomplete")
            self.assertRaisesRegex(ValueError, "original request", reserve)
            self.assertEqual(prior.read_bytes(), b"incomplete")
            self.assertFalse(issued)
            self.assertEqual(list(root.glob("controller.db.first-issue-*")), [prior])
            return
        if fault in ("partial", "merge"):
            self.assertRaisesRegex(ValueError, "tip moved before MAD2 fee signing", reserve)
            self.assertEqual(issued, ["consent"])
            journal = root / ".testnet12-mad2-first-consent" / "signature.completed.json"
            saved = fees.document(journal.read_bytes())
            self.assertEqual(saved["payload"], fees.document((root/"first-consent-transaction.json").read_bytes()))
            self.assertEqual(len(list(root.glob("controller.db.first-issue-*"))), 1)
            for name in ("first-enrollment.json", ".testnet12-mad2-first-enrollment", "first-signed-pair.json"):
                self.assertFalse((root/name).exists())
            self.assertRaises(ValueError, budget.lookup, db, "enrollment")
            self.assertFalse(fees.PACKET.exists())
            return
        self.assertRaises(TimeoutError, reserve)
        fault = "tamper"
        self.assertRaisesRegex(ValueError, "wrong first enrollment pair", reserve)
        fault = "move"
        self.assertRaisesRegex(ValueError, "changed during issuer", reserve)
        self.assertRaises(ValueError, budget.lookup, db, "enrollment")
        self.live["serviceObservations"]["seat7"].pop("generation")
        fault = None
        packet = reserve()
        self.assertEqual(budget.heartbeat_packet(db, "enrollment"), packet["signedStage"])
        self.assertRaisesRegex(ValueError, "already reserved", reserve)
        self.assertEqual(issued, ["consent", "enrollment"])
        self.assertFalse(fees.PACKET.exists())
