"""Temporary issuer and fake service only."""
from hashlib import sha256
from unittest import TestCase, skipUnless
from unittest.mock import patch

import testnet12_enrollment_custody as custody
import test_testnet12_mad2_dispatch as fixture

d = custody.d


@skipUnless(fixture.owners.MLDSA87PrivateKey, "requires isolated ML-DSA-87")
class Custody(TestCase):
    def setUp(self):
        f = self.f = fixture.Dispatch()
        self.addCleanup(f.doCleanups)
        f.setUp()
        f.publish()
        self.req = d.document(f.calls[0])
        self.hold = f.base/custody.HOLD
        self.stop = dict(bootSha256="ab"*32, InactiveEnterTimestampMonotonic="851")
        self.service = self.enterContext(patch.object(custody.cold, "stopped", return_value=self.stop))
        with d.issuer_lock():
            seal = custody.audit.installed(f.stage, f.expected, self.req)
        point = dict(block="48"*64, daa=32003)
        trail = dict(origin=f.tip, firstSelectedChild="49"*64, tip=point["block"], edges=3, bodies=4,
                     acceptedIdsChecked=4, mergedBlocks=[], tipCommitment="13"*32, chainSha256="14"*32,
                     matchedTransactions=0, resendAuthorized=False, sideBodies=0, priorJunctions=0, bodyTips=1)
        live = dict(tip=point["block"], selectedDaa=32003, virtualDaa=32004, trail=trail,
                    phase="boundary_only", ownerCount=4, authorized=0, inputs=2, inputSha256=custody.audit.FEE_INPUTS)
        anchors = dict(point=point["block"], origin=f.tip, firstSelectedChild=trail["firstSelectedChild"],
                       originStable=True, firstChildStable=True, parentFinalityPoint=trail["firstSelectedChild"])
        review = dict(point=point, finality=anchors, verifiedOwnerConsents=4, resendAuthorized=False,
                      signedPairReissued=False, submissionConfirmed=False, acceptanceConfirmed=False,
                      originalParentMatches=False)
        self.r = dict(services=4, result=live, seal=seal, scopeSha256="11"*32, candidateReview=review,
                      originalDaa=f.cp["daa"], deadlineExclusive=self.req["deadlineExclusive"],
                      feesSompi=self.req["fees"], priorTipsByHost={h:[] for h in d.UNITS}, resendAuthorized=False)

    def run_hold(self, execute=True):
        raw = d.canonical(self.r)
        return custody.withdraw(self.f.stage, self.f.expected, self.req, raw, digest=sha256(raw).hexdigest(),
                                scope="11"*32, stop=self.stop, execute=execute)

    def test_partial_hold_blocks_inbox_even_without_other_records(self):
        from tempfile import TemporaryDirectory
        from pathlib import Path
        with TemporaryDirectory() as tmp:
            base = Path(tmp).resolve()/"issuer"
            base.mkdir(mode=0o700)
            (base/custody.HOLD).symlink_to("missing")
            with patch.object(d, "PACKET", base/"first"/"heartbeat.json"):
                self.assertRaisesRegex(ValueError, "existing enrollment", d.prepare_empty)
                self.assertRaisesRegex(ValueError, "retained first", d.empty_inbox)

    def test_preserve_every_original_and_no_repeat(self):
        before = {p:p.read_bytes() for p in self.f.base.rglob("*") if p.is_file()}
        self.assertFalse(self.run_hold(False)["withdrawn"])
        self.assertFalse(self.hold.exists())
        result = self.run_hold()
        self.assertTrue(result["withdrawn"])
        self.assertFalse(result["resendAuthorized"] or result["releaseFees"])
        self.assertFalse(d.PACKET.parent.exists())
        for p,data in before.items():
            if p == d.PACKET:
                p = self.hold/p.parent.name/p.name
            self.assertEqual(p.read_bytes(), data)
        self.assertRaisesRegex(ValueError, "existing hold", self.run_hold)
        self.assertRaises(ValueError, d.prepare_empty)

    def test_no_clearance_from_parent_alone_or_stale_inputs(self):
        v = self.r["candidateReview"]
        for row,key,value in [(v["finality"],"firstChildStable",False), (v,"submissionConfirmed",True),
                              (self.r["result"],"inputSha256","22"*32), (self.r,"services",3),
                              (self.r["result"],"virtualDaa",self.req["deadlineExclusive"])]:
            with self.subTest(key=key), patch.dict(row,{key:value}):
                self.assertRaises(ValueError,self.run_hold)
                self.assertFalse(self.hold.exists())

    def test_late_pointer_blocks_move_and_retry(self):
        def stopped(*args):
            if self.service.call_count == 2:
                (d.PACKET.parent/d.SUBMIT).write_bytes(b"partial")
            return self.stop
        self.service.side_effect = stopped
        self.assertRaisesRegex(ValueError,"submission evidence",self.run_hold)
        self.assertTrue(d.PACKET.is_file())
        self.assertTrue((self.hold/"intent.json").exists())
        self.assertRaisesRegex(ValueError,"existing hold",self.run_hold)

    def test_stop_changes_after_move(self):
        self.service.side_effect = [self.stop,self.stop,{}]
        self.assertRaisesRegex(ValueError,"uncertain withdrawal",self.run_hold)
        self.assertTrue((self.hold/"first"/"heartbeat.json").exists())
        self.assertFalse((self.hold/"withdrawn.json").exists())
        self.assertRaisesRegex(ValueError,"existing hold",self.run_hold)

    def test_held_read_requires_both_records_and_no_live_path(self):
        f = self.f
        held = self.run_hold()
        def read():
            with d.issuer_lock():
                return custody.audit.installed(f.stage, f.expected, self.req, withdrawal=held)
        self.assertEqual(read(),self.r["seal"])
        self.assertRaisesRegex(ValueError,"unresolved",custody.audit.installed,f.stage,f.expected,self.req)
        d.PACKET.parent.symlink_to("missing")
        self.assertRaisesRegex(ValueError,"reappeared",read)
        d.PACKET.parent.unlink()
        pointer = self.hold/"first"/d.SUBMIT
        pointer.touch()
        self.assertRaisesRegex(ValueError,"submission evidence",read)
        pointer.unlink()
        original = self.hold/"first"/d.PACKET.name
        saved = original.read_bytes()
        original.write_bytes(saved+b" ")
        self.assertRaisesRegex(ValueError,"inconsistent",read)
        original.write_bytes(saved)
        (self.hold/"withdrawn.json").write_bytes(b"{}")
        self.assertRaisesRegex(ValueError,"different withdrawal",read)
        (self.hold/"withdrawn.json").unlink()
        self.assertRaisesRegex(ValueError,"incomplete",read)

    def test_restart_only_changes_process_and_peer(self):
        import testnet12_enrollment_reader as reader
        from copy import deepcopy
        original = self.f.expected
        # Fixture generation fields are part of the signed dispatch. Supply
        # independent observations for the controller's restart comparison.
        old = dict(original, service=dict(original["service"],generationSha256="aa"*32, peer="old"))
        services = {unit:dict(service=dict(peer=host)) for host,unit in d.UNITS.items()}
        services[old["unit"]] = dict(old,service=dict(old["service"],generationSha256="bb"*32,peer="new"))
        hold = self.run_hold()
        raw = d.canonical(self.r)
        def transition(fleet, prior=raw):
            return reader.restart_scope(fleet,dict(issuer=old,withdrawal=hold),self.req,
                                        hold["mailboxSha256"],prior,sha256(prior).hexdigest(),self.r["scopeSha256"])
        before,after = transition(services)
        self.assertNotEqual(before,after)
        self.assertEqual(before,self.r["scopeSha256"])
        self.assertEqual(transition(services,d.canonical(dict(self.r,scopeSha256=after))),(after,after))
        for key,value in [("generationSha256","aa"*32),("peer","seat5"),("appdirSha256","11"*32),("importEpoch",2)]:
            changed = deepcopy(services)
            changed[old["unit"]]["service"][key] = value
            self.assertRaisesRegex(ValueError,"restart",transition,changed)
        with patch.dict(services[old["unit"]],sourceCommit="cc"*20):
            self.assertRaisesRegex(ValueError,"restart",transition,services)
        with patch.dict(hold,firstSelectedChild="17"*64):
            self.assertRaisesRegex(ValueError,"anchors",transition,services)
