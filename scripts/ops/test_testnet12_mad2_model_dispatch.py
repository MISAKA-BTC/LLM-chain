"""Two separate temporary journals, simulated peers and CLI, isolated voting keys."""
from pathlib import Path
from types import SimpleNamespace
from unittest import TestCase, skipUnless
from unittest.mock import patch

import smol_fee_budget as budget
import test_testnet12_mad2_model_fees as fixture
import testnet12_mad2_issuer as issuer
import testnet12_mad2_model_dispatch as d
import testnet12_mad2_model_receipt as receipt_reader
from testnet12_mad2_model_dispatch import first, m, canonical, document


@skipUnless(fixture.MLDSA87PrivateKey, "requires isolated ML-DSA-87 signing")
class ModelDispatch(TestCase):
    def setUp(self):
        f = self.f = fixture.ModelPayments()
        self.addCleanup(f.doCleanups)
        f.setUp()
        self.packet = f.base/"first"/"heartbeat.json"
        self.enterContext(patch.object(first, "PACKET", self.packet))
        self.packet.parent.mkdir(mode=0o700)
        first.exclusive(f.base/".first-fee.lock", {})
        self.enrollment = budget.heartbeat_packet(f.db, "enrollment")
        first.exclusive(self.packet, self.enrollment)
        self.pointer = self.packet.with_suffix(".submitted-child")
        self.pointer.write_bytes(bytes.fromhex(self.enrollment["pinned_block"]+f.reg))
        self.hashes = [first.transaction_hash(t) for t in self.enrollment["transactions"]]
        intent = dict(version=1, importEpoch=1, child=f.reg,
                      packetBlake2b=d.blake2b(self.packet.read_bytes()).hexdigest(),
                      enrollment=dict(transactionIds=[f.eid, f.cid], transactionHashes=self.hashes,
                          parent=self.enrollment["pinned_block"], reviewedParent=self.enrollment["source_parent"],
                          stageId="59"*64, marker=f.authority["rosterMarker"], deadlineExclusive=36096,
                          feeInputs=[tx["inputs"][0]["previousOutpoint"] for tx in self.enrollment["transactions"]]))
        self.native = self.packet.parent/first.SUBMIT
        first.exclusive(self.native, intent)
        self.intent = d.digest(intent)
        first.exclusive(f.base/first.DISPATCH, dict(request=dict(packetBlake2b=intent["packetBlake2b"], importEpoch=1),
                                                   transactionHashes=self.hashes))
        first.exclusive(f.db.with_name(f.db.name+".first-native.json"), intent)
        f.rpc.close = lambda: None
        self.enterContext(patch.object(issuer, "MANIFEST", f.manifest))
        self.enterContext(patch.object(issuer, "CANDIDATE", f.candidate))
        self.enterContext(patch.object(issuer.bundle.launch, "check_file"))
        self.custody = self.enterContext(patch.object(issuer, "custody"))
        self.enterContext(patch.object(m.c, "WsRpc", return_value=f.rpc))
        self.enterContext(patch.object(m.c, "synced_dag_info", side_effect=lambda rpc: dict(
            sink=f.tip, network="testnet-12", virtualParentHashes=[f.tip], virtualDaaScore=32102)))
        self.enterContext(patch.object(issuer, "pinned_carriage",
                                       side_effect=lambda *a: dict(parent=f.parent, root="66"*64)))
        self.enterContext(patch.object(issuer.bundle, "inspect", side_effect=lambda *a: self.service()))
        self.enterContext(patch.object(first, "identity", side_effect=lambda rpc: dict(
            peer="IBM", importEpoch=1, **{k:self.service()[k] for k in d.gate.IDENTITY})))
        self.enterContext(patch.object(first, "selected", side_effect=self.selected))
        self.template = self.enterContext(patch.object(first, "template", return_value=dict(daa=32102)))
        self.calls = []

    def selected(self, rpc, block):
        f = self.f
        if block == f.tip:
            return dict(parent=f.parent, daa=32101, palwCommitment="66"*64)
        return dict(parent=f.blocks[block]["verboseData"]["selectedParentHash"])

    def service(self):
        return dict(unit=issuer.UNITS["IBM"], activationDaa=32000, service=dict(peer="IBM", importEpoch=1),
                    genesis=m.c.TESTNET12_GENESIS, params="a1"*32, schedule="a2"*32,
                    profileSha256="32"*32, sourceCommit=first.bundle.SOURCE)

    def observe(self):
        row = self.f.observe()
        row["serviceObservations"][issuer.UNITS["IBM"]] = self.service()
        row["history"]["pair"].update(transactionHashes=self.hashes, submission=dict(
            intentSha256=self.intent, virtualDaa=32102, feeInputsAbsent=True, resendAuthorized=False))
        return dict(row, models={m.c.CLASS: self.f.model})

    def invoke(self, host, expected, action, raw):
        self.calls.append((host, expected, action, raw))
        with self.assertRaises(BlockingIOError), budget.fee_writer(self.f.db, preparing=True):
            self.fail("lost controller lock")
        return self.execute(host, expected, action, raw)

    def execute(self, host, expected, action, raw):
        pins = dict(prior={}, release={}, launcher="", preview="")
        return issuer.execute(host, pins, expected, action, raw)

    def publish(self, stage="proposal", **overrides):
        f = self.f
        f.blocks[f.tip] = dict(header=dict(palwStateRoot="66"*64))
        return d.publish(SimpleNamespace(db=f.db, candidate=f.candidate), stage, f.terms, f.binding_block,
                         f.accepting, rpc=f.rpc, observe=overrides.get("observe", self.observe),
                         invoke=overrides.get("invoke", self.invoke))

    def setup_controller(self):
        f = self.f
        self.args = SimpleNamespace(db=f.db, candidate=f.candidate)
        self.choice = f.db.with_name(f.db.name+".first-model-ballot.json")
        self.enterContext(patch.object(d.ballots, "SERVICE_SEATS", f.manifest))
        self.enterContext(patch.object(d.ballots, "ROOT", f.root))
        self.voted = []
        self.fail_slot = None
        self.readers = []
        for i, host in enumerate(issuer.HOSTS):
            key = f.root/f"seat{i}-fixture.secret.json"
            key.write_bytes(b"fixture")
            key.chmod(0o600)
            def call(name, args=None, who=host):
                if name == "getInfo":
                    return dict(p2pId=who)
                return f.call(name, args)
            self.readers.append(SimpleNamespace(call=call))

        def native(cmd, **kwargs):
            slot = int(cmd[cmd.index("--slot")+1])
            anchor = cmd[cmd.index("--anchor")+1]
            commit = cmd[cmd.index("--commitment")+1]
            yes = cmd[cmd.index("--decision")+1] == "yes"
            intent = m.read_record(self.choice)
            self.assertIn(slot, intent["slots"])
            self.assertEqual((anchor, commit, yes), (intent["anchor"], intent["commitment"], intent["yes"]))
            journal = d.ballots.journal_path(f.authority["rosterMarker"], 1, slot)
            signature = journal.with_suffix(".sig")
            message = d.ballots.message(commit, anchor, yes)
            if not journal.exists():
                self.voted.append(slot)
                m.retained(journal, message)
                m.retained(signature, f.keys[slot].sign(message, d.ballots.SIGN))
            if self.fail_slot == slot:
                raise TimeoutError
            return canonical(dict(slot=slot, signatureHex=signature.read_bytes().hex()))

        self.enterContext(patch.object(d.ballots.subprocess, "check_output", side_effect=native))
        self.enterContext(patch.object(issuer.bundle, "inspect", side_effect=lambda unit, *args:
                                      self.full_view()["serviceObservations"][unit]))

    def full_view(self):
        row = self.observe()
        for service in row["serviceObservations"].values():
            service["sourceCommit"] = first.bundle.SOURCE
            service["service"]["importEpoch"] = 1
            service["profileSha256"] = "32"*32
        for node in row["before"]["nodes"] + row["after"]["nodes"]:
            node["importEpoch"] = 1
        return row

    def advance(self, stage, **kwargs):
        f = self.f
        f.blocks[f.tip] = dict(header=dict(palwStateRoot="66"*64))
        return d.advance(self.args, stage, f.binding_block, f.accepting, rpc=f.rpc, invoke=self.invoke,
                         observe=kwargs.pop("observe", self.full_view), **kwargs)

    def pending(self):
        self.setup_controller()
        f = self.f
        result = self.advance("proposal", proposal_terms=f.terms)
        self.assertTrue(result["inboxInstalled"])
        self.assertFalse(result["submissionConfirmed"] or result["acceptanceConfirmed"])
        self.assertFalse(self.choice.exists() or self.voted)
        self.proposal = budget.lookup_packet(f.db, "proposal")
        f.accept_proposal(self.proposal)
        self.pointer.write_bytes(bytes.fromhex(self.proposal["templateParent"]+f.parent))

    def vote(self, yes=True, slots=(0, 2, 3), **kwargs):
        return self.advance("vote", peers=self.readers, slots=slots, yes=yes, **kwargs)

    def first_view(self):
        live = self.full_view()
        live["currentAuthority"] = self.f.frozen
        live["models"] = {m.c.CLASS:dict(modelViewSha256=d.model_digest(self.f.model))}
        return live

    def init_first(self):
        self.setup_controller()
        f = self.f
        f.model.update(authorized=False,miningAuthorized=False,burnPaused=False,latestDecision=None,
                       latestProposal=None,pendingAdmissionAuthority=None,effectiveAdmissionYes=None)
        self.enterContext(patch.object(m.c,"selected_admission",side_effect=lambda rpc:(f.tip,dict(
            authority=f.frozen,model=f.model,selectedDaa=32101,nowDaa=32102,commonAdmissionActive=True))))

    def test_unresolved_registration_blocks_first_proposal_before_payment(self):
        self.setup_controller()
        f = self.f
        tmp = self.pointer.with_suffix(".submitted-child.tmp")
        original = self.pointer.read_bytes()
        for case in ("wrong child", "pending", "partial", "unrelated parent"):
            self.pointer.write_bytes(original)
            if case == "pending":
                tmp.write_bytes(b"interrupted")
            elif case == "partial":
                self.pointer.write_bytes(b"incomplete")
            elif case == "unrelated parent":
                self.pointer.write_bytes(bytes(64)+original[64:])
            else:
                self.pointer.write_bytes(original[:64]+bytes(64))
            self.assertRaises(ValueError, self.advance, "proposal", proposal_terms=f.terms)
            self.assertFalse(f.db.with_name(f.db.name+".first-model-proposal.payment.json").exists())
            self.assertFalse(f.native_calls or self.voted or (f.base/"first-model-proposal").exists())
            self.assertEqual(m.read_record(self.packet), self.enrollment)
            if case == "pending":
                self.assertEqual(tmp.read_bytes(), b"interrupted")
                tmp.unlink()
        self.assertEqual([c[2] for c in self.calls], ["model-prior"]*4)
        self.custody.assert_not_called()

    def test_missing_proposal_pointer_stops_before_ballot_or_payment(self):
        self.pending()
        f = self.f
        self.pointer.write_bytes(bytes.fromhex(self.enrollment["pinned_block"]+f.reg))
        self.assertRaisesRegex(ValueError, "previous heartbeat child", self.vote)
        self.assertFalse(self.voted or self.choice.exists())
        self.assertFalse(f.db.with_name(f.db.name+".first-model-vote.payment.json").exists())
        self.assertEqual(len(f.native_calls), 1)
        self.assertEqual(self.calls[-1][2], "model-prior")

    def test_template_changes_while_checking_proposal_predecessor(self):
        self.setup_controller()
        original = self.invoke

        def changed(host, expected, action, raw):
            reply = original(host, expected, action, raw)
            if action == "model-prior":
                self.template.return_value = dict(daa=32102, heartbeat="changed")
            return reply

        self.invoke = changed
        self.assertRaisesRegex(ValueError, "changed heartbeat template", self.advance, "proposal", proposal_terms=self.f.terms)
        self.assertEqual([c[2] for c in self.calls], ["model-prior"])
        self.assertFalse(self.f.db.with_name(self.f.db.name+".first-model-proposal.payment.json").exists())
        self.assertFalse(self.f.native_calls)

    def test_late_pointer_change_prevents_issuer_payment(self):
        self.setup_controller()
        f = self.f
        original = self.invoke

        def changed(host, expected, action, raw):
            reply = original(host, expected, action, raw)
            if action == "model-prior":
                self.pointer.write_bytes(bytes(128))
            return reply

        self.invoke = changed
        self.assertRaisesRegex(ValueError, "previous heartbeat child", self.advance, "proposal", proposal_terms=f.terms)
        self.assertEqual([c[2] for c in self.calls], ["model-prior", "model-fees"])
        self.assertTrue(f.db.with_name(f.db.name+".first-model-proposal.payment.json").exists())
        self.assertFalse(f.native_calls or (f.base/"first-model-proposal").exists())
        self.assertEqual(self.pointer.read_bytes(), bytes(128))

    def test_original_native_bytes_must_survive_between_review_and_signing(self):
        self.setup_controller()
        f = self.f
        original = self.invoke

        def changed(host, expected, action, raw):
            reply = original(host, expected, action, raw)
            if action == "model-prior":
                self.native.write_bytes(self.native.read_bytes()+b" ")
            return reply

        self.invoke = changed
        self.assertRaisesRegex(ValueError, "changed model predecessor", self.advance, "proposal", proposal_terms=f.terms)
        self.assertFalse(f.native_calls or (f.base/"first-model-proposal").exists())

    def test_predecessor_response_bound_to_exact_request(self):
        self.setup_controller()
        f = self.f
        original = self.invoke

        def changed(host, expected, action, raw):
            reply = original(host, expected, action, raw)
            return canonical(dict(document(reply), priorSha256="ab"*32))

        self.invoke = changed
        self.assertRaisesRegex(ValueError, "predecessor receipt", self.advance, "proposal", proposal_terms=f.terms)
        self.assertFalse(f.native_calls or self.voted)
        self.assertEqual([c[2] for c in self.calls], ["model-prior"])
        self.custody.assert_not_called()

    def test_template_changed_during_fee_review_leaves_no_payment_intent(self):
        self.setup_controller()
        self.template.side_effect = [dict(daa=32102, heartbeat="a"), dict(daa=32102, heartbeat="b")]
        self.assertRaisesRegex(ValueError, "changed heartbeat template before model payment",
                               self.advance, "proposal", proposal_terms=self.f.terms)
        self.assertFalse(self.f.db.with_name(self.f.db.name+".first-model-proposal.payment.json").exists())
        self.assertFalse(self.calls or self.f.native_calls)

    def test_issuer_conflict_preserves_controller_intent_without_signing(self):
        self.setup_controller()
        f = self.f
        self.template.side_effect = [dict(daa=32102)] * 3 + [ValueError("heartbeat fee input conflict")]
        self.assertRaisesRegex(ValueError, "input conflict", self.advance, "proposal", proposal_terms=f.terms)
        self.assertTrue(f.db.with_name(f.db.name+".first-model-proposal.payment.json").exists())
        self.assertFalse((f.base/"first-model-proposal").exists() or f.native_calls)
        self.assertEqual(m.read_record(self.packet), self.enrollment)
        self.template.side_effect = None
        self.assertRaisesRegex(ValueError, "recovery cannot sign", self.advance, "proposal", proposal_terms=f.terms)
        self.assertFalse(f.native_calls)

    def test_quorum_preserved_when_issuer_template_fills_after_vote(self):
        self.pending()
        self.template.side_effect = [dict(daa=32102)] * 3 + [ValueError("insufficient heartbeat template Mass")]
        self.assertRaisesRegex(ValueError, "template Mass", self.vote)
        self.assertTrue(self.f.db.with_name(self.f.db.name+".first-model-quorum.json").exists())
        self.assertFalse((self.f.base/"first-model-vote").exists())
        self.assertEqual(len(self.f.native_calls), 1)
        self.assertEqual(m.read_record(self.packet), budget.heartbeat_packet(self.f.db, "proposal"))

    def test_busy_template_prevents_first_proposal_payment(self):
        self.init_first()
        self.template.side_effect = ValueError("competing specialized transaction")
        self.assertRaisesRegex(ValueError, "competing", self.advance, "proposal",
                               proposal_terms=d.FIRST_PROPOSAL, observe=self.first_view)
        self.assertFalse(self.calls or self.f.native_calls or d.record(self.f.db, "proposal").exists())

    def test_changed_ordinary_template_after_votes_preserves_quorum_without_payment(self):
        self.pending()
        self.template.side_effect = [dict(daa=32102, heartbeat="a"), dict(daa=32102, heartbeat="b")]
        self.assertRaisesRegex(ValueError, "changed heartbeat template", self.vote)
        self.assertTrue(self.choice.exists())
        self.assertTrue(self.f.db.with_name(self.f.db.name+".first-model-quorum.json").exists())
        self.assertRaises(ValueError, budget.lookup, self.f.db, "vote")
        self.assertFalse(d.record(self.f.db, "vote").exists())

    def test_busy_template_prevents_ballot_intent(self):
        self.pending()
        self.template.side_effect = ValueError("competing specialized transaction")
        self.assertRaisesRegex(ValueError, "competing", self.vote)
        self.assertFalse(self.voted or self.choice.exists())

    def test_initial_proposal_through_install_has_no_ballot(self):
        self.init_first()
        result = self.advance("proposal",proposal_terms=d.FIRST_PROPOSAL,observe=self.first_view)
        self.assertTrue(result["inboxInstalled"])
        self.assertFalse(self.voted or self.choice.exists())
        packet = budget.lookup_packet(self.f.db,"proposal")
        self.assertEqual(packet["deadlineExclusive"],36096)
        intent = m.read_record(self.f.db.with_name(self.f.db.name+".first-model-proposal.payment.json"))
        self.assertEqual(intent["operation"]["terms"],dict(proposalId=packet["proposalId"],deadlineExclusive=36096))
        self.assertEqual(len(self.f.native_calls),1)

    def test_new_tip_preserves_id_and_deadline(self):
        self.init_first()
        f = self.f
        def terms():
            live = self.first_view()
            enrolled = budget.lookup_packet(f.db,"enrollment")
            point = m.registered_point(live,f.manifest.read_bytes(),enrolled)
            native = d.registration(f.db,live,point,enrolled)
            return d.first_terms(live,point,native,f.rpc)
        original = terms()
        f.tip = "de"*64
        f.model["selectedAllocationEpoch"] = 2
        self.assertEqual(original,terms())
        self.assertFalse(f.native_calls)

    def test_different_initial_authority_or_model_never_contacts_signer(self):
        self.init_first()
        for change in (dict(latestProposal={}),dict(stopped=True),dict(authorized=True),
                       dict(pendingAdmissionAuthority={}),dict(effectiveAdmissionYes=False)):
            with patch.dict(self.f.model,change), self.assertRaises(ValueError):
                self.advance("proposal",proposal_terms=d.FIRST_PROPOSAL,observe=self.first_view)
        for change in (dict(currentAuthority=None),dict(models={m.c.CLASS:dict(modelViewSha256="12"*32)})):
            with self.assertRaises(ValueError):
                self.advance("proposal",proposal_terms=d.FIRST_PROPOSAL,observe=lambda:dict(self.first_view(),**change))
        self.assertFalse(self.calls or self.f.native_calls)

    def test_dispatch_requires_unchanged_payment_record(self):
        f = self.f
        f.reserve()
        path = f.db.with_name(f.db.name+".first-model-proposal.payment.json")
        old = m.read_record(path)
        old["operation"]["deadline"] += 1
        path.write_bytes(canonical(old))
        self.assertRaisesRegex(ValueError,"different model signing intent",self.publish)
        self.assertFalse(self.calls)
        self.assertEqual(m.read_record(self.packet),self.enrollment)

    def test_controller_from_registered_to_decision(self):
        self.pending()
        result = self.vote()
        self.assertTrue(result["inboxInstalled"])
        self.assertFalse(result["acceptanceConfirmed"])
        self.assertEqual(sorted(self.voted), [0, 2, 3])
        vote = budget.lookup_packet(self.f.db, "vote")
        self.assertEqual(m.read_record(self.packet), budget.heartbeat_packet(self.f.db, "vote"))
        self.assertRaisesRegex(ValueError, "dispatch attempted", self.vote)
        self.assertEqual(len(self.f.native_calls), 2)
        self.f.accept_decision(self.proposal, vote, True)
        receipt = self.f.audit()
        self.assertTrue(receipt["candidateMiningAuthorized"])
        self.assertEqual(receipt["matchingPeers"], 4)
        self.assertEqual(receipt["slots"], [0, 2, 3])

    def test_explicit_no_uses_only_selected_seats(self):
        self.pending()
        self.assertTrue(self.vote(False, (0, 1, 3))["inboxInstalled"])
        self.assertEqual(sorted(self.voted), [0, 1, 3])
        vote = budget.lookup_packet(self.f.db, "vote")
        self.assertIs(vote["yes"], False)
        self.f.accept_decision(self.proposal, vote, False)
        self.assertFalse(self.f.audit()["candidateMiningAuthorized"])

    def test_no_implicit_vote_or_changed_signing_point(self):
        self.pending()
        self.assertRaisesRegex(ValueError, "ambiguous", self.advance, "vote", peers=self.readers, slots=(0, 2, 3))

        def moved():
            live = self.full_view()
            if self.voted:
                live["serviceObservations"][issuer.UNITS["seat5"]]["launcherSha256"] = "aa"*32
            return live

        self.assertRaisesRegex(ValueError, "model point changed", self.vote, observe=moved)
        self.assertEqual(sorted(self.voted), [0, 2, 3])
        self.assertEqual(len(self.f.native_calls), 1)
        self.assertRaises(ValueError, budget.lookup, self.f.db, "vote")
        self.assertFalse(d.record(self.f.db, "vote").exists())

    def test_edited_choice_before_payment_never_funds(self):
        self.pending()
        def changed():
            live = self.full_view()
            if len(self.voted) == 3:
                self.choice.write_bytes(canonical(dict(yes=False)))
            return live

        self.assertRaisesRegex(ValueError, "ballot intent", self.vote, observe=changed)
        self.assertEqual(len(self.f.native_calls), 1)
        self.assertFalse(d.record(self.f.db, "vote").exists())

    def test_partial_ballot_no_new_decision_or_replacement(self):
        self.pending()
        self.fail_slot = 2
        self.assertRaises(TimeoutError, self.vote)
        self.assertEqual(len(self.f.native_calls), 1)
        self.assertRaises(ValueError, budget.lookup, self.f.db, "vote")
        self.fail_slot = None
        requests = len(self.calls)
        self.assertRaisesRegex(ValueError, "changed MAD2", self.vote, False)
        self.assertRaisesRegex(ValueError, "changed MAD2", self.vote, slots=(0, 1, 3))
        self.assertEqual(len(self.calls), requests)
        self.assertTrue(self.vote()["inboxInstalled"])
        self.assertEqual(sorted(self.voted), [0, 2, 3])

    def test_missing_host_view_or_spent_change_before_first_vote(self):
        self.pending()
        reader = self.readers[3]
        self.readers[3] = self.readers[0]
        self.assertRaisesRegex(ValueError, "different proposal views", self.vote)
        self.readers[3] = reader
        self.f.coins.pop(self.proposal["transactionIds"][0]+":0")
        self.assertRaisesRegex(ValueError, "unconfirmed", self.vote)
        self.assertFalse(self.voted or self.choice.exists())
        self.assertEqual([c[2] for c in self.calls], ["model-prior", "model-fees", "model-dispatch"])

    def test_registered_hashes_must_match_reserved_bytes_before_proposal(self):
        # Even agreeing history and intent rows cannot replace the signed pair.
        db = self.f.db
        path = db.with_name(db.name+".first-native.json")
        changed = document(path.read_bytes())
        self.hashes = ["ab"*64, "cd"*64]
        changed["enrollment"]["transactionHashes"] = self.hashes
        path.write_bytes(canonical(changed))
        self.intent = d.digest(changed)
        live = self.observe()
        enrolled = budget.lookup_packet(db, "enrollment")
        point = m.registered_point(live, self.f.manifest.read_bytes(), enrolled)
        with self.assertRaisesRegex(ValueError, "signed pair"):
            d.registration(db, live, point, enrolled)
        self.assertFalse(self.calls or self.f.native_calls)

    def test_no_payment_without_verified_original_registration(self):
        self.setup_controller()

        def invalid():
            row = self.full_view()
            row["history"]["pair"]["submission"]["feeInputsAbsent"] = False
            return row
        self.assertRaisesRegex(ValueError, "unresolved native", self.advance, "proposal",
                               proposal_terms=self.f.terms, observe=invalid)
        self.assertFalse(self.calls or self.f.native_calls)

    def test_first_delivery_after_parent_change(self):
        f = self.f
        saved = f.reserve()
        calls = len(f.native_calls)
        old = f.tip
        f.add_block(old, f.parent, [], [])
        f.blocks[old]["header"]["daaScore"] = 32101
        f.parent, f.tip = old, "36"*64
        f.blocks[f.tip] = dict(header=dict(palwStateRoot="66"*64))
        def deliver(pin):
            with patch.object(d, "first_terms", return_value=f.terms):
                return d.publish(SimpleNamespace(db=f.db,candidate=f.candidate),"proposal",f.terms,
                                 f.binding_block,f.accepting,rpc=f.rpc,observe=self.observe,
                                 invoke=self.invoke,original_sha256=pin)
        with patch.dict(f.blocks[old]["verboseData"],isChainBlock=False):
            self.assertRaisesRegex(ValueError,"no longer selected",deliver,d.digest(saved))
        self.assertRaises(ValueError,deliver,"0"*64)
        self.assertFalse(self.calls)
        self.assertTrue(deliver(d.digest(saved))["inboxInstalled"])
        packet = d.predecessor_packet(f.db,"proposal")
        self.assertEqual(m.read_record(self.packet),packet)
        self.assertEqual(packet,dict(budget.heartbeat_packet(f.db,"proposal"),selectedParent=old,templateParent=f.tip))
        self.assertEqual(m.read_record(f.base/"first-model-proposal"/"verified.json"),saved)
        self.assertRaisesRegex(ValueError,"attempted",deliver,d.digest(saved))
        self.assertEqual(len(f.native_calls),calls)
        self.assertEqual(len(self.calls),1)

    def test_first_vote_delivery_after_parent_change(self):
        self.pending()
        f = self.f
        with patch.object(d, "publish", side_effect=TimeoutError):
            self.assertRaises(TimeoutError, self.vote)
        saved = budget.lookup_packet(f.db, "vote")
        terms = m.read_record(f.db.with_name(f.db.name+".first-model-quorum.json"))
        old = f.tip
        f.add_block(old, f.parent, [], [])
        f.blocks[old]["header"]["daaScore"] = 32101
        f.parent, f.tip = old, "37"*64
        f.blocks[f.tip] = dict(header=dict(palwStateRoot="66"*64))

        def deliver():
            return d.publish(self.args, "vote", terms, f.binding_block, f.accepting, rpc=f.rpc,
                             observe=self.full_view, invoke=self.invoke, original_sha256=d.digest(saved))

        choice = self.choice.read_bytes()
        self.choice.write_bytes(canonical(dict(m.read_record(self.choice), yes=False)))
        self.assertRaisesRegex(ValueError, "different retained vote", deliver)
        self.choice.write_bytes(choice)
        with patch.dict(f.blocks[old]["verboseData"], isChainBlock=False):
            self.assertRaisesRegex(ValueError, "no longer selected", deliver)
        self.assertTrue(deliver()["inboxInstalled"])
        self.assertEqual(m.read_record(self.packet), dict(budget.heartbeat_packet(f.db, "vote"),
                                                        selectedParent=old, templateParent=f.tip))
        self.assertRaisesRegex(ValueError, "attempted", deliver)
        self.assertEqual(len(f.native_calls), 2)
        self.assertEqual(len(self.voted), 3)

    def test_two_successors_and_lost_response(self):
        f = self.f
        proposal = f.reserve()
        result = self.publish()
        self.assertTrue(result["inboxInstalled"])
        self.assertFalse(result["submissionConfirmed"] or result["acceptanceConfirmed"] or result["resendAuthorized"])
        prior = budget.heartbeat_packet(f.db, "proposal")
        self.assertEqual(document(self.packet.read_bytes()), prior)
        self.assertEqual(m.read_record(f.base/"first-model-proposal"/"previous.json"), self.enrollment)
        self.assertRaisesRegex(ValueError, "attempted", self.publish)
        f.open_vote(proposal)
        self.pointer.write_bytes(bytes.fromhex(proposal["templateParent"]+f.parent))
        f.reserve("vote")

        def lose(*args):
            self.invoke(*args)
            raise TimeoutError

        self.assertRaises(TimeoutError, self.publish, "vote", invoke=lose)
        self.assertRaisesRegex(ValueError, "attempted", self.publish, "vote")
        self.assertRaisesRegex(ValueError, "dispatch exists", self.execute, *self.calls[-1])
        self.assertEqual(document(self.packet.read_bytes()), budget.heartbeat_packet(f.db, "vote"))
        self.assertEqual(m.read_record(f.base/"first-model-vote"/"previous.json"), prior)
        self.assertEqual(len(f.native_calls), 2)
        self.assertEqual(len(self.calls), 2)
        self.custody.assert_not_called()

    def inspect_receipt(self, stage="proposal", change=None):
        def read(host, expected, action, raw):
            self.assertEqual((host, action), ("IBM", "model-receipt"))
            pins = dict(prior={}, release={}, launcher="", preview="")
            response = receipt_reader.read_install(host, pins, expected, raw)
            return response if change is None else canonical(dict(document(response), **change))
        return receipt_reader.inspect_dispatch(self.f.db, stage, self.service(), invoke=read)

    def test_lost_model_receipt_has_no_submission_or_acceptance_authority(self):
        f = self.f
        proposal = f.reserve()

        def lost(*args):
            self.invoke(*args)
            raise TimeoutError

        self.assertRaises(TimeoutError, self.publish, invoke=lost)
        report = self.inspect_receipt()
        self.assertIsNone(report["recordedChild"])
        self.assertEqual(report["transactionIds"], proposal["transactionIds"])
        f.open_vote(proposal)
        self.pointer.write_bytes(bytes.fromhex(proposal["templateParent"]+f.parent))
        self.assertEqual(self.inspect_receipt()["recordedChild"], f.parent)
        f.reserve("vote")
        self.assertRaises(TimeoutError, self.publish, "vote", invoke=lost)
        before = {p: p.read_bytes() for p in f.base.rglob("*") if p.is_file()}
        report = self.inspect_receipt("vote")
        self.assertIsNone(report["recordedChild"])
        self.assertTrue(report["inboxInstalled"])
        self.assertFalse(report["submissionConfirmed"] or report["acceptanceConfirmed"] or report["resendAuthorized"])
        self.assertEqual(before, {p: p.read_bytes() for p in f.base.rglob("*") if p.is_file()})
        self.assertRaises(ValueError, self.inspect_receipt)
        self.assertRaises(ValueError, self.publish, "vote")
        self.assertEqual((len(self.calls), len(f.native_calls)), (2, 2))
        self.custody.assert_not_called()

    def test_receipt_rejects_false_authority_or_unrelated_pointer(self):
        self.f.reserve()
        self.publish()
        for key in ("submissionConfirmed", "acceptanceConfirmed", "resendAuthorized"):
            self.assertRaises(ValueError, self.inspect_receipt, change={key: True})
        self.assertRaises(ValueError, self.inspect_receipt, change=dict(transactionHashes=[]))
        for pointer in (b"partial", bytes(128), bytes.fromhex(self.f.tip)+bytes(64)):
            self.pointer.write_bytes(pointer)
            self.assertRaises(ValueError, self.inspect_receipt)

    def test_receipt_never_creates_or_bypasses_controller_lock(self):
        self.f.reserve()
        self.publish()
        db = self.f.db
        with budget.fee_writer(db, preparing=True):
            self.assertRaises(BlockingIOError, self.inspect_receipt)
        path = db.with_name(db.name+".prepare.lock")
        path.unlink()
        self.assertRaises(FileNotFoundError, self.inspect_receipt)
        self.assertFalse(path.exists())

    def test_receipt_requires_complete_installation_and_stable_pointer(self):
        self.f.reserve()
        self.publish()
        old = self.pointer.read_bytes()
        with patch.object(d, "pointer_for", side_effect=[(old[:64].hex(), old[64:].hex()), (self.f.tip, "be"*64)]):
            self.assertRaisesRegex(ValueError, "changed model receipt", self.inspect_receipt)
        root = self.f.base/"first-model-proposal"
        for path in [self.packet, root/"previous.json", root/"verified.json", root/"dispatch.json", self.native]:
            original = path.read_bytes()
            path.unlink()
            self.assertRaises((ValueError, FileNotFoundError), self.inspect_receipt)
            first.exclusive(path, document(original))

    def test_previous_child_must_be_the_accepted_one(self):
        self.f.reserve()
        self.pointer.write_bytes(b"x"*128)
        self.assertRaisesRegex(ValueError, "previous heartbeat child", self.publish)
        self.assertEqual(m.read_record(self.packet), self.enrollment)
        self.assertEqual(len(self.f.native_calls), 1)

    def test_no_signing_if_originals_missing_or_changed(self):
        self.f.reserve()
        root = self.f.base/"first-model-proposal"
        saved = root.with_name("saved")
        root.rename(saved)
        self.assertRaises(FileNotFoundError, self.publish)
        self.assertFalse(root.exists())
        saved.rename(root)
        (root/"packet.json").write_bytes(b"{}")
        self.assertRaisesRegex(ValueError, "changed after signing", self.execute, *self.calls[0])
        self.assertEqual(len(self.f.native_calls), 1)
        self.assertEqual(m.read_record(self.packet), self.enrollment)

    def test_changed_model_or_missing_registration_proof(self):
        self.f.reserve()
        def observed():
            row = self.observe()
            row["history"]["pair"]["submission"]["feeInputsAbsent"] = False
            return row
        self.assertRaisesRegex(ValueError, "unresolved native", self.publish, observe=observed)
        a, b = self.observe(), self.observe()
        b["models"] = {}
        self.assertRaisesRegex(ValueError, "changed before", self.publish, observe=iter([a,b]).__next__)
        self.assertFalse(self.calls)

    def test_signed_template_conflict_precedes_controller_dispatch(self):
        from test_testnet12_mad2_room import block, payment, room
        original = self.f.reserve()

        def busy(rpc, point, virtual, epoch, stage, sources, signed):
            self.assertEqual(stage, "proposal")
            self.assertEqual(signed, original["transactions"])
            self.assertEqual(sources, [m.BINDING+":0", self.f.eid+":0"])
            return room.check(block(payment(sources[1])), stage, sources, signed)

        self.template.side_effect = busy
        self.assertRaisesRegex(ValueError, "input conflict", self.publish)
        self.assertFalse(d.record(self.f.db, "proposal").exists() or self.calls)
        self.assertEqual(m.read_record(self.packet), self.enrollment)
        self.assertEqual(budget.lookup_packet(self.f.db, "proposal"), original)

    def test_import_change_during_signing_preflight_keeps_original_mailbox(self):
        self.setup_controller()
        f = self.f
        node = dict(peer="IBM", importEpoch=1, **{k:self.service()[k] for k in d.gate.IDENTITY})
        with patch.object(first, "identity", side_effect=[node, node, node, dict(node, importEpoch=2)]):
            self.assertRaisesRegex(ValueError, "changed model service while reading template",
                                   self.advance, "proposal", proposal_terms=f.terms)
        self.assertFalse(f.native_calls or (f.base/"first-model-proposal").exists())
        self.assertEqual(m.read_record(self.packet), self.enrollment)

    def test_stale_after_record_no_second_attempt(self):
        self.f.reserve()
        self.template.side_effect = [dict(daa=32102)] * 3 + [dict(daa=32103)]
        self.assertRaisesRegex(ValueError, "changed before model", self.publish)
        self.assertEqual(m.read_record(self.packet), self.enrollment)
        self.assertRaisesRegex(ValueError, "dispatch exists", self.execute, *self.calls[0])
        self.assertRaisesRegex(ValueError, "attempted", self.publish)

    def test_input_spent_during_final_issuer_check(self):
        f = self.f
        f.reserve()
        self.template.reset_mock()
        def template(*args):
            if self.template.call_count == 3:
                f.coins.pop(m.BINDING+":0")
            return dict(daa=32102)
        self.template.side_effect = template
        self.assertRaisesRegex(ValueError, "unconfirmed", self.publish)
        self.assertEqual(m.read_record(self.packet), self.enrollment)
        self.assertTrue((f.base/"first-model-proposal"/"dispatch.json").is_file())
        self.assertRaisesRegex(ValueError, "dispatch exists", self.execute, *self.calls[0])

    def test_changed_issuer_or_packet_pin(self):
        self.f.reserve()
        def changed(host, expected, action, raw):
            value = dict(document(raw), packetSha256="ff"*32)
            return self.invoke(host, expected, action, canonical(value))
        self.assertRaisesRegex(ValueError, "model packet changed", self.publish, invoke=changed)
        self.assertRaisesRegex(ValueError, "wrong fee host", self.execute, "seat5",
                               dict(self.service(), unit=issuer.UNITS["seat5"]), *self.calls[0][2:])
        self.assertEqual(m.read_record(self.packet), self.enrollment)

    def test_competing_file_preserved_after_interruption(self):
        self.f.reserve()
        original = d.os.link
        def compete(src, dest, **kwargs):
            first.exclusive(Path(dest), dict(unrelated=True))
            original(src, dest, **kwargs)
        with patch.object(d.os, "link", side_effect=compete):
            self.assertRaises(FileExistsError, self.publish)
        self.assertEqual(m.read_record(self.packet), dict(unrelated=True))
        self.assertRaisesRegex(ValueError, "dispatch exists", self.execute, *self.calls[0])
