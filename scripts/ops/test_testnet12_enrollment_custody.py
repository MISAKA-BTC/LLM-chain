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
        f.expected["service"]["generationSha256"] = "aa"*32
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
        self.r = dict(services=4, issuanceSha256="13"*32, result=live, seal=seal, scopeSha256="11"*32, candidateReview=review,
                      originalDaa=f.cp["daa"], deadlineExclusive=self.req["deadlineExclusive"],
                      feesSompi=self.req["fees"], priorTipsByHost={h:[] for h in d.UNITS}, resendAuthorized=False)

    def run_hold(self, execute=True):
        raw = d.canonical(self.r)
        return custody.withdraw(self.f.stage, self.f.expected, self.req, raw, digest=sha256(raw).hexdigest(),
                                scope=self.r["scopeSha256"], stop=self.stop, execute=execute)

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
        for row,key,value in [(self.r,"issuanceSha256",None), (self.r,"withdrawalSha256","aa"*32),
                              (v["finality"],"firstChildStable",False), (v,"submissionConfirmed",True),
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
        later = dict(self.r,scopeSha256=after,withdrawalSha256=sha256(d.canonical(hold)).hexdigest())
        self.assertEqual(transition(services,d.canonical(later)),(after,after))
        with patch.dict(later,withdrawalSha256="ff"*32):
            self.assertRaisesRegex(ValueError,"previous withdrawal",transition,services,d.canonical(later))
        with patch.dict(later,issuanceSha256="aa"*32):
            self.assertRaisesRegex(ValueError,"pre-stop owner",transition,services,d.canonical(later))
        for key,value in [("generationSha256","aa"*32),("peer","seat5"),("appdirSha256","11"*32),("importEpoch",2)]:
            changed = deepcopy(services)
            changed[old["unit"]]["service"][key] = value
            self.assertRaisesRegex(ValueError,"restart",transition,changed)
        with patch.dict(services[old["unit"]],sourceCommit="cc"*20):
            self.assertRaisesRegex(ValueError,"restart",transition,services)
        with patch.dict(hold,firstSelectedChild="17"*64):
            self.assertRaisesRegex(ValueError,"anchors",transition,services)

    def test_four_peer_reader_resumes_only_from_pinned_hold(self):
        from copy import deepcopy
        from types import SimpleNamespace
        import testnet12_enrollment_reader as reader
        import testnet12_enrollment_review as review
        f = self.f
        fleet = deepcopy(f.live["serviceObservations"])
        archive, before = b"fixture", b"tips"
        self.r["scopeSha256"] = sha256(d.canonical([
            "T12/enrollment/audit/v1",f.stage,fleet,[],self.req,f.hashes,self.r["seal"]["mailboxSha256"],
            sha256(before).hexdigest(),"ops",sha256(archive).hexdigest()])).hexdigest()
        original_fleet = deepcopy(fleet)
        point = d.signing_point(f.stage,f.live)
        parents = {h:deepcopy(point["parent"]) for h in d.UNITS}
        restored = reader.reconstruct_issuance(f.stage, f.live, f.cp, self.req, parents)
        self.assertEqual(restored, point)
        with patch.dict(parents["seat7"],blue=0):
            self.assertRaisesRegex(ValueError,"inconsistent original parent",reader.reconstruct_issuance,
                                   f.stage, f.live, f.cp, self.req, parents)
        original_path = f.db.with_name(f"{f.db.name}.first-issue-{f.tip}-{point['virtual']}.json")
        request = dict(stage=f.stage, owners=f.replies, tip=f.tip, virtual=point["virtual"],
                       parent=f.parent, commitment=f.cp["palwCommitment"])
        record = dict(request=request, pointSha256=sha256(d.canonical(point)).hexdigest())
        self.r["issuanceSha256"] = sha256(d.canonical(record)).hexdigest()
        raw = d.canonical(self.r)
        d.exclusive(original_path,record)
        held = self.run_hold()
        fleet[f.expected["unit"]]["service"].update(generationSha256="bb"*32, peer="restarted")
        context = dict(issuer=f.expected,withdrawal=held)
        live = deepcopy(self.r["result"])
        live["trail"]["segmentStart"] = live["tip"]
        def execute(command, *, input, **kwargs):
            host = command[0]
            request = d.document(input[len(archive):])
            self.assertEqual(request["prefix"]["tip"], live["tip"])
            self.assertEqual(request["custody"], context if host=="IBM" else None)
            self.assertEqual(request["policy"][4],fleet[d.UNITS[host]])
            seal = None
            if host=="IBM":
                with d.issuer_lock():
                    seal = custody.audit.installed(f.stage,f.expected,self.req,withdrawal=held)
            out = dict(result=live,priorTips=[],seal=seal)
            return SimpleNamespace(returncode=0,stdout=d.canonical(out))
        self.enterContext(patch.object(reader,"archive",return_value=archive))
        self.enterContext(patch.object(reader.transport,"command",return_value="read-only"))
        self.enterContext(patch.object(reader.audit,"prior_tips",return_value={"old":{}}))
        self.enterContext(patch.object(reader.subprocess,"run",side_effect=execute))
        self.enterContext(patch.object(review,"reconcile",return_value=self.r["candidateReview"]))
        def collect(prior):
            return reader.collect(f.db,f.stage,fleet,{u:{} for u in fleet},[],f.cp,f.packet,
                                  sessions={h:[h] for h in d.UNITS},before=before,operations="ops",auditor="reader",
                                  prior_receipt=prior,trusted_sha256=sha256(prior).hexdigest(),
                                  review_candidate=True,custody=context,issuance_point=point)
        result = collect(raw)
        self.assertFalse(result["resendAuthorized"])
        self.assertEqual(result["issuanceSha256"],sha256(d.canonical(record)).hexdigest())
        with patch.dict(point["parent"],blue=0):
            self.assertRaisesRegex(ValueError,"signing point",collect,raw)
        with patch.dict(request["owners"][0],signatureHex="00"*4627):
            original_path.write_bytes(d.canonical(record))
            self.assertRaisesRegex(ValueError,"owner signatures",collect,raw)
        original_path.write_bytes(d.canonical(record))
        extra = original_path.with_suffix(".partial")
        extra.symlink_to("missing")
        self.assertRaisesRegex(ValueError,"ambiguous",collect,raw)
        extra.unlink()
        self.assertEqual(result["withdrawalSha256"],sha256(d.canonical(held)).hexdigest())
        self.assertNotEqual(result["scopeSha256"],self.r["scopeSha256"])
        self.assertEqual(collect(d.canonical(result))["scopeSha256"],result["scopeSha256"])
        with patch.dict(self.r["candidateReview"]["finality"],firstChildStable=False):
            self.assertRaisesRegex(ValueError,"lost pre-stop",collect,raw)

        # A history-only receipt cannot become a candidate review without a
        # fresh four-peer call. Exercise this independently of the restart.
        def upgrade(bundle):
            with patch.object(reader, "archive", side_effect=lambda *a,review_candidate: b"review" if review_candidate else bundle):
                return reader.collect(f.db,f.stage,original_fleet,{u:{} for u in fleet},[],f.cp,f.packet,
                                      sessions={h:[h] for h in d.UNITS},before=before,operations="ops",auditor="reader",
                                      prior_receipt=raw,trusted_sha256=sha256(raw).hexdigest(),
                                      review_candidate=True,from_history=True)
        with patch.object(reader.subprocess,"run",side_effect=RuntimeError("fresh peer read")) as remote:
            self.assertRaisesRegex(ValueError,"ineligible history",upgrade,b"different history code")
            remote.assert_not_called()
            self.assertRaisesRegex(RuntimeError,"fresh peer read",upgrade,archive)
            self.assertTrue(remote.called)
