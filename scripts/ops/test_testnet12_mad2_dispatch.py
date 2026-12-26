"""An isolated controller DB and issuer directory. The heartbeat and RPC are simulated."""
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase, skipUnless
from unittest.mock import Mock, patch

import smol_fee_budget as budget
import testnet12_mad2_dispatch as d
import testnet12_mad2_enroll as enroll
import testnet12_mad2_reservation as reservation
import test_testnet12_mad2_owners as owners


def tx(source, value, payload):
    key, idx = source.split(":")
    return dict(version=0, gas=0, mass=1, lockTime=0,
                inputs=[dict(previousOutpoint=dict(transactionId=key, index=int(idx)), signatureScript="01",
                             sequence=1, sigOpCount=1)],
                outputs=[dict(value=value, scriptPublicKey=d.c.SCRIPT)], payload=payload, subnetworkId="4b"+"00"*19)


class Inbox(TestCase):
    def test_partial_signature_before_inbox(self):
        root = Path(self.enterContext(TemporaryDirectory())).resolve()
        base = root / "issuer"
        base.mkdir(mode=0o700)
        self.enterContext(patch.object(d, "PACKET", base/"first"/"heartbeat.json"))
        for role in ("consent", "enrollment"):
            path = base/f"first-{role}-transaction.json"
            for link in (False, True):
                if link:
                    path.symlink_to("missing")
                else:
                    path.write_bytes(b"existing")
                self.assertRaisesRegex(ValueError, "existing enrollment", d.prepare_empty)
                self.assertFalse(d.PACKET.parent.exists())
                self.assertTrue(path.is_symlink() if link else path.read_bytes() == b"existing")
                path.unlink()
        self.assertTrue(d.prepare_empty()["created"])
        (d.PACKET.parent/d.SUBMIT).touch()
        self.assertRaisesRegex(ValueError, "nonempty heartbeat", d.prepare_empty)


