"""Exercise a synthetic Mac budget and a separate issuer directory. Never signs a network request."""
from copy import deepcopy
from hashlib import sha256, sha3_512
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase, skipUnless
from unittest.mock import Mock, patch

import smol_admission_carriers as c
import smol_fee_budget as budget
import testnet12_mad2_model_fees as m
import testnet12_mad2_decision as decision
from testnet12_mad2_follow import model_status
from testnet12_mad2_issuer import UNITS
from testnet12_mad2_ballots import message, SIGN
try:
    from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA87PrivateKey
except ImportError:
    MLDSA87PrivateKey = None


def point(key):
    tx, i = key.split(":")
    return dict(transactionId=tx, index=int(i))


def tx(key, amount, payload):
    return dict(version=0, lockTime=0, gas=0, mass=1, subnetworkId="4b"+"00"*19, payload=payload.hex(),
                inputs=[dict(previousOutpoint=point(key), signatureScript="01", sequence=1, sigOpCount=1)],
                outputs=[dict(value=amount, scriptPublicKey=c.SCRIPT)])


@skipUnless(MLDSA87PrivateKey, "requires isolated ML-DSA-87 keys")
class ModelPayments(TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.db = self.root / "controller.sqlite"
        self.base = self.root / "issuer"
        self.base.mkdir(mode=0o700)
        self.enterContext(patch.object(m, "BASE", self.base))
        self.keys = [MLDSA87PrivateKey.generate() for _ in range(4)]
        self.manifest = self.root / "roster"
        self.manifest.write_bytes(m.canonical(dict(mad2TermsHex="21"*64+"00"*7+"01"+"23"*8+"00000001"+"".join(
            k.public_key().public_bytes_raw().hex() for k in self.keys))))
        self.enterContext(patch.object(c, "SERVICE_MANIFEST", sha256(self.manifest.read_bytes()).hexdigest()))
        self.enterContext(patch.object(m, "SERVICE_SEATS", self.manifest))
        self.authority = m.roster(self.manifest.read_bytes())[0]
        self.candidate = Path(__file__).resolve().parents[2]/"docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json"
        self.parent, self.tip, self.reg, self.binding_block = ("11"*64, "12"*64, "13"*64, "14"*64)
        self.terms = dict(proposalId="25"*64, deadlineExclusive=32120)
        self.frozen = dict(self.authority, block=self.reg)
        self.model = dict(model=c.CLASS, stopped=False, pendingAdmissionOpening=None)
        self.blocks = {}
        self.coins = {}
        self.seeds = []
        self.fault = None
        self.native_calls = []
        self.rpc = SimpleNamespace(call=self.call)
        self.install_originals()
        import testnet12_mad2_dispatch as first
        self.enterContext(patch.object(first, "identity", return_value=dict(
            peer="IBM", importEpoch=1, genesis=c.TESTNET12_GENESIS, params="a1"*32, schedule="a2"*32)))
        self.enterContext(patch.object(first, "selected", side_effect=lambda rpc, block:
            dict(block=block, parent=self.parent, daa=32101, palwCommitment="66"*64)))
        self.template = self.enterContext(patch.object(first, "template", return_value=dict(daa=32102)))
        self.enterContext(patch.object(c, "selected_admission", side_effect=lambda rpc: (self.tip,
            dict(authority=self.frozen, model=self.model, selectedDaa=32101, nowDaa=32102))))
        self.enterContext(patch.object(c, "snapshot", side_effect=lambda *a, **k: (32100, self.tip, 32102)))
        self.enterContext(patch.object(c, "spendable", side_effect=lambda rpc, fees, **kwargs:
            {c.point(f["point"]): deepcopy(self.coins[c.point(f["point"])]) for f in fees if c.point(f["point"]) in self.coins}))
        self.cli = Mock()
        self.cli.first = dict(activation_daa=32000)
        self.cli.pinned_command.side_effect = lambda name, tip: ["test", name, tip]
        self.cli.review_parent.side_effect = lambda *a, **kw: dict(self.authority, reviewDaa=32101,
            selectedParent=self.parent, consensusParamsId="a1"*32, consensusScheduleId="a2"*32,
            coinbaseSpendMaturityDaa=600, bindingReview=dict(activeRegistrant=dict(outpoint=c.REGISTRANT_BOND, address=c.ADDRESS)))
        self.enterContext(patch.object(c, "EnrollmentCli", return_value=self.cli))
        self.enterContext(patch.object(m.subprocess, "run", side_effect=self.native))

    def add_block(self, block, parent, ids, transactions):
        self.blocks[block] = dict(header=dict(hash=block, daaScore=32069), verboseData=dict(
            isChainBlock=True, selectedParentHash=parent), transactions=[dict(deepcopy(t), verboseData=dict(transactionId=i))
            for i, t in zip(ids, transactions, strict=True)])
        for i, t in zip(ids, transactions, strict=True):
            self.coins[i+":0"] = dict(amount=t["outputs"][0]["value"], blockDaaScore=32070,
                                      scriptPublicKey=c.SCRIPT, isCoinbase=False)

    def install_originals(self):
        data = self.candidate.with_name("testnet12-smollm2-initial-binding.borsh").read_bytes()
        payload = bytes.fromhex("0100af")+data+struct.pack("<I", 4627)+bytes(4627)
        binding = tx(m.BINDING_INPUT, c.ROOTS[m.BINDING_INPUT]-m.LIMITS["binding"], payload)
        self.add_block(self.binding_block, "08"*64, [m.BINDING], [binding])
        self.blocks[self.binding_block]["verboseData"]["isChainBlock"] = False
        self.accepting, self.before, self.child = "15"*64, "16"*64, "17"*64
        self.add_block(self.accepting, self.before, [], [])
        self.add_block(self.child, self.accepting, [], [])
        self.blocks[self.accepting]["verboseData"].update(mergeSetBluesHashes=[], mergeSetRedsHashes=[self.binding_block])
        self.accepted_ids = [m.BINDING]
        budget.reserve(self.db, [("binding", m.BINDING, m.BINDING_INPUT, m.LIMITS["binding"])])
        enrollment = tx(m.ENROLLMENT_INPUT, c.ROOTS[m.ENROLLMENT_INPUT]-m.LIMITS["enrollment"], c.TAGS["enrollment"])
        consent = tx(c.CONSENT_FEE_INPUT, c.CONSENT_INPUT_SOMPI-c.CONSENT_FEE_CAP, b"MAD2BD01")
        envelope = dict(genesis=c.TESTNET12_GENESIS, source_parent="09"*64, pinned_block="10"*64,
                        transactions=[enrollment, consent])
        self.eid, self.cid = [m.transaction_hash(t, identifier=True) for t in envelope["transactions"]]
        companion = dict(transactionId=self.cid, feeInput=c.CONSENT_FEE_INPUT, inputSompi=c.CONSENT_INPUT_SOMPI,
                         feeSompi=c.CONSENT_FEE_CAP)
        packet = dict(self.authority, transactionId=self.eid, selectedParent=envelope["source_parent"],
                      templateParent=envelope["pinned_block"], transaction=enrollment, signedStage=envelope,
                      committeeConsent=companion)
        budget.reserve(self.db, [("enrollment", self.eid, m.ENROLLMENT_INPUT, m.LIMITS["enrollment"])],
                       signed_transactions={self.eid: enrollment}, packet=packet)
        self.add_block(self.reg, envelope["pinned_block"], [self.eid, self.cid], envelope["transactions"])
        pair = dict(receipt=dict(transactionId=self.eid, committeeConsentTransactionId=self.cid), envelope=envelope)
        m.retained(self.base/"first-signed-pair.json", m.canonical(pair))

    def call(self, name, args=None):
        if name == "getInfo":
            return dict(p2pId="IBM")
        if name == "getBlock":
            return dict(block=self.blocks[args["hash"]])
        if name == "getBlockDagInfo":
            return dict(sink=self.tip)
        if name == "getVirtualChainFromBlock":
            if args["startHash"] == self.before:
                return dict(addedChainBlockHashes=[self.accepting, self.child, self.tip], removedChainBlockHashes=[],
                            acceptedTransactionIds=[dict(acceptingBlockHash=self.accepting,
                                                         acceptedTransactionIds=self.accepted_ids)])
            ids = [t["verboseData"]["transactionId"] for t in self.blocks[args["startHash"]]["transactions"]]
            return dict(addedChainBlockHashes=[self.tip], removedChainBlockHashes=[],
                        acceptedTransactionIds=[dict(acceptingBlockHash=self.tip, acceptedTransactionIds=ids)])
        self.fail(name)

    def observe(self):
        sample = dict(checkpoint=dict(block=self.tip, parent=self.parent, parentDaa=32100,
                                      palwCommitment="66"*64, daa=32101),
                      nodes=[dict(peer=h, sink=self.tip, virtualDaa=32102) for h in UNITS])
        pair = dict(releaseDaa=36160, ownerSignaturesIndependentlyVerified=True, matchedSeats=4, enrollmentId=self.eid,
                    consentId=self.cid, manifestSha256=c.SERVICE_MANIFEST)
        return dict(before=sample, after=deepcopy(sample), matchingPeers=4, matchedServices=4,
                    history=dict(phase="registered", registrationDaa=32069, serviceEnd=36096, pair=pair, registrationBlock=self.reg),
                    serviceObservations={u: dict(unit=u, activationDaa=32000, service=dict(peer=h, importEpoch=1),
                                                genesis=c.TESTNET12_GENESIS, params="a1"*32, schedule="a2"*32)
                                         for h, u in UNITS.items()})

    def native(self, command, *, stdin, check, stdout):
        request = m.document(Path(command[-3]).read_bytes())
        self.native_calls.append(command[1])
        if self.fault == "partial":
            raise OSError("interrupted")
        deadline = request.get("deadlineExclusive", 32120)
        result = dict(point=self.parent, selectedParent=self.parent, reviewDaa=32101, deadlineExclusive=deadline)
        if "fees" in request:
            candidate = c.pinned_candidate(self.candidate)
            disclosure = bytes.fromhex(candidate["programDisclosureHex"])
            ref = sha3_512(b"MISAKA/MAD2/registered-hex64/v1"+bytes.fromhex(c.CLASS+c.INVENTORY+c.CONTAINER)+disclosure).hexdigest()
            self.opening = dict(artifactRoot=c.INVENTORY, registrationRef=ref, descriptor=candidate["descriptor"],
                                kernelContract="75"*64, generation=1)
            terms = bytes.fromhex(request["proposalId"]+c.CLASS+c.INVENTORY+ref+c.CONTAINER+"ffff"+"00"*(37*64)
                                  +candidate["descriptor"]+"75"*64+"00"+self.authority["policy"])+struct.pack("<QQQ", 1, 1, deadline)
            commitment = sha3_512(b"MISAKA/private/MAD2/MODEL_ADMISSION/proposal/v2"+bytes.fromhex(
                self.reg+self.authority["rosterMarker"])+terms).hexdigest()
            payloads = [c.TAGS["proposal"]+terms, c.TAGS["disclosure"]+disclosure]
            fees = request["fees"]
            result.update(proposalId=request["proposalId"], descriptor=candidate["descriptor"], generation=1,
                          commitment=commitment)
        else:
            marker, payload = m.verify_quorum(self.manifest.read_bytes(), request)
            payloads = [bytes.fromhex(payload)]
            fees = [request["operation"]["funding"]]
            result.update(anchor=request["anchor"], commitment=request["expectedCommitment"], yes=request["yes"],
                          decisionMarker=marker)
        self.seeds.extend(f["payer_seed"] for f in fees)
        result["transactions"] = [tx(c.point(f["point"]), f["output"]["value"]-f["fee_cap"], p)
                                  for f, p in zip(fees, payloads, strict=True)]
        ids = [m.transaction_hash(t, identifier=True) for t in result["transactions"]]
        if "fees" in request:
            self.pid, self.did = result["transactionIds"] = ids
            if self.fault == "bad-native-id":
                result["transactionIds"][0] = "fe"*64
        else:
            result["transactionId"], = ids
        dest = Path(command[-1])
        m.retained(dest, m.canonical(dict(genesis=c.TESTNET12_GENESIS, pinned_block=self.tip,
                                         source_parent=self.parent, transactions=result["transactions"])))
        stdout.write(m.canonical(result))
        if self.fault == "spent":
            self.coins.pop(m.BINDING+":0")

    def transport(self, host, service, action, raw):
        self.assertEqual((host, action), ("IBM", "model-fees"))
        with self.assertRaises(BlockingIOError), budget.fee_writer(self.db, preparing=True):
            self.fail("second writer")
        args = SimpleNamespace(db=None, parent=self.parent, header="66"*64, manifest=self.manifest, candidate=self.candidate)
        with TemporaryDirectory(dir=self.root) as work:
            reply = m.issue(args, self.rpc, m.document(raw), Path(work), expected=service, verify=lambda: None)
        if self.fault == "lost":
            raise TimeoutError
        if self.fault in ("modified", "signature", "mass", "ids", "unsigned"):
            data = m.document(reply)
            result = data["packet"]
            if self.fault == "unsigned":
                return m.canonical(result)
            tx = result["transactions"][-1] if "transactions" in result else result["transaction"]
            if self.fault == "modified":
                tx["payload"] += "00"
            elif self.fault == "signature":
                tx["inputs"][0]["signatureScript"] = "02"
            elif self.fault == "mass":
                tx["mass"] += 1
            elif "transactionIds" in result:
                result["transactionIds"].reverse()
            else:
                result["transactionId"] = "fe"*64
            return m.canonical(data)
        return reply

    def reserve(self, stage="proposal"):
        return m.reserve(SimpleNamespace(db=self.db, candidate=self.candidate), stage, self.terms, self.binding_block, self.accepting,
                         rpc=self.rpc, observe=self.observe, invoke=self.transport)

    def test_intent_survives_transport_loss_before_issuer(self):
        path = self.db.with_name(self.db.name+".first-model-proposal.payment.json")
        def disconnect(host, expected, action, raw):
            self.assertNotIn("recoverOnly",m.document(raw))
            intent = m.read_record(path)
            self.assertEqual(intent["operation"]["terms"],self.terms)
            self.assertEqual([v["outpoint"] for v in intent["sources"]],[m.BINDING+":0",self.eid+":0"])
            self.assertEqual([v["cap"] for v in intent["sources"]],[m.LIMITS["proposal"],m.LIMITS["disclosure"]])
            self.assertNotIn(m.PAYER,path.read_text())
            raise TimeoutError
        with patch.object(self,"transport",side_effect=disconnect):
            self.assertRaises(TimeoutError,self.reserve)
        self.assertRaisesRegex(ValueError,"recovery cannot sign",self.reserve)
        self.assertFalse(self.native_calls)
        self.assertFalse((self.base/"first-model-proposal").exists())

    def test_uncertain_vote_never_recreates_lost_issuer_journal(self):
        self.open_vote(self.reserve())
        self.fault = "lost"
        self.assertRaises(TimeoutError,self.reserve,"vote")
        root = self.base/"first-model-vote"
        root.rename(self.base/"kept-vote")
        self.fault = None
        self.assertRaisesRegex(ValueError,"recovery cannot sign",self.reserve,"vote")
        self.assertFalse(root.exists())
        self.assertEqual(len(self.native_calls),2)
        self.assertRaises(ValueError,budget.lookup,self.db,"vote")

    def test_intent_change_during_signing_stops_reservation(self):
        path = self.db.with_name(self.db.name+".first-model-proposal.payment.json")
        transport = self.transport
        def changed(*args):
            result = transport(*args)
            old = m.read_record(path)
            old["sources"][0]["cap"] += 1
            path.write_bytes(m.canonical(old))
            return result
        with patch.object(self,"transport",side_effect=changed):
            self.assertRaisesRegex(ValueError,"different model signing intent",self.reserve)
        with patch.object(self,"transport") as invoke:
            self.assertRaisesRegex(ValueError,"different model signing intent",self.reserve)
            invoke.assert_not_called()
        self.assertRaises(ValueError,budget.lookup,self.db,"proposal")

    def test_wrong_cli_id_is_not_verified_or_reserved(self):
        self.fault = "bad-native-id"
        self.assertRaisesRegex(ValueError, "different model transaction ID", self.reserve)
        self.assertFalse((self.base/"first-model-proposal"/"verified.json").exists())
        for name in ("proposal", "disclosure"):
            self.assertRaises(ValueError, budget.lookup, self.db, name)

    def test_controller_checks_order_and_signed_bytes_before_reserving(self):
        for stage in ("proposal", "vote"):
            for fault, reason in (("ids", "transaction ID"), ("mass", "changed in transit"),
                                  ("signature", "changed in transit"), ("unsigned", "invalid model fee reply")):
                with self.subTest(stage=stage, fault=fault):
                    self.fault = fault
                    self.assertRaisesRegex(ValueError, reason, self.reserve, stage)
                    self.assertRaises(ValueError, budget.lookup, self.db, stage)
                    if stage == "proposal":
                        self.assertRaises(ValueError, budget.lookup, self.db, "disclosure")
            self.fault = None
            packet = self.reserve(stage)
            if stage == "proposal":
                self.open_vote(packet)
        self.assertEqual(len(self.native_calls), 2)

    def test_full_assembly_with_two_lost_responses(self):
        self.fault = "lost"
        self.assertRaises(TimeoutError, self.reserve)
        self.fault = "modified"
        self.assertRaises(ValueError, self.reserve)
        self.assertRaises(ValueError, budget.lookup, self.db, "proposal")
        self.fault = None
        proposal = self.reserve()
        self.assertRaisesRegex(ValueError, "already reserved", self.reserve)
        self.assertEqual(budget.heartbeat_packet(self.db, "proposal")["transactions"], proposal["transactions"])
        self.open_vote(proposal)
        self.fault = "lost"
        self.assertRaises(TimeoutError, self.reserve, "vote")
        self.fault = None
        vote = self.reserve("vote")
        self.assertEqual(len(self.native_calls), 2)
        self.assertEqual(self.seeds, [m.PAYER]*3)
        self.assertEqual(budget.heartbeat_packet(self.db, "vote")["transaction"], vote["transaction"])
        self.assertEqual(sum(budget.lookup(self.db, stage)["fee"] for stage in m.LIMITS), budget.TOTAL)
        self.assertEqual([budget.lookup(self.db, stage)["outpoint"] for stage in ("proposal", "disclosure", "vote")],
                         [v+":0" for v in (m.BINDING, self.eid, self.pid)])

    def test_no_resigning_after_interruption(self):
        self.fault = "partial"
        self.assertRaises(OSError, self.reserve)
        self.fault = None
        self.assertRaises(FileNotFoundError, self.reserve)
        self.assertEqual(len(self.native_calls), 1)

    def test_unspent_change_required_through_completion(self):
        self.fault = "spent"
        self.assertRaises(ValueError, self.reserve)
        self.assertRaises(ValueError, budget.lookup, self.db, "proposal")
        self.assertRaises(ValueError, self.reserve)
        self.assertEqual(len(self.native_calls), 1)

    def test_original_intent_and_outputs_cannot_be_replaced(self):
        self.fault = "lost"
        self.assertRaises(TimeoutError, self.reserve)
        self.fault = None
        with patch.dict(self.terms, proposalId="54"*64):
            self.assertRaisesRegex(ValueError, "different model signing intent", self.reserve)
        (self.base/"first-model-proposal"/"packet.json").write_bytes(b"{}")
        self.assertRaisesRegex(ValueError, "changed after signing", self.reserve)
        self.assertEqual(len(self.native_calls), 1)

    def test_no_unauthorized_terms_or_wrong_ancestry(self):
        with patch.dict(self.terms, fees=[]):
            self.assertRaises(ValueError, self.reserve)
        with patch.dict(self.terms, deadlineExclusive=32102):
            self.assertRaises(ValueError, self.reserve)
        self.blocks[self.binding_block]["transactions"][0]["outputs"][0]["value"] += 1
        self.assertRaises(ValueError, self.reserve)
        self.assertFalse(self.native_calls)

    def test_changed_tip_preserves_original_point_and_rejects_reorg(self):
        self.fault = "lost"
        self.assertRaises(TimeoutError, self.reserve)
        self.fault = None
        original, parent = self.tip, self.parent
        self.add_block(original, parent, [], [])
        self.blocks[original]["header"]["daaScore"] = 32101
        self.parent, self.tip = original, "36"*64
        with patch.dict(self.blocks[original]["verboseData"], isChainBlock=False):
            self.assertRaisesRegex(ValueError, "no longer selected", self.reserve)
        proposal = self.reserve()
        self.assertEqual((proposal["templateParent"], proposal["selectedParent"]), (original, parent))
        self.assertEqual(len(self.native_calls), 1)

    def test_merge_carrier_requires_unique_selected_acceptance(self):
        selected = self.blocks[self.accepting]["verboseData"]
        with patch.dict(selected, isChainBlock=False):
            self.assertRaisesRegex(ValueError, "binding acceptance", self.reserve)
        with patch.dict(selected, mergeSetRedsHashes=[]):
            self.assertRaisesRegex(ValueError, "mergeset", self.reserve)
        for ids in ([], [m.BINDING, m.BINDING]):
            with patch.object(self, "accepted_ids", ids):
                self.assertRaisesRegex(ValueError, "accepted exactly once", self.reserve)
        with patch.dict(self.blocks[self.child]["verboseData"], selectedParentHash=self.before):
            self.assertRaisesRegex(ValueError, "wrong child", self.reserve)
        self.assertFalse(self.native_calls)

    def test_recovery_rejects_a_substituted_journal_directory(self):
        self.fault = "lost"
        self.assertRaises(TimeoutError, self.reserve)
        self.fault = None
        root = self.base/"first-model-proposal"
        root.rename(self.root/"outside")
        root.symlink_to(self.root/"outside", target_is_directory=True)
        self.assertRaisesRegex(ValueError, "unsafe MAD2 custody", self.reserve)
        self.assertEqual(len(self.native_calls), 1)

    def test_no_signing_for_another_candidate_or_unconfirmed_change(self):
        wrong = self.root/"candidate.json"
        wrong.write_bytes(self.candidate.read_bytes()+b" ")
        with patch.object(self, "candidate", wrong):
            self.assertRaisesRegex(ValueError, "different approved", self.reserve)
        for key in (m.BINDING+":0", self.eid+":0"):
            with patch.dict(self.coins[key], isCoinbase=True):
                self.assertRaisesRegex(ValueError, "incorrect model change", self.reserve)
            with patch.dict(self.coins[key], blockDaaScore=32100):
                self.assertRaisesRegex(ValueError, "fee input confirmation", self.reserve)
        self.assertFalse(self.native_calls)

    def test_term_overrun_stops_before_any_fee_request(self):
        with patch.object(self, "transport") as transport, patch.dict(self.terms, deadlineExclusive=36097):
            self.assertRaisesRegex(ValueError, "first service term", self.reserve)
            transport.assert_not_called()
        self.assertFalse((self.base/"first-model-proposal").exists())
        self.assertFalse(self.native_calls)

    def accept_proposal(self, proposal):
        self.add_block("b1"*64, self.tip, proposal["transactionIds"], proposal["transactions"])
        self.parent, self.tip = "b1"*64, "b2"*64
        self.model.update(latestEvidenceUntilExclusive=32184, pendingAdmissionAuthority=self.frozen, pendingAdmissionOpening=self.opening,
                          latestProposal=dict(state="VOTING", anchor=self.parent, generation=1, deadlineExclusive=32120))

    def open_vote(self, proposal, yes=True):
        self.accept_proposal(proposal)
        digest = message(proposal["commitment"], self.parent, yes)
        votes = [dict(slot=i, signatureHex=self.keys[i].sign(digest, SIGN).hex()) for i in (0, 2, 3)]
        self.terms = dict(anchor=self.parent, expectedCommitment=proposal["commitment"], yes=yes,
                          operation=dict(action="assemble", votes=votes))

    def simulate_decision(self, yes=True):
        proposal = self.reserve()
        self.open_vote(proposal, yes)
        vote = self.reserve("vote")
        self.accept_decision(proposal, vote, yes)

    def accept_decision(self, proposal, vote, yes):
        self.enterContext(patch.object(decision, "SERVICE_SEATS", self.manifest))
        anchor, child = self.parent, self.tip
        self.parent, self.tip = "b3"*64, "b4"*64
        self.add_block(self.parent, child, [vote["transactionId"]], [vote["transaction"]])
        self.blocks[anchor]["header"]["daaScore"] = 32099
        self.blocks[self.parent]["header"]["daaScore"] = 32100
        self.model["latestProposal"].update(state="BFT_APPROVED" if yes else "REJECTED_BY_VOTE", decisionBlock=self.parent)
        receipt = dict(block=self.parent, anchor=anchor, marker=vote["decisionMarker"], authority=self.frozen,
                       yes=yes, opening=self.opening)
        self.model.update(pendingAdmissionAuthority=None, pendingAdmissionOpening=None,
                          registeredTirInventoryRoot=c.INVENTORY, containerBinding=dict(containerRoot=c.CONTAINER, boundDaa=31891),
                          latestDecision=receipt, latestProposalConflictingQuorums=None, authorized=yes,
                          miningAuthorized=yes, marketExists=yes, marketMigrationPending=False, marketMigrationWaitingClaim=None,
                          selectedEpochAllocation=None, selectedAllocationEpoch=18, nextAllocationBoundaryDaa=33000, burnPaused=False)
        for key, value in receipt.items():
            self.model["effectiveAdmission"+key.title()] = value if yes else None
        self.views = [dict(kind="palwMad2Admission", authorityEnrolled=True, authority=self.frozen,
                           commonAdmissionActive=True, selectedBlock=self.tip, selectedDaa=32101, nowDaa=32102,
                           model=deepcopy(self.model)) for _ in range(4)]
        self.identities = list(UNITS)
        self.enterContext(patch.object(c, "selected_admission", side_effect=lambda rpc: (self.tip, self.views[rpc.slot])))
        self.chain = ["18"*64, proposal["templateParent"], anchor, child, self.parent, self.tip]
        self.paths = {anchor: [child, self.parent, self.tip], self.parent: [self.tip]}

        def call(i, name, args=None):
            if name == "getInfo":
                return dict(p2pId=self.identities[i])
            if name == "getPalwFenceSchedule":
                return dict(available=True, found=True, nowDaa=32102, viewJson=m.canonical(self.views[i]).decode())
            if name == "getVirtualChainFromBlock":
                start = args["startHash"]
                if start == self.reg:
                    return dict(addedChainBlockHashes=self.chain, removedChainBlockHashes=[])
                ids = [t["verboseData"]["transactionId"] for t in self.blocks[start]["transactions"]]
                path = self.paths[start]
                return dict(addedChainBlockHashes=path, removedChainBlockHashes=[], acceptedTransactionIds=[
                    dict(acceptingBlockHash=path[0], acceptedTransactionIds=ids)])
            return self.call(name, args)

        self.readers = [SimpleNamespace(slot=n, call=lambda *args, i=n: call(i, *args)) for n in range(4)]

    def observed(self):
        result = self.observe()
        result["history"]["pair"]["acceptedAt"] = "18"*64
        result["models"] = {c.CLASS: model_status(self.readers[0], c.CLASS, result["before"]["checkpoint"], 32102)[1]}
        return result

    def audit(self, observe=None):
        return decision.collect(SimpleNamespace(db=self.db, candidate=self.candidate),
                                self.readers, observe=observe or self.observed)

    def test_yes_during_migration_does_not_imply_a_live_market(self):
        self.simulate_decision()
        for row in self.views:
            row["model"].update(marketExists=False, marketMigrationPending=True, marketMigrationWaitingClaim="34"*64)
        result = self.audit()
        self.assertTrue(result["candidateMiningAuthorized"])
        self.assertFalse(result["marketExists"])
        self.assertEqual(result["marketMigrationWaitingClaim"], "34"*64)
        for change in (dict(marketExists=True), dict(marketMigrationPending=False)):
            with patch.dict(self.views[0]["model"], change), self.assertRaisesRegex(ValueError, "contradictory_market_migration"):
                self.audit()

    def test_four_receipts_and_authorization_are_distinct(self):
        self.simulate_decision()
        receipt = self.audit()
        self.assertTrue(receipt["yes"] and receipt["candidateMiningAuthorized"])
        self.assertEqual(receipt["slots"], [0, 2, 3])
        self.assertEqual(receipt["evidenceUntilExclusive"], 32184)
        self.assertEqual(receipt["matchingPeers"], 4)
        self.assertIsNone(receipt["allocation"])
        for row in self.views:
            row["model"].update(miningAuthorized=False)
        self.assertTrue(self.audit()["authorized"])
        self.assertFalse(self.audit()["candidateMiningAuthorized"])
        for row in self.views:
            row["model"].update(stopped=True, authorized=False)
        self.assertTrue(self.audit()["yes"])
        self.assertFalse(self.audit()["candidateMiningAuthorized"])
        self.assertEqual(len(self.native_calls), 2)

    def test_four_no_receipts_never_authorize_the_candidate(self):
        self.simulate_decision(False)
        receipt = self.audit()
        self.assertFalse(receipt["yes"] or receipt["candidateMiningAuthorized"])

    def test_decision_mixed_committee_view_or_changed_process(self):
        self.simulate_decision()
        with patch.dict(self.views[-1]["model"]["latestDecision"], marker=self.tip):
            self.assertRaisesRegex(ValueError, "model view", self.audit)
        samples = [self.observed(), self.observed()]
        samples[1]["serviceObservations"][UNITS["IBM"]]["service"]["importEpoch"] = 3
        self.assertRaisesRegex(ValueError, "changed service", self.audit, iter(samples).__next__)
        self.identities[-1] = self.identities[0]
        self.assertRaisesRegex(ValueError, "different decision readers", self.audit)

    def test_vote_origin_and_conflicting_quorums(self):
        self.simulate_decision()
        for name, value in (("latestEvidenceUntilExclusive", 32185), ("latestProposalConflictingQuorums",
                             dict(yesBlock=self.parent, noBlock=self.tip)), ("effectiveAdmissionBlock", self.tip)):
            old = [r["model"][name] for r in self.views]
            for r in self.views:
                r["model"][name] = value
            with self.subTest(name=name), self.assertRaises(ValueError):
                self.audit()
            for r, val in zip(self.views, old):
                r["model"][name] = val
        vote = budget.lookup_packet(self.db, "vote")
        wire = bytearray.fromhex(vote["transaction"]["payload"])
        wire[-1] ^= 1
        vote["transaction"]["payload"] = wire.hex()
        self.assertRaises(ValueError, decision.authenticated_slots, self.manifest.read_bytes(), vote)
        with patch.dict(self.blocks[self.parent]["transactions"][0], payload=wire.hex()):
            self.assertRaisesRegex(ValueError, "signed transaction", self.audit)

    def test_decision_path_must_extend_actual_registration(self):
        self.simulate_decision()
        for index in range(len(self.chain)):
            path = list(self.chain)
            if index == 1:
                path[1] = path[-1]
            else:
                path[index] = "19"*64
            with patch.object(self, "chain", path), self.subTest(index=index), self.assertRaises(ValueError):
                self.audit()
        self.assertTrue(self.audit()["candidateMiningAuthorized"])
