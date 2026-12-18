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
        return self.execute(*self.calls[-1])

    def execute(self, host, expected, action, raw):
        pins = dict(prior={}, release={}, launcher="", preview="")
        return issuer.execute(host, pins, expected, action, raw)

    def publish(self, stage="proposal", **overrides):
        f = self.f
        f.blocks[f.tip] = dict(header=dict(palwStateRoot="66"*64))
        return d.publish(SimpleNamespace(db=f.db, candidate=f.candidate), stage, f.terms, f.binding_block,
                         f.accepting, rpc=f.rpc, observe=overrides.get("observe", self.observe),
                         invoke=overrides.get("invoke", self.invoke))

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