@skipUnless(owners.MLDSA87PrivateKey, "requires isolated ML-DSA-87 signing")
class Dispatch(TestCase):
    def setUp(self):
        fixture = owners.Owners()
        self.addCleanup(fixture.doCleanups)
        fixture.setUp()
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.base = self.root/"issuer"
        self.base.mkdir(mode=0o700)
        self.db = self.root/"controller.db"
        self.enterContext(patch.object(d, "PACKET", self.base/"first"/"heartbeat.json"))
        self.assertTrue(d.prepare_empty()["created"])
        self.assertFalse(d.prepare_empty()["created"])
        self.review = fixture.review
        self.live, self.stage, self.replies = fixture.live, fixture.stage, fixture.collect()
        self.live["serviceObservations"] = {
            d.UNITS[h]:dict(v, unit=d.UNITS[h], service=dict(v["service"], importEpoch=1),
                            sourceCommit=d.bundle.SOURCE, genesis=d.c.TESTNET12_GENESIS,
                            params="36"*32, schedule="37"*32, profileSha256="30"*32)
            for h,v in self.live["serviceObservations"].items()}
        self.expected = self.live["serviceObservations"][d.UNITS["IBM"]]
        self.cp = self.live["before"]["checkpoint"]
        self.tip, self.parent = self.cp["block"], self.cp["parent"]
        manifest = d.document(d.SERVICE_SEATS.read_bytes())
        authority = d.roster(d.SERVICE_SEATS.read_bytes())[0]
        self.enterContext(patch.object(d, "MANIFEST", d.SERVICE_SEATS))
        self.enterContext(patch.object(d, "read_owners", return_value=(None, fixture.public, [])))
        self.enterContext(patch.object(reservation, "read_owners", return_value=(None, fixture.public, [])))
        consent = d.verify_replies(fixture.public, fixture.review["seats"], manifest, self.replies)
        primary = tx(d.ENROLLMENT_INPUT, d.c.ROOTS[d.ENROLLMENT_INPUT]-d.LIMITS["enrollment"],
                     manifest["mad2EnrollmentPayloadHex"])
        companion = tx(d.c.CONSENT_FEE_INPUT, d.c.CONSENT_INPUT_SOMPI-d.c.CONSENT_FEE_CAP, consent.hex())
        self.ids = [d.transaction_hash(t, identifier=True) for t in (primary, companion)]
        self.hashes = [d.transaction_hash(t) for t in (primary, companion)]
        self.envelope = dict(pinned_block=self.tip, source_parent=self.parent, genesis=d.c.TESTNET12_GENESIS,
                             transactions=[primary, companion])
        self.packet = dict(**authority, templateParent=self.tip, selectedParent=self.parent, signedStage=self.envelope,
                           transactionId=self.ids[0], transaction=primary, committeeConsent=dict(transactionId=self.ids[1],
                           feeInput=d.c.CONSENT_FEE_INPUT, inputSompi=d.c.CONSENT_INPUT_SOMPI, feeSompi=d.c.CONSENT_FEE_CAP))
        budget.reserve(self.db, [("binding", d.BINDING, d.BINDING_INPUT, d.LIMITS["binding"])])
        budget.reserve(self.db, [("enrollment", self.ids[0], d.ENROLLMENT_INPUT, d.LIMITS["enrollment"])],
                       signed_transactions={self.ids[0]:primary}, packet=self.packet)
        d.exclusive(self.base/".first-fee.lock", {})
        for role, signed in zip(("enrollment","consent"), self.envelope["transactions"]):
            directory = self.base/(".testnet12-mad2-first-"+role)
            directory.mkdir(mode=0o700)
            d.exclusive(directory/"signature.completed.json", dict(version=1, payload=signed))
            d.exclusive(self.base/f"first-{role}-transaction.json", signed)
        self.seal = dict(stage=self.live["history"]["stageId"], id=self.ids[0], hash=self.hashes[0],
                         origin=dict(block=self.tip, parent=self.parent, daa=32001),
                         companion=dict(consentId=self.ids[1], consentHash=self.hashes[1], **{"class":d.c.CLASS},
                                        container=d.c.CONTAINER))
        d.exclusive(self.base/".testnet12-mad2-first-enrollment"/"handoff.json", self.seal)
        receipt = dict(transactionId=self.ids[0], committeeConsentTransactionId=self.ids[1],
                       feeSompi=d.LIMITS["enrollment"], payer=d.c.ADDRESS, pinnedBlock=self.tip,
                       containerRoot=d.c.CONTAINER, **{"class":d.c.CLASS})
        d.exclusive(self.base/"first-signed-pair.json", dict(receipt=receipt, envelope=self.envelope))
        self.pins = dict(prior={}, release={}, preview="20"*32, launcher="21"*32)
        self.enterContext(patch.object(d.bundle.launch, "NEW", self.root))
        (self.root/("mad2-"+self.expected["profileSha256"]+".json")).write_bytes(b"{}")
        self.enterContext(patch.object(d.bundle.launch, "check_file"))
        self.enterContext(patch.object(d, "check_profile", return_value=self.stage))
        self.inspect = self.enterContext(patch.object(d.bundle, "inspect", return_value=self.expected))
        self.rpc = self.enterContext(patch.object(d.c, "WsRpc")).return_value
        self.rpc.call.return_value = dict(p2pId="IBM")
        self.enterContext(patch.object(d, "identity", return_value=dict(peer="IBM", importEpoch=1,
                          **{k:self.expected[k] for k in d.gate.IDENTITY})))
        self.enterContext(patch.object(d, "selected", return_value=self.cp))
        self.enterContext(patch.object(d.c, "check_live_profile"))
        review = dict(authority, reviewDaa=32001, daa=32001, commonAdmissionActive=True, marketMigrationActive=True,
                      fundedGovernanceActive=True, authorityEnrolled=False, enrollmentEligibilityError=None,
                      serviceUntilExclusive=36096, selectedParent=self.parent, coinbaseSpendMaturityDaa=600,
                      marketAndAuthorityPreflightPassed=True, committeeConsentTransactionPresent=True,
                      bindingReview=dict(registeredHex64MarketEligible=True, inventory=d.c.INVENTORY, container=d.c.CONTAINER,
                        **{"class":d.c.CLASS}, activeRegistrant=dict(outpoint=d.c.REGISTRANT_BOND,address=d.c.ADDRESS)))
        self.cli = self.enterContext(patch.object(d.subprocess, "check_output", return_value=d.canonical(review)))
        self.inputs = self.enterContext(patch.object(d, "check_inputs", return_value=dict(primary=True, companion=True)))
        self.template = self.enterContext(patch.object(d, "template", return_value=dict(daa=32002)))
        self.calls = []

    def invoke(self, host, expected, raw):
        self.calls.append(raw)
        with self.assertRaises(BlockingIOError), budget.fee_writer(self.db, preparing=True):
            self.fail("controller lock released before handoff")
        return d.execute(host, self.pins, expected, raw)

    def publish(self, **kwargs):
        return d.publish(self.db, self.stage, self.replies, peer=self.rpc, observe=kwargs.get("observe",lambda:self.live),
                         invoke=kwargs.get("invoke",self.invoke))

    def native_intent(self):
        item = dict(stageId=self.seal["stage"], parent=self.tip, reviewedParent=self.parent,
                    marker=self.packet["rosterMarker"], deadlineExclusive=36096, transactionIds=self.ids,
                    transactionHashes=self.hashes, feeInputs=[t["inputs"][0]["previousOutpoint"] for t in self.envelope["transactions"]])
        return dict(version=1, child="55"*64, packetBlake2b=d.blake2b(d.canonical(self.envelope)).hexdigest(),
                    enrollment=item, importEpoch=1)

    def fresh(self):
        self.db = self.root / "fresh.db"
        budget.reserve(self.db, [("binding", d.BINDING, d.BINDING_INPUT, d.LIMITS["binding"])])
        self.requests = []
        self.preflight = self.enterContext(patch.object(enroll, "check_inputs"))

    def route(self, host, service, action, raw):
        with self.assertRaises(BlockingIOError), budget.fee_writer(self.db, preparing=True):
            self.fail("controller lock not held")
        self.assertEqual(service, self.live["serviceObservations"][d.UNITS[host]])
        req = d.document(raw)
        self.assertEqual(req["tip"], self.tip)
        self.requests.append((action, host))
        if action == "review":
            self.assertEqual(req, dict(tip=self.tip))
            return d.canonical(self.review)
        if action == "owner":
            slot = req["slot"]
            self.assertEqual(host, ("IBM", "seat5", "seat7", "seat7")[slot])
            self.assertEqual(req["message"], self.replies[slot]["message"])
            return d.canonical(self.replies[slot])
        self.assertEqual((action, host), ("issue", "IBM"))
        self.assertEqual(req["owners"], self.replies)
        self.assertEqual(req["stage"], self.stage)
        return d.canonical(self.packet)

    def enroll(self, **kwargs):
        return enroll.enroll(self.db, self.stage, peer=self.rpc, seats={},
                             observe=kwargs.get("observe", lambda: self.live),
                             invoke=kwargs.get("invoke", self.route), install=self.invoke)

    def test_connected_first_enrollment_only_installs_once(self):
        self.fresh()
        result = self.enroll()
        self.assertTrue(result["inboxInstalled"])
        self.assertFalse(result["acceptanceConfirmed"] or result["submissionConfirmed"])
        self.assertCountEqual(self.requests[:4], [("review", h) for h in d.UNITS])
        self.assertCountEqual(self.requests[4:8], [("owner", h) for h in ("IBM", "seat5", "seat7", "seat7")])
        self.assertEqual(self.requests[8:], [("issue", "IBM")])
        self.assertRaisesRegex(ValueError, "already reserved", self.enroll)
        self.assertEqual((len(self.requests), len(self.calls)), (9, 1))

    def test_no_owner_request_without_integrated_services_and_fees(self):
        self.fresh()
        row = self.live["serviceObservations"][d.UNITS["Host95"]]
        with patch.dict(row, sourceCommit="ac"*20):
            self.assertRaisesRegex(ValueError, "integrated committee", self.enroll)
        with patch.dict(row["service"], importEpoch=7):
            self.assertRaisesRegex(ValueError, "service import epoch", self.enroll)
        self.preflight.side_effect = ValueError("spent")
        self.assertRaisesRegex(ValueError, "spent", self.enroll)
        self.preflight.side_effect = None
        self.template.side_effect = ValueError("wrong template")
        self.assertRaisesRegex(ValueError, "wrong template", self.enroll)
        self.assertFalse(self.requests or self.calls)

    def test_same_tip_changed_transactions_after_consent_blocks_payment(self):
        self.fresh()
        self.template.side_effect = [dict(daa=32002, heartbeat="a"), dict(daa=32002, heartbeat="b")]
        self.assertRaisesRegex(ValueError, "changed heartbeat template", self.enroll)
        self.assertEqual([kind for kind, _ in self.requests], ["review"]*4 + ["owner"]*4)
        self.assertFalse(self.calls or list(self.db.parent.glob(self.db.name+".first-issue-*")))
        self.assertRaises(ValueError, budget.lookup, self.db, "enrollment")

    def test_template_changes_during_last_fleet_read_before_issue(self):
        self.fresh()
        def observe():
            if verified.called:
                self.template.return_value = dict(daa=32002, heartbeat="changed")
            return self.live

        with patch.object(reservation, "verify_replies", wraps=reservation.verify_replies) as verified:
            self.assertRaisesRegex(ValueError, "changed heartbeat template", self.enroll, observe=observe)
        self.assertEqual(len(self.requests), 8)
        self.assertFalse(self.calls or list(self.db.parent.glob(self.db.name+".first-issue-*")))

    def test_change_after_reservation_blocks_handoff(self):
        self.fresh()

        def view():
            try:
                packet = budget.lookup_packet(self.db, "enrollment")
            except ValueError:
                return self.live
            self.assertEqual(packet, self.packet)
            changed = deepcopy(self.live)
            changed["serviceObservations"][d.UNITS["seat5"]]["launcherSha256"] = "0a"*32
            return changed

        self.assertRaisesRegex(ValueError, "changed first enrollment point", self.enroll, observe=view)
        self.assertEqual(budget.lookup_packet(self.db, "enrollment"), self.packet)
        self.assertFalse(self.calls or d.PACKET.exists())

    def test_old_unresolved_fee_request_prevents_new_signature(self):
        self.fresh()
        self.db.with_name(self.db.name + ".first-issue-" + "04"*64 + "-31998.json").touch()
        self.assertRaisesRegex(ValueError, "original request", self.enroll)
        self.assertFalse(self.requests or self.calls)

    def test_uncertain_issue_cannot_restart_owner_collection(self):
        self.fresh()

        def timeout(*args):
            reply = self.route(*args)
            if args[2] == "issue":
                raise TimeoutError
            return reply

        self.assertRaises(TimeoutError, self.enroll, invoke=timeout)
        self.assertRaisesRegex(ValueError, "original request", self.enroll)
        self.assertEqual(len(self.requests), 9)
        self.assertFalse(self.calls or d.PACKET.exists())

    def lost_issuance(self):
        self.db = self.root / "lost.db"
        budget.reserve(self.db, [("binding", d.BINDING, d.BINDING_INPUT, d.LIMITS["binding"])])
        self.enterContext(patch("testnet12_mad2_fee_probe.check_inputs", return_value={}))
        self.invocations = []

        def lost(raw):
            self.invocations.append(raw)
            self.assertEqual(d.document(raw)["owners"], self.replies)
            raise TimeoutError

        self.assertRaises(TimeoutError, reservation.reserve, self.db, self.stage, self.replies, peer=self.rpc,
                          observe=lambda: self.live, invoke=lost)
        self.assertRaises(ValueError, budget.lookup, self.db, "enrollment")
        return next(self.root.glob("lost.db.first-issue-*.json"))

    def read_saved(self, host, service, raw):
        self.assertEqual(host, "IBM")
        self.assertEqual(service, self.expected)
        with self.assertRaises(BlockingIOError), budget.fee_writer(self.db, preparing=True):
            self.fail("controller lock released before read")
        return d.read_signed(host, self.pins, service, raw)

    def reconcile(self, **overrides):
        return reservation.recover(self.db, self.stage, peer=self.rpc, observe=overrides.get("observe", lambda: self.live),
                                   fetch=overrides.get("fetch", self.read_saved))

    def test_lost_issuance_preserves_pair_and_allows_one_dispatch(self):
        intent = self.lost_issuance()
        before = {p:p.read_bytes() for p in self.base.rglob("*") if p.is_file()}
        with patch.object(reservation, "issue", side_effect=AssertionError), \
             patch.object(d.subprocess, "run", side_effect=AssertionError):
            self.assertEqual(self.reconcile(), self.packet)
        self.cli.assert_not_called()
        self.assertEqual(before, {p:p.read_bytes() for p in self.base.rglob("*") if p.is_file()})
        self.assertEqual(d.canonical(d.read_record(intent)["request"]), self.invocations[0])
        self.assertEqual(budget.heartbeat_packet(self.db, "enrollment"), self.envelope)
        self.assertFalse(d.PACKET.exists())
        self.assertRaisesRegex(ValueError, "already reserved", self.reconcile)
        self.assertTrue(self.publish()["inboxInstalled"])
        self.assertRaisesRegex(ValueError, "dispatch attempted", self.publish)
        self.assertEqual(len(self.calls), 1)

    def test_recovery_requires_original_generation_intent_and_all_owners(self):
        intent = self.lost_issuance()
        moved = deepcopy(self.live)
        moved["serviceObservations"][d.UNITS["seat5"]]["service"]["importEpoch"] += 1
        # A consistent new observation must still fail against the original journal or dispatch.
        for side in ("before", "after"):
            next(n for n in moved[side]["nodes"] if n["peer"] == "seat5")["importEpoch"] = 2
        fetch = Mock(side_effect=AssertionError)
        self.assertRaisesRegex(ValueError, "generation", self.reconcile, observe=lambda: moved, fetch=fetch)
        saved = d.read_record(intent)
        saved["request"]["owners"][0]["signatureHex"] = "00"*4627
        intent.write_bytes(d.canonical(saved))
        self.assertRaisesRegex(ValueError, "owner signature", self.reconcile, fetch=fetch)
        intent.unlink()
        self.assertRaises(FileNotFoundError, self.reconcile, fetch=fetch)
        fetch.assert_not_called()
        self.assertRaises(ValueError, budget.lookup, self.db, "enrollment")

    def test_recovery_never_rebases_or_overwrites_dispatch(self):
        self.lost_issuance()
        moved = deepcopy(self.live)
        for side in ("before", "after"):
            moved[side]["checkpoint"]["block"] = "22"*64
            for node in moved[side]["nodes"]:
                node["sink"] = "22"*64
        self.assertRaises(FileNotFoundError, self.reconcile, observe=lambda: moved)
        self.assertRaisesRegex(ValueError, "changed during issuer", self.reconcile,
                               observe=iter([self.live, self.live, moved]).__next__)
        d.exclusive(self.base / d.DISPATCH, {})
        self.assertRaisesRegex(ValueError, "submission recovery", self.reconcile)
        self.assertRaises(ValueError, budget.lookup, self.db, "enrollment")
        self.assertFalse(d.PACKET.exists())

    def test_recovery_rejects_altered_signature_even_if_id_matches(self):
        self.lost_issuance()
        def altered(*args):
            data = d.document(self.read_saved(*args))
            tx = data["packet"]["signedStage"]["transactions"][1]
            tx["inputs"][0]["signatureScript"] = "99"
            self.assertEqual(d.transaction_hash(tx, identifier=True), self.ids[1])
            return d.canonical(data)
        self.assertRaisesRegex(ValueError, "recovered first identity", self.reconcile, fetch=altered)
        seal = self.base/".testnet12-mad2-first-enrollment"/"handoff.json"
        seal.write_bytes(d.canonical(dict(self.seal, hash="7a"*64)))
        self.assertRaisesRegex(ValueError, "transaction ID or hash", self.reconcile)
        self.assertRaises(ValueError, budget.lookup, self.db, "enrollment")
        self.assertFalse(d.PACKET.exists())

    def test_partial_issuer_recovery_cannot_invoke_signer(self):
        self.lost_issuance()
        (self.base / "first-signed-pair.json").unlink()
        self.assertRaises(FileNotFoundError, self.reconcile)
        self.cli.assert_not_called()
        self.assertRaises(ValueError, budget.lookup, self.db, "enrollment")
        self.assertFalse(d.PACKET.exists())

    def test_lost_reply_recovers_exact_native_intent_without_reinstalling(self):
        def disconnect(*args):
            reply = d.document(self.invoke(*args))
            self.assertTrue(reply["inboxInstalled"])
            self.assertFalse(reply["submissionConfirmed"] or reply["acceptanceConfirmed"] or reply["resendAuthorized"])
            raise TimeoutError
        self.assertRaises(TimeoutError, self.publish, invoke=disconnect)
        self.assertEqual(d.PACKET.read_bytes(), d.canonical(self.envelope))
        self.assertRaises(FileNotFoundError, d.recover, self.db, fetch=d.read_native)
        self.assertRaisesRegex(ValueError, "dispatch attempted", self.publish)
        d.exclusive(d.PACKET.parent/d.SUBMIT, self.native_intent())
        result = d.recover(self.db, fetch=d.read_native)
        self.assertEqual(result["child"], "55"*64)
        self.assertEqual(result, d.recover(self.db, fetch=d.read_native))
        self.assertEqual(len(self.calls), 1)
        self.assertEqual(self.cli.call_count, 1)
        self.assertIn("review-mad2-enrollment", self.cli.call_args.args[0])

    def test_wrong_native_hash_or_marker_rejected(self):
        self.publish()
        record = self.native_intent()
        record["enrollment"]["transactionHashes"] = self.hashes[::-1]
        path = d.PACKET.parent/d.SUBMIT
        d.exclusive(path, record)
        self.assertRaisesRegex(ValueError, "native handoff", d.recover, self.db, fetch=d.read_native)
        record = self.native_intent()
        record["enrollment"]["marker"] = "45"*64
        path.write_bytes(d.canonical(record))
        self.assertRaisesRegex(ValueError, "signed pair", d.recover, self.db, fetch=d.read_native)
        self.assertFalse(self.db.with_name(self.db.name+".first-native.json").exists())

    def test_recovery_rechecks_signed_bytes_even_if_issuer_records_agree(self):
        self.publish()
        dispatch = self.base/d.DISPATCH
        saved = d.read_record(dispatch)
        for i, original in enumerate(self.envelope["transactions"]):
            changed = deepcopy(original)
            changed["inputs"][0]["signatureScript"] = "02"
            self.assertEqual(d.transaction_hash(changed, identifier=True), self.ids[i])
            self.assertNotEqual(d.transaction_hash(changed), self.hashes[i])
            hashes = self.hashes.copy()
            hashes[i] = d.transaction_hash(changed)
            dispatch.write_bytes(d.canonical(dict(saved, transactionHashes=hashes)))
            intent = self.native_intent()
            intent["enrollment"]["transactionHashes"] = hashes
            (d.PACKET.parent/d.SUBMIT).write_bytes(d.canonical(intent))
            (d.PACKET.parent/d.SUBMIT).chmod(0o600)
            with self.assertRaisesRegex(ValueError, "signed pair"):
                d.recover(self.db, fetch=d.read_native)
            self.assertFalse(self.db.with_name(self.db.name+".first-native.json").exists())
        self.assertEqual(len(self.calls), 1)

    def test_interruption_after_intent_requires_reconciliation(self):
        with patch.object(d.os,"link",side_effect=OSError("interrupted")):
            self.assertRaises(OSError, self.publish)
        self.assertFalse(d.PACKET.exists())
        self.assertTrue((self.base/d.DISPATCH).is_file())
        self.assertRaisesRegex(ValueError, "dispatch exists", d.execute, "IBM",self.pins,self.expected,self.calls[0])
        self.assertRaisesRegex(ValueError, "dispatch attempted", self.publish)

    def test_do_not_clobber_competing_writer(self):
        def other_writer():
            d.exclusive(d.PACKET,{"other":True})
        packet = d.canonical(self.envelope)
        req = dict(packetBlake2b=d.blake2b(packet).hexdigest())
        self.assertRaisesRegex(ValueError, "nonempty",d._install,req,packet,self.hashes,other_writer,Mock())
        self.assertEqual(d.read_record(d.PACKET),{"other":True})
        self.assertFalse((self.base/d.DISPATCH).exists())

    def test_changed_coin_before_link(self):
        self.inputs.side_effect = [dict(primary=True),dict(primary=False)]
        self.assertRaisesRegex(ValueError,"changed before installation",self.publish)
        self.assertFalse(d.PACKET.exists() or (self.base/d.DISPATCH).exists())

    def test_stale_template_or_process(self):
        self.template.side_effect = [dict(daa=32002),dict(daa=32003)]
        self.assertRaisesRegex(ValueError,"changed before installation",self.publish)
        self.assertFalse(d.PACKET.exists())
        self.inspect.side_effect = [dict(self.expected, service={})]
        self.assertRaisesRegex(ValueError,"different installed",d.execute,"IBM",self.pins,self.expected,self.calls[0])
        self.assertFalse(d.PACKET.exists())

    def test_tip_changed_after_intent_keeps_both_locks(self):
        self.template.side_effect = [dict(daa=32002), dict(daa=32002), dict(daa=32003)]
        self.assertRaisesRegex(ValueError, "after durable intent", self.publish)
        self.assertFalse(d.PACKET.exists())
        self.assertTrue((self.base/d.DISPATCH).is_file())
        self.assertRaisesRegex(ValueError, "dispatch attempted", self.publish)
        self.assertRaisesRegex(ValueError, "dispatch exists", d.execute, "IBM", self.pins, self.expected, self.calls[0])

    def test_invalid_journal_prevents_installation(self):
        (self.base/"first-consent-transaction.json").write_bytes(b"{}")
        self.assertRaisesRegex(ValueError,"native signature",self.publish)
        self.assertFalse(d.PACKET.exists())
        self.cli.assert_not_called()

    def test_unsigned_stale_or_incomplete_controller_not_sent(self):
        moved = deepcopy(self.live)
        moved["serviceObservations"][d.UNITS["IBM"]]["service"]["importEpoch"] = 2
        # A consistent new observation must still fail against the original journal or dispatch.
        for side in ("before", "after"):
            next(n for n in moved[side]["nodes"] if n["peer"] == "IBM")["importEpoch"] = 2
        self.assertRaisesRegex(ValueError,"changed before",self.publish, observe=iter([self.live,moved]).__next__)
        with patch.dict(self.replies[0], signatureHex="00"*4627):
            self.assertRaisesRegex(ValueError,"owner signature",self.publish)
        with patch.dict(self.live["history"], phase="registered"):
            self.assertRaises(ValueError,self.publish)
        self.assertFalse(self.calls)

    def test_no_overwrite_when_prior_pointer_or_symlink_exists(self):
        d.PACKET.with_suffix(".submitted-child").symlink_to(self.root/"missing")
        self.assertRaisesRegex(ValueError,"nonempty",self.publish)
        self.assertFalse(d.PACKET.exists())

    def test_no_publication_for_changed_pin_or_wrong_host(self):
        self.assertRaises(ValueError,d.execute,"seat5",self.pins,self.expected,b"{}")
        def substitute(host, expected, raw):
            return self.invoke(host,expected,d.canonical(dict(d.document(raw), transactionIds=self.ids[::-1])))
        self.assertRaisesRegex(ValueError,"changed first payment",self.publish,invoke=substitute)
        self.assertFalse(d.PACKET.exists())
