"""Isolated operator and issuer directories. Only SSH and live peer reads are simulated."""
from io import BytesIO
import re
from subprocess import TimeoutExpired
from types import SimpleNamespace
from unittest import TestCase, skipUnless
from unittest.mock import patch
from zipfile import ZipFile

import test_testnet12_enrollment_handover as fixture
import testnet12_enrollment_transport as t


@skipUnless(fixture.setup.fixture.owners.MLDSA87PrivateKey, "requires isolated ML-DSA-87")
class ChannelTest(TestCase):
    def setUp(self):
        case = self.case = fixture.Handover()
        self.addCleanup(case.doCleanups)
        case.setUp()
        self.sessions = {host:["ssh",host] for host in t.reader.HOSTS}
        self.policies = {t.UNIT:{}}
        self.enterContext(patch.object(t,"sources",return_value={"stub.py":b""}))
        self.enterContext(patch.object(t.audit,"prior_tips",return_value={"initial":{}}))
        self.enterContext(patch.object(t.subprocess,"run",side_effect=self.remote))
        self.channel = self.connect()
        self.actions = []
        self.failure = None

    def connect(self):
        return t.Channel(self.sessions,self.policies,self.case.fleet,self.case.f.stage,operations="ops",auditor="audit")

    def remote(self,argv,*,input,capture_output,timeout):
        self.assertEqual(argv[:-1],self.sessions["IBM"])
        n = int(re.search(r"head -c (\d+)",argv[-1])[1])
        archive,message = input[:n],input[n:]
        self.assertEqual(argv[-1],t.transport.command(archive))
        with ZipFile(BytesIO(archive)) as z:
            self.assertEqual(z.read("__main__.py"),t.ENTRY)
            policy = t.document(z.read("route.json"))
        action = policy["action"]
        self.actions.append(action)
        if self.failure == "bytes":
            message += b" "
        if self.failure == "host":
            policy["host"] = "seat7"
        answer = t.dispatch(policy,message)
        if self.failure == "disconnect" and action == "retain":
            raise TimeoutExpired("fixture",timeout)
        return SimpleNamespace(returncode=0,stdout=answer)

    def call(self, recover=False):
        c = self.case
        options = dict(raw=t.canonical(c.record),pin=t.handover.digest(c.record))
        args = (c.f.db,c.f.packet,c.point,c.custody)
        if recover:
            return self.channel.recover(*args,**options)
        return self.channel.transfer(*args,models=[],before=b"fixture",**options)

    def test_transport_receipt_only(self):
        self.assertTrue(self.call()["retained"])
        self.assertEqual(self.actions,["preview","retain"])
        self.assertEqual(self.case.controller.read_bytes(),self.case.issuer.read_bytes())
        self.assertFalse(t.d.PACKET.parent.exists())
        self.assertRaisesRegex(ValueError,"already attempted",self.call)
        self.assertEqual(len(self.actions),2)

    def test_timeout_recovers_without_retention_retry(self):
        self.failure = "disconnect"
        self.assertRaises(TimeoutExpired,self.call)
        self.assertTrue(self.call(True)["retained"])
        self.assertEqual(self.actions,["preview","retain","inspect"])
        self.assertFalse(t.d.PACKET.parent.exists())

    def test_wrong_route_or_changed_message(self):
        for self.failure in ("host","bytes"):
            with self.subTest(fault=self.failure):
                self.assertRaisesRegex(ValueError,"wrong held",self.call)
                self.assertFalse(self.case.controller.exists())
                self.assertFalse(self.case.issuer.exists())
        self.case.peer.assert_not_called()

    def test_duplicate_ssh_destinations(self):
        self.sessions["seat7"]=self.sessions["IBM"]
        self.assertRaisesRegex(ValueError,"four authenticated",self.connect)

    def test_no_probe_after_hold(self):
        c = self.case
        with patch.object(t,"IntegratedReview") as unit:
            unit.return_value.first = c.ibm
            self.assertRaisesRegex(ValueError,"unresolved first",self.channel.probe,
                                   t.d.document(c.f.calls[0]),c.record["seal"])
        self.assertEqual(self.actions,["probe"])
        self.assertFalse(c.issuer.exists())

    def recheck(self):
        c = self.case
        return self.channel.recheck(c.f.db,c.f.packet,c.point,c.custody,models=[],before=b"fixture",
                                    raw=t.canonical(c.record),pin=t.handover.digest(c.record))

    def test_retained_live_recheck(self):
        self.call()
        copies = [self.case.controller,self.case.issuer]
        old = [p.read_bytes() for p in copies]
        reply = self.recheck()
        self.assertTrue(reply["templateRechecked"])
        self.assertFalse(reply["submissionAuthorized"] or t.d.PACKET.parent.exists())
        self.assertEqual(self.actions,["preview","retain","recheck"])
        self.assertEqual(old,[p.read_bytes() for p in copies])

    def test_stale_after_receipt(self):
        self.call()
        self.case.row["result"]["selectedDaa"] += 1
        self.assertRaisesRegex(ValueError,"issuer chain changed",self.recheck)
        self.assertTrue(self.call(True)["retained"])
        self.assertFalse(t.d.PACKET.parent.exists())

    def test_changed_issuer_record_before_recheck(self):
        self.call()
        self.case.issuer.write_bytes(t.canonical({}))
        self.assertRaisesRegex(ValueError,"different retained",self.recheck)
        self.assertEqual(self.case.peer.call_count,2)

    def test_projection_preserves_pair_and_origin(self):
        self.call()
        original = self.case.f.packet["signedStage"]
        saved = t.canonical(original)
        point = self.case.record["candidateReview"]["point"]
        projected = self.recheck()["projection"]
        expected = dict(original, source_parent=point["parent"], pinned_block=point["block"])
        self.assertEqual(projected["envelopeSha256"], t.handover.digest(expected))
        self.assertNotEqual(projected["envelopeSha256"], t.handover.digest(original))
        self.assertEqual(projected["signedPairSha256"], t.handover.digest(original["transactions"]))
        self.assertEqual(saved, t.canonical(original))
        self.assertFalse(t.d.PACKET.parent.exists())

    def test_projection_rejects_swapped_pair(self):
        self.call()
        request = t.d.read_record(self.case.controller)
        original = self.case.f.packet["signedStage"]
        swapped = dict(original, transactions=original["transactions"][::-1])
        self.assertRaisesRegex(ValueError, "different original projection", t.handover.projection, request, swapped)

    def test_disagreeing_projection_rejected(self):
        self.call()
        def corrupt(*args, **kwargs):
            reply = self.remote(*args, **kwargs)
            data = t.document(reply.stdout)
            data["projection"]["envelopeSha256"] = "00"*32
            return SimpleNamespace(returncode=0, stdout=t.canonical(data))
        with patch.object(t.subprocess, "run", side_effect=corrupt):
            self.assertRaisesRegex(ValueError, "unverified retained", self.recheck)
        self.assertFalse(t.d.PACKET.parent.exists())

    def deliver(self):
        c = self.case
        return self.channel.deliver(c.f.db, c.f.packet, c.point, c.custody, models=[], before=b"fixture",
                                    raw=t.canonical(c.record), pin=t.handover.digest(c.record))

    def test_one_held_installation(self):
        self.call()
        result = self.deliver()
        self.assertTrue(result["inboxInstalled"])
        self.assertFalse(result["submissionConfirmed"])
        c = self.case
        point = c.record["candidateReview"]["point"]
        self.assertEqual(t.d.read_record(t.d.PACKET), dict(c.f.envelope, pinned_block=point["block"],
                                                           source_parent=point["parent"]))
        self.assertEqual(t.d.read_record(c.f.base/t.audit.HOLD/"first"/t.d.PACKET.name), c.f.envelope)
        self.assertRaisesRegex(ValueError, "already attempted", self.deliver)
        self.assertEqual(self.actions, ["preview", "retain", "recheck", "install"])

    def test_partial_issuer_delivery_blocks_installation(self):
        self.call()
        (self.case.f.base/t.delivery.INTENT).touch()
        self.assertRaisesRegex(ValueError, "existing delivery", self.deliver)
        self.assertFalse(t.d.PACKET.parent.exists())

    def test_recovery_predecessor_both_ends(self):
        import testnet12_enrollment_predecessor as pred
        import testnet12_mad2_model_dispatch as model
        self.call()
        self.deliver()
        f = self.case.f
        original = t.d.read_record(t.d.PACKET)
        intent = t.d.read_record(f.base/t.delivery.INTENT)
        record = f.native_intent()
        record.update(packetBlake2b=intent["packetBlake2b"],enrollment=intent["enrollment"])
        t.d.exclusive(t.d.PACKET.parent/t.d.SUBMIT,record)
        self.assertEqual(pred.issuer_envelope(f.base,record["child"]), (original,t.canonical(record)))
        self.assertEqual(model.predecessor_packet(f.db,"enrollment"),original)
        with self.assertRaises(ValueError):
            pred.issuer_envelope(f.base,"0"*128)
        record["enrollment"]["transactionHashes"].reverse()
        (t.d.PACKET.parent/t.d.SUBMIT).write_bytes(t.canonical(record))
        with self.assertRaises(ValueError):
            pred.issuer_envelope(f.base,record["child"])
