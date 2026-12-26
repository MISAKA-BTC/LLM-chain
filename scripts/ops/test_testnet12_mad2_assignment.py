"""No node connections. Use an ephemeral owner for the detached signature."""
from contextlib import nullcontext
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import Mock, patch

import testnet12_mad2_assignment as a
from testnet12_selected_carrier import transaction_hash
from testnet12_mad2_bundle import SOURCE, launch


class Assignment(TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name).resolve()
        self.root = self.base/a.NAME
        self.enterContext(patch.object(a, "BASE", self.base))
        self.term = a.capital.terms()
        self.quote = dict(a.gate.IDENTITY, inputSompi=2776218151, unsignedOnly=True, blockMassLimit=500000,
                          assignment=dict(bytes=4786, computeMass=22987, transientMass=49108, storageMass=0,
                                          minimumChangeSompi=221910, minimumRelaySompi=229870, feeSompi=287337,
                                          nonDustChange=True, positiveChange=True))
        self.req = dict(tip="11"*64, parent="12"*64, virtual=32001, daa=32000, terms=a.capital.TERMS.read_text(),
                        quote=self.quote, profile=a.gate.IDENTITY, descriptor="22"*64, decisionBlock="31"*64,
                        decisionMarker="32"*64, modelViewSha256="33"*32, ownerPublic="44"*2592)
        self.obj = a.prefix_and_message(self.term)[0]+b"f"*4627
        self.calls = []
        self.enterContext(patch.object(a, "native", self.cli))

    def cli(self, cli, action, tip, options):
        self.calls.append(action)
        fields = dict(zip(options[::2], options[1::2], strict=True))
        self.assertEqual(tip, self.req["tip"])
        if action == "assign-capital":
            self.assertEqual(fields["--key-file"], a.PAYER)
            self.assertEqual(fields["--class-id"], a.c.CLASS)
            self.assertEqual(int(fields["--amount-sompi"]), self.term["assignmentSompi"])
            a.retained(Path(fields["--out"]), self.obj)
            return {"bond":fields["--bond"], "class":a.c.CLASS, "amountSompi":20165333013, "reviewedTip":tip,
                    "sequence":1, "object":fields["--out"], "submitted":False}
        self.assertEqual(action, "fund-capital-assignment")
        fee = a.read_record(Path(fields["--funding"]))
        self.assertEqual(a.c.point(fee["point"]), self.term["input"])
        self.assertEqual(fee["fee_cap"], 287337)
        self.assertEqual(a.read_object(Path(fields["--object"])), self.obj)
        tx = dict(version=0, lockTime=0, gas=0, mass=0, inputs=[dict(previousOutpoint=fee["point"], signatureScript="ff", sigOpCount=1, sequence=3)],
                  outputs=[dict(value=2775930814, scriptPublicKey=a.c.SCRIPT)],
                  subnetworkId="4b"+"00"*19, payload="0100"+self.obj.hex())
        packet = dict(pinned_block=tip, source_parent=self.req["parent"], genesis=a.c.TESTNET12_GENESIS, transactions=[tx])
        a.retained(Path(fields["--output-packet"]), a.canonical(packet))
        self.txid = transaction_hash(tx, identifier=True)
        return dict(transactionId=self.txid, pinnedBlock=tip, model=a.c.CLASS, descriptor=fields["--descriptor"],
                    sequence=1, assignedSompi=20165333013, feeSompi=287337, seasoningEpochs=1, packet=fields["--output-packet"])

    def test_retry_reuses_both_originals_and_refuses_conflicting_intent(self):
        first = a.run_once(self.req, None, Mock())
        self.assertEqual(first, a.run_once(self.req, None, Mock()))
        self.assertRaises(ValueError, a.run_once, dict(self.req, parent="33"*64), None, Mock())
        (self.root/"packet.json").write_bytes(b"{}")
        self.assertRaises((KeyError, ValueError), a.run_once, self.req, None, Mock())
        self.assertEqual(self.calls, ["assign-capital", "fund-capital-assignment"])

    def test_tip_change_after_owner_blocks_funding_and_retry(self):
        check = Mock(side_effect=[None, None, ValueError("moved")])
        self.assertRaisesRegex(ValueError, "moved", a.run_once, self.req, None, check)
        self.assertRaises(FileNotFoundError, a.run_once, self.req, None, Mock())
        self.assertEqual(self.calls, ["assign-capital"])

    def test_completion_survives_lost_response(self):
        check = Mock(side_effect=[None, None, None, TimeoutError()])
        self.assertRaises(TimeoutError, a.run_once, self.req, None, check)
        self.assertEqual(a.run_once(self.req, None, Mock())["receipt"]["feeSompi"], 287337)
        self.assertEqual(len(self.calls), 2)

    def test_unsafe_paths_and_wrong_terms_do_not_sign(self):
        self.assertRaises(ValueError, a.run_once, dict(self.req, terms=self.req["terms"]+" "), None, Mock())
        self.root.symlink_to(self.base)
        self.assertRaises(ValueError, a.run_once, self.req, None, Mock())
        self.assertEqual(self.calls, [])

    def test_rejects_misrouting_extra_payments_and_different_sequence(self):
        data = a.run_once(self.req, None, Mock())
        for key, value in (("source_parent", "17"*64), ("model_admission", {}), ("genesis", "00"*64)):
            with patch.dict(data["packet"], {key:value}):
                self.assertRaises(ValueError, a.verify, self.req, data)
        tx = data["packet"]["transactions"][0]
        for section, field, bad in ((tx, "payload", "0100"+(self.obj[:145]+b"\x02"+self.obj[146:]).hex()),
                                   (tx, "inputs", tx["inputs"]*2), (tx["outputs"][0], "value", 2775930815),
                                   (tx["inputs"][0]["previousOutpoint"], "index", 1),
                                   (data["receipt"], "sequence", True), (data["receipt"], "feeSompi", 287336)):
            with patch.dict(section, {field:bad}):
                self.assertRaises(ValueError, a.verify, self.req, data)

    def test_controller_verifies_one_time_detached_owner(self):
        from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA87PrivateKey
        key = MLDSA87PrivateKey.generate()
        public = key.public_key().public_bytes_raw().hex()
        prefix, message = a.prefix_and_message(self.term)
        self.obj = prefix+key.sign(message, a.CONTEXT)
        data = a.run_once(self.req, None, Mock())
        a.verify(dict(self.req, ownerPublic=public), data, controller=True)
        altered = self.obj[:-1]+bytes([self.obj[-1]^1])
        self.assertRaises(ValueError, a.verify_owner, self.term, public, altered)
        self.assertRaises(ValueError, a.capital.registrant_key, dict(bondRegisteredPubkey=public))

    def test_controller_single_input_receipt_and_four_peer_gate(self):
        db = self.base/"admission"
        db.touch()
        args = SimpleNamespace(db=db, candidate="fixture")
        live = dict(before=dict(checkpoint={}, nodes=[]), history={}, models={},
                    serviceObservations={launch.IBM:dict(a.gate.IDENTITY, sourceCommit=SOURCE)})
        result = dict(decisionVerified=True, matchingPeers=4, selectedBlock=self.req["tip"], selectedParent=self.req["parent"],
                      selectedDaa=32000, virtualDaa=32001, feeSompi=287337,
                      **{k:self.req[k] for k in ("decisionMarker","decisionBlock","modelViewSha256","descriptor","ownerPublic")})
        calls = []

        def invoke(host, issuer, stage, raw):
            self.assertEqual((host, stage), ("IBM","assignment"))
            calls.append(host)
            self.assertEqual(a.document(raw), dict(self.req, reopenOnly=len(calls) > 1))
            signed = a.run_once(self.req, None, Mock(), reopen=len(calls) > 1)
            if len(calls) == 1:
                raise TimeoutError()
            return a.canonical(signed)

        self.enterContext(patch.object(a.c, "pinned_candidate", return_value={"descriptor":result["descriptor"]}))
        self.enterContext(patch.object(a.capital, "collect", return_value=result))
        self.enterContext(patch.object(a, "verify_owner"))
        unused = self.enterContext(patch("smol_fee_budget.check_unreserved"))
        def run():
            return a.prepare(args, range(4), self.quote, observe=lambda:deepcopy(live), invoke=invoke)
        with patch.dict(result, matchingPeers=3):
            self.assertRaises(ValueError, run)
        unused.side_effect = ValueError("overlap")
        self.assertRaisesRegex(ValueError, "overlap", run)
        unused.side_effect = None
        self.assertRaises(TimeoutError, run)
        self.assertFalse(run()["submitted"])
        self.assertEqual(run()["transactionId"], self.txid)
        self.assertEqual(calls, ["IBM", "IBM"])
        self.assertEqual(len(self.calls), 2)
        path = db.with_name(db.name+"."+a.NAME)/"signed.json"
        record = a.read_record(path)
        record["receipt"]["transactionId"] = "15"*64
        path.write_bytes(a.canonical(record))
        self.assertRaisesRegex(ValueError, "changed capital receipt", run)

    def test_recovery_without_issuer_journal_cannot_create_one(self):
        with self.assertRaises(FileNotFoundError):
            a.run_once(self.req, None, Mock(), reopen=True)
        self.assertFalse(self.root.exists())
        self.assertEqual(self.calls, [])

    def test_issuer_rechecks_registration_and_selected_state_before_each_signature(self):
        model = dict(miningAuthorized=True, effectiveAdmissionYes=True, stopped=False, burnPaused=False, marketExists=True,
                     marketMigrationPending=False, marketMigrationWaitingClaim=None,
                     effectiveAdmissionOpening=dict(descriptor=self.req["descriptor"]),
                     effectiveAdmissionMarker=self.req["decisionMarker"], effectiveAdmissionBlock=self.req["decisionBlock"])
        self.req["modelViewSha256"] = a.capital.model_digest(model)
        args = SimpleNamespace(parent=self.req["parent"], db=None, mad2_release=True, candidate="fixture")
        expected = dict(a.gate.IDENTITY, unit=launch.IBM, sourceCommit=SOURCE, activationDaa=31900, profileSha256="44"*32,
                        service=dict(peer="ibm", importEpoch=3))
        cli = SimpleNamespace(first=dict(activation_daa=31900), digest=bytes.fromhex(expected["profileSha256"]))
        self.enterContext(patch.object(a.c,"EnrollmentCli",return_value=cli))
        self.enterContext(patch.object(a.c,"pinned_candidate",return_value=dict(descriptor=self.req["descriptor"])))
        sample = (dict(peer="ibm",importEpoch=3), dict(ownerPublic=self.req["ownerPublic"],
                  cp=dict(block=self.req["tip"], parent=args.parent, daa=32000, virtualDaa=32001),
                  admission=dict(model=model,authorityEnrolled=True)))
        read = self.enterContext(patch.object(a.capital,"sample",return_value=sample))
        self.enterContext(patch("testnet12_mad2_dispatch.issuer_lock", side_effect=lambda:nullcontext(self.base)))
        for label in ("proposal","vote"):
            folder = self.base/("first-model-"+label)
            folder.mkdir(mode=0o700)
            a.retained(folder/"verified.json", a.canonical(dict(yes=True, decisionMarker=self.req["decisionMarker"])))
        self.enterContext(patch.object(a.c, "selected_admission", return_value=(self.req["tip"],{})))
        receipt = dict(decisionBlock=self.req["decisionBlock"], descriptor=self.req["descriptor"],
                       miningAuthorized=True, marketExists=True, marketMigrationPending=False, marketMigrationWaitingClaim=None)
        self.enterContext(patch.object(a.c, "verify_vote_packets", return_value=receipt))
        validate = Mock()
        def call():
            return a.issue(args, None, dict(self.req, reopenOnly=False), self.base, expected, validate)
        with patch.dict(receipt, decisionBlock="61"*64):
            self.assertRaisesRegex(ValueError, "not accepted locally", call)
        for change in (dict(marketMigrationPending=True), dict(marketMigrationWaitingClaim="62"*64)):
            with patch.dict(receipt, change):
                self.assertRaisesRegex(ValueError, "not accepted locally", call)
        with patch.dict(model, stopped=True):
            self.assertRaises(ValueError, call)
        with patch.dict(sample[0], importEpoch=4):
            self.assertRaises(ValueError, call)
        self.assertFalse(self.root.exists())
        read.reset_mock()
        self.assertEqual(a.document(call())["receipt"]["feeSompi"],287337)
        self.assertEqual(read.call_count,4)

    def send_fixture(self, check=None):
        result = a.run_once(self.req, None, Mock())
        path = self.base/"frozen"
        path.write_bytes(b"profile")
        cli = SimpleNamespace(binary=Path("misaka"), release={}, prefix=["misaka"], profile=path,
                              digest=a.sha256(path.read_bytes()).digest())
        self.enterContext(patch.object(a, "check_cli"))
        send = self.enterContext(patch.object(a.subprocess, "check_output"))
        send.return_value = a.canonical(dict(transactionIds=[self.txid]))
        record = a.send_record(self.req, result)
        return result, send, record, lambda: a.send_original(cli,self.base,self.req,result,record,check or Mock())

    def test_spend_during_cli_verification_stops_before_send_intent(self):
        check = Mock()
        result, send, record, call = self.send_fixture(check)
        with patch.object(a, "check_cli", side_effect=lambda *_: setattr(check, "side_effect", ValueError("spent"))):
            self.assertRaisesRegex(ValueError, "spent", call)
            send.assert_not_called()
            self.assertFalse((self.root/"submit.json").exists())

    def test_submit_does_not_confirm_acceptance_or_resend(self):
        result, send, record, call = self.send_fixture()
        self.assertEqual(call(), a.acknowledged(record))
        self.assertNotIn("--key-file", send.call_args.args[0])
        self.assertEqual(send.call_args.args[0][-4:-1], ["mining","submit-paid-hex64","--packet"])
        self.assertRaisesRegex(ValueError,"already attempted",call)
        self.assertEqual(send.call_count,1)

    def test_timeout_preserves_submission_intent_without_response(self):
        result, send, record, call = self.send_fixture()
        send.side_effect = TimeoutError()
        self.assertRaises(TimeoutError,call)
        self.assertEqual(a.read_record(self.root/"submit.json"),record)
        self.assertFalse((self.root/"response.json").exists())
        self.assertRaisesRegex(ValueError,"already attempted",call)
        self.assertEqual(send.call_count,1)

    def test_wrong_signed_hash_and_wrong_id_rejected_before_send(self):
        result, send, record, call = self.send_fixture()
        with patch.dict(record, signedHash="11"*64):
            self.assertRaises(ValueError,call)
        with patch.dict(result["receipt"], transactionId="22"*64):
            self.assertRaises(ValueError,call)
        send.assert_not_called()

    def test_delivery_keeps_signed_bytes_terms_and_epoch(self):
        signed, _, record, _ = self.send_fixture()
        later = dict(self.req, tip="44"*64, parent=self.req["tip"], daa=32001, virtual=32002)
        delivery = a.send_record(self.req, signed, later)
        self.assertEqual(delivery["signedHash"], record["signedHash"])
        self.assertNotEqual(delivery["deliveryPacketSha256"], record["packetSha256"])
        self.assertEqual(a.delivery_packet(signed, later)["transactions"], signed["packet"]["transactions"])
        for bad in (dict(later, ownerPublic="22"*2592), dict(later, decisionBlock="44"*64),
                    dict(later, virtual=33520), self.req):
            self.assertRaises(ValueError, a.send_record, self.req, signed, bad)
        with patch.object(a.c, "block", return_value=dict(header=dict(daaScore=32000),
                verboseData=dict(selectedParentHash=self.req["parent"]))), patch(
                "testnet12_selected_carrier.selected_group", return_value=("accepted",)) as group:
            peer = SimpleNamespace(call=lambda name: dict(sink=later["tip"]))
            self.assertRaises(ValueError, a.check_descendant, peer, self.req, later, signed)
            group.return_value = None
            a.check_descendant(peer, self.req, later, signed)

    def test_controller_cannot_resend_after_issuer_accepts_and_response_disappears(self):
        self.check_lost_response(False)

    def test_single_window_submission_cannot_repeat(self):
        self.check_lost_response(True)

    def check_lost_response(self, fresh):
        import testnet12_mad2_assignment_follow as follow

        db = self.base/"admission"
        db.touch()
        args = SimpleNamespace(db=db, candidate="fixture")
        issuer = dict(a.gate.IDENTITY, sourceCommit=SOURCE)
        live = dict(before=dict(checkpoint={}, nodes=[]), history={}, models={}, serviceObservations={launch.IBM:issuer})
        result = dict(decisionVerified=True, matchingPeers=4, selectedBlock=self.req["tip"], selectedParent=self.req["parent"],
                      selectedDaa=32000, virtualDaa=32001, feeSompi=287337,
                      **{k:self.req[k] for k in ("decisionMarker","decisionBlock","descriptor","modelViewSha256","ownerPublic")})
        self.enterContext(patch.object(a.c, "pinned_candidate", return_value={"descriptor":result["descriptor"]}))
        self.enterContext(patch.object(a.capital, "collect", return_value=result))
        self.enterContext(patch.object(a, "verify_owner"))
        self.enterContext(patch("smol_fee_budget.check_unreserved"))
        signed, send, record, cli_call = self.send_fixture()

        def invoke(host, expected, action, raw):
            self.assertEqual((host,expected), ("IBM",issuer))
            request = a.document(raw)
            if action == "assignment":
                self.assertEqual(request, dict(self.req,reopenOnly=False))
                return a.canonical(signed)
            self.assertEqual(action,"assignment-submit")
            self.assertEqual(request,dict(original=dict(self.req,reopenOnly=True),tip=self.req["tip"],submission=record))
            self.assertEqual(cli_call(),a.acknowledged(record))
            raise TimeoutError()

        def run(operation):
            return operation(args, range(4), self.quote, observe=lambda:deepcopy(live), invoke=invoke)

        self.assertRaisesRegex(ValueError, "prepare", run, a.submit)
        if fresh:
            self.assertRaises(TimeoutError, run, a.prepare_and_submit)
            self.assertRaisesRegex(ValueError, "reconciliation", run, a.prepare_and_submit)
        else:
            self.assertFalse(run(a.prepare)["submitted"])
            self.assertRaises(TimeoutError,run,a.submit)
        self.assertRaisesRegex(ValueError,"already attempted",run,a.submit)
        self.assertRaisesRegex(ValueError,"already attempted",run,a.prepare)
        self.assertEqual(follow.original(db),(self.req,record,False))
        self.assertEqual(a.read_record(self.root/"response.json"),a.acknowledged(record))
        self.assertEqual(send.call_count,1)
