"""Two separate temporary journals, simulated peers and CLI, isolated voting keys."""
from pathlib import Path
from types import SimpleNamespace
from unittest import TestCase, skipUnless
from unittest.mock import patch

import smol_fee_budget as budget
import test_testnet12_mad2_model_fees as fixture
import testnet12_mad2_issuer as issuer
import testnet12_mad2_model_dispatch as d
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
        self.hashes = ["33"*64, "34"*64]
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
            sink=f.tip, network="testnet-12", virtualDaaScore=32102)))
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
        self.assertEqual(len(self.calls), 2)

    def test_no_payment_without_verified_original_registration(self):
        self.setup_controller()

        def invalid():
            row = self.full_view()
            row["history"]["pair"]["submission"]["feeInputsAbsent"] = False
            return row
        self.assertRaisesRegex(ValueError, "unresolved native", self.advance, "proposal",
                               proposal_terms=self.f.terms, observe=invalid)
        self.assertFalse(self.calls or self.f.native_calls)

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

    def test_stale_after_record_no_second_attempt(self):
        self.f.reserve()
        self.template.side_effect = [dict(daa=32102), dict(daa=32102), dict(daa=32103)]
        self.assertRaisesRegex(ValueError, "changed before model", self.publish)
        self.assertEqual(m.read_record(self.packet), self.enrollment)
        self.assertRaisesRegex(ValueError, "dispatch exists", self.execute, *self.calls[0])
        self.assertRaisesRegex(ValueError, "attempted", self.publish)

    def test_input_spent_during_final_issuer_check(self):
        f = self.f
        f.reserve()
        def template(*args):
            if self.template.call_count == 2:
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
