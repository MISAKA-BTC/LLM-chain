"""No network, custody access or private material."""
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch

import testnet12_mad2_issuer as op
from testnet12_mad2_follow import SERVICE_SEATS
from review_smol_committee_terms import consent_messages, EVIDENCE_WINDOW, SEAT_PRINCIPAL, SERVICE_DURATION


class Issuer(TestCase):
    def setUp(self):
        self.base = Path(self.enterContext(TemporaryDirectory()))
        self.enterContext(patch.object(op.bundle, "PACKET", self.base / "first" / "heartbeat.json"))
        self.tip = "01"*64
        self.pins = dict(prior={}, release={}, preview="", launcher="")
        self.expected = dict(unit=op.UNITS["IBM"], profileSha256="02"*32, activationDaa=32000)
        self.verify = self.enterContext(patch.object(op.bundle, "inspect", return_value=self.expected))
        self.enterContext(patch.object(op.bundle.launch, "check_file"))
        self.enterContext(patch.object(op, "MANIFEST", SERVICE_SEATS))
        self.fees = self.enterContext(patch.object(op, "check_tip_fees"))
        self.custody = self.enterContext(patch.object(op, "custody"))
        self.rpc = self.enterContext(patch.object(op.carriers, "WsRpc")).return_value
        self.dag = dict(sink=self.tip, network="testnet-12", virtualDaaScore=32001, virtualParentHashes=[self.tip])
        self.read = self.enterContext(patch.object(op.carriers, "synced_dag_info", return_value=self.dag))
        self.native = self.enterContext(patch.object(op.subprocess, "check_output"))
        self.enterContext(patch.object(op.carriers, "EnrollmentCli", return_value=SimpleNamespace(
            first={"activation_daa": 32000}, pinned_command=lambda action, tip: [action, tip])))
        seats = consent_messages(32000, SERVICE_SEATS.read_bytes())
        self.review = dict(serviceBondSompi=SEAT_PRINCIPAL, serviceUntilExclusive=32000+SERVICE_DURATION,
                           evidenceWindowDaa=EVIDENCE_WINDOW, seats=seats,
                           admissionPlan=op.document(SERVICE_SEATS.read_bytes())["planId"])
        self.row = dict(slot=0, message=seats[0]["message"])
        self.native.side_effect = [op.canonical(self.review), op.canonical(dict(self.row, signatureHex="01"*4627))]

    def execute(self, action, **data):
        return op.execute("IBM", self.pins, self.expected, action, op.canonical(dict(tip=self.tip, **data)))

    def test_existing_pair_never_reenters_signer(self):
        pair = self.base / "first-signed-pair.json"
        pair.touch(mode=0o600)
        for dangling in (False, True):
            if dangling:
                pair.unlink()
                pair.symlink_to(self.base / "missing")
            with self.subTest(dangling=dangling), self.assertRaisesRegex(ValueError, "recover the original"):
                self.execute("issue")
        self.fees.assert_not_called()
        self.native.assert_not_called()
        self.custody.assert_not_called()

    def test_stop_before_owner_or_issuer_signing_if_first_inputs_changed(self):
        self.fees.side_effect = ValueError("changed grant")
        for action, data in (("owner", self.row), ("review", {}), ("issue", {})):
            with self.subTest(action=action), self.assertRaisesRegex(ValueError, "changed grant"):
                self.execute(action, **data)
        self.assertEqual(self.fees.call_count, 3)
        self.fees.assert_called_with(self.rpc, self.tip, self.dag["virtualDaaScore"])
        self.native.assert_not_called()
        self.custody.assert_not_called()

    def test_unfinished_hold_prevents_both_signing_roles(self):
        (self.base/op.FIRST_HOLD).symlink_to("missing")
        for action, data in (("owner", self.row), ("issue", {})):
            self.assertRaisesRegex(ValueError, "retained first", self.execute, action, **data)
        self.native.assert_not_called()
        self.custody.assert_not_called()

    def test_owner_command_and_review_are_pinned(self):
        self.assertEqual(op.document(self.execute("owner", **self.row))["slot"], 0)
        self.custody.assert_called_once_with(op.owner_path("IBM", 0))
        command = self.native.call_args.args[0]
        self.assertEqual(command[:2], ["sign-mad2-service-bond", self.tip])
        self.assertEqual(command[-1], str(op.owner_path("IBM", 0)))
        self.assertEqual(self.verify.call_count, 3)

    def test_wrong_host_message_or_unsupported_operation(self):
        for slot in (True, -1, 1, 2, 3, 4):
            self.assertRaises(ValueError, self.execute, "owner", slot=slot, message=self.row["message"])
        for action in ("submit", "vote", "release"):
            self.assertRaises(ValueError, self.execute, action)
        self.native.assert_not_called()
        self.assertRaisesRegex(ValueError, "wrong approved", self.execute, "owner", slot=0, message="ff"*64)
        self.custody.assert_not_called()
        self.assertEqual(self.native.call_count, 1)

    def test_owner_stops_after_review_before_signing(self):
        for change in (dict(virtualParentHashes=[self.tip, "bb"*64]), dict(sink="ab"*64), dict(virtualDaaScore=32002), dict(network="testnet-13")):
            with self.subTest(change=change):
                self.native.reset_mock()
                self.native.side_effect = [op.canonical(self.review), op.canonical(self.row)]
                self.read.side_effect = [self.dag, dict(self.dag, **change)]
                self.assertRaisesRegex(ValueError, "tip moved", self.execute, "owner", **self.row)
                self.assertEqual(self.native.call_count, 1)

    def test_fee_issuer_stops_after_carriage_before_issue(self):
        self.enterContext(patch.object(op, "pinned_carriage", return_value=dict(parent="03"*64, root="04"*64)))
        self.enterContext(patch.object(op.carriers, "block", return_value=dict(header=dict(palwStateRoot="04"*64))))
        issue = self.enterContext(patch.object(op, "issue", return_value=b"test"))
        self.read.side_effect = [self.dag, dict(self.dag, sink="ab"*64)]
        self.assertRaisesRegex(ValueError, "tip moved", self.execute, "issue")
        issue.assert_not_called()

    def test_parent_order_is_not_a_change(self):
        first = dict(self.dag, virtualParentHashes=[self.tip, "bc"*64])
        other = dict(first, virtualParentHashes=list(reversed(first["virtualParentHashes"])))
        self.read.side_effect = [first, other, other]
        self.assertEqual(op.document(self.execute("owner", **self.row))["slot"], 0)

    def test_after_signature_no_export_if_clock_changes(self):
        self.read.side_effect = [self.dag, self.dag, dict(self.dag, virtualDaaScore=32002)]
        self.assertRaisesRegex(ValueError, "tip moved", self.execute, "owner", **self.row)
        self.assertEqual(self.native.call_count, 2)

    def test_issuer_only_on_one_host_and_matching_carriage(self):
        self.assertRaisesRegex(ValueError, "wrong fee host", op.execute, "Host95", self.pins,
                               dict(self.expected, unit=op.UNITS["Host95"]), "issue", op.canonical(dict(tip=self.tip)))
        self.enterContext(patch.object(op, "pinned_carriage", return_value=dict(parent="03"*64, root="04"*64)))
        self.enterContext(patch.object(op.carriers, "block", return_value=dict(header=dict(palwStateRoot="04"*64))))
        issue = self.enterContext(patch.object(op, "issue", return_value=b"test"))
        self.assertEqual(self.execute("issue"), b"test")
        args = issue.call_args.args[0]
        self.assertIsNone(args.db)
        self.assertEqual(args.borsh_port, 26313)
        self.assertEqual(args.cli, op.bundle.ROOT / "misaka")
        self.custody.assert_called_once_with(Path(op.PAYER))

    def test_only_ibm_can_prepare_model_fees(self):
        prepare = self.enterContext(patch("testnet12_mad2_model_fees.issue", return_value=b"model"))
        self.assertRaisesRegex(ValueError, "wrong fee host", op.execute, "Host95", self.pins,
                               dict(self.expected, unit=op.UNITS["Host95"]), "model-fees", op.canonical(dict(tip=self.tip)))
        prepare.assert_not_called()
        self.enterContext(patch.object(op, "pinned_carriage", return_value=dict(parent="03"*64, root="04"*64)))
        self.enterContext(patch.object(op.carriers, "block", return_value=dict(header=dict(palwStateRoot="04"*64))))
        self.assertEqual(self.execute("model-fees"), b"model")
        self.assertIsNone(prepare.call_args.args[0].db)
        self.custody.assert_called_once_with(Path(op.PAYER))

    def test_ballot_action_routes_only_the_local_slot(self):
        import testnet12_mad2_ballots as ballots
        freeze = self.enterContext(patch.object(op.carriers, "freeze_file"))
        sign = self.enterContext(patch.object(ballots, "sign_local", return_value=b"test vote"))
        self.assertRaisesRegex(ValueError, "wrong model ballot seat", self.execute, "ballot", slot=1)
        sign.assert_not_called()
        self.assertEqual(self.execute("ballot", slot=0), b"test vote")
        self.assertEqual(sign.call_args.args[0], "IBM")
        self.assertEqual(freeze.call_args.args[:2], (op.CANDIDATE, (op.carriers.CANDIDATE,)))
        self.assertEqual(self.verify.call_count, 2)
        self.custody.assert_not_called()

    def test_first_assignment_uses_only_ibm_and_its_selected_carriage(self):
        prepare = self.enterContext(patch("testnet12_mad2_assignment.issue", return_value=b"checked"))
        self.assertRaisesRegex(ValueError, "wrong fee host", op.execute, "seat7", self.pins,
                               dict(self.expected, unit=op.UNITS["seat7"]), "assignment", op.canonical(dict(tip=self.tip)))
        self.enterContext(patch.object(op, "pinned_carriage", return_value=dict(parent="03"*64, root="04"*64)))
        head = self.enterContext(patch.object(op.carriers, "block", return_value=dict(header=dict(palwStateRoot="05"*64))))
        self.assertRaisesRegex(ValueError, "wrong committed parent", self.execute, "assignment")
        prepare.assert_not_called()
        head.return_value["header"]["palwStateRoot"] = "04"*64
        self.assertEqual(self.execute("assignment"), b"checked")
        self.fees.assert_not_called()
        self.assertEqual(prepare.call_args.args[0].parent, "03"*64)
        self.assertEqual(prepare.call_args.args[4], self.expected)

    def test_assignment_submission_does_not_open_a_second_signing_path(self):
        issue = self.enterContext(patch("testnet12_mad2_assignment.issue", return_value=b"submitted"))
        self.enterContext(patch.object(op, "pinned_carriage", return_value=dict(parent="03"*64, root="04"*64)))
        self.enterContext(patch.object(op.carriers, "block", return_value=dict(header=dict(palwStateRoot="04"*64))))
        original = dict(tip=self.tip, reopenOnly=False)
        self.assertRaisesRegex(ValueError, "invalid first assignment", self.execute,
                               "assignment-submit", original=original, submission={})
        issue.assert_not_called()
        original["reopenOnly"] = True
        self.assertEqual(self.execute("assignment-submit", original=original, submission={"id":1}), b"submitted")
        self.assertEqual(issue.call_args.kwargs["submission"], {"id":1})
        self.custody.assert_not_called()
