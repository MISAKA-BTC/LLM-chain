"""No live RPC, deployable overrides, signer or funding files."""
from contextlib import redirect_stdout
from copy import deepcopy
from hashlib import sha256
from io import StringIO
import json
from pathlib import Path
import unittest
from unittest.mock import patch

import test_testnet12_public_fence_observe as observations
import testnet12_mad2_first_preflight as check


def encoded(obj):
    return json.dumps(obj).encode()


class FirstEnrollmentPreflight(unittest.TestCase):
    def setUp(self):
        # Intentionally incomplete, synthetic predecessor on a fake genesis.
        identity = dict(genesis="1"*128, params="2"*64, schedule="3"*64)
        governance = dict(activation_daa=24618, service_bond_sompi=20_165_333_013,
                          service_until_exclusive=28714, admission_plan="4"*128)
        self.prior = dict(palw_common_duty=dict(model_governance=governance, recovery_daa=24618,
                                               winner_registration_daa=24618, sentinel=1))
        mock = patch.multiple(check.gate, IDENTITY=identity, PROFILE_SHA256=sha256(encoded(self.prior)).hexdigest())
        mock.start()
        self.addCleanup(mock.stop)
        reader = observations.CandidateObservations()
        reader.setUp()
        self.live = reader.service_capture()
        self.tip = self.live["before"]["checkpoint"]
        self.anchor = dict(block=self.tip["block"], daa_score=self.tip["daa"],
                           blue_score=self.tip["blue"], palw_state="5"*128)
        self.stage = dict(version=1, genesis=identity["genesis"], network=check.network_domain(identity["genesis"]),
                          admission_plan=governance["admission_plan"], activation_daa=self.tip["daa"] + 9,
                          adoption_anchor=self.anchor, prior_params_id=identity["params"],
                          prior_schedule_id=identity["schedule"], prior_identity_id=check.PRIOR_IDENTITY)
        self.candidate = dict(deepcopy(self.prior), palw_mad2_first=self.stage)

    def review(self):
        return check.review(encoded(self.prior), encoded(self.live), encoded(self.candidate))

    def test_missing_candidate_and_malformed_input_exit_codes(self):
        read_bytes = Path.read_bytes
        for live, rc in ((encoded(self.live), 1), (b'{"x":1,"x":2}', 2), (b'{"x":NaN}', 2)):
            inputs = {Path("fixture-profile"): encoded(self.prior), Path("fixture-live"): live}
            def read_fixture(path):
                return inputs[path] if path in inputs else read_bytes(path)
            with patch.object(Path, "read_bytes", read_fixture), redirect_stdout(StringIO()) as out:
                self.assertEqual(check.main(["--profile", "fixture-profile", "--live", "fixture-live"]), rc)
            report = json.loads(out.getvalue())
            self.assertFalse(report["activationAuthorized"])
            if rc == 1:
                self.assertIn("no_candidate", report["blockers"])

    def test_tip_coordinates_do_not_verify_root_identity_or_crossing(self):
        report = self.review()
        self.assertEqual(report["anchorComparison"], "tip_coordinates_only")
        self.assertFalse(report["activationAuthorized"] or report["enrollmentAuthorized"])
        self.assertFalse(report["firstEnrollment"]["crossingParentVerified"])
        self.assertIn("native_overlay_and_fences_unverified", report["blockers"])
        self.assertIn("prospective_parent_state_and_history_unverified", report["blockers"])
        self.assertNotIn("activation_daa", json.dumps(report))

    def test_capture_is_not_a_future_anchor(self):
        self.anchor["blue_score"] += 1
        self.assertIn("anchor_does_not_match_captured_tip", self.review()["blockers"])
        self.anchor.update(block=self.tip["parent"], daa_score=self.tip["parentDaa"],
                           blue_score=self.tip["blue"] - 1, palw_state=self.tip["parentStateRoot"])
        self.assertIn("captured_parent_already_has_a_child", self.review()["blockers"])
        self.stage["activation_daa"] = self.tip["daa"]
        self.assertIn("activation_not_future_at_capture", self.review()["blockers"])

    def test_refuse_history_even_without_authority(self):
        del self.live["authorityObservation"], self.live["reasons"]
        for row in self.live["committedParent"]:
            row["mad2History"]["opening"] = 1
        self.assertIn("missing_or_used_first_enrollment_history", self.review()["blockers"])

    def test_old_capture_or_unpinned_predecessor(self):
        self.live["admissionCaptureVersion"] = 2
        with self.assertRaisesRegex(ValueError, "need_v3"):
            self.review()
        self.prior["changed"] = True
        with self.assertRaisesRegex(ValueError, "wrong_old_profile"):
            self.review()

    def test_other_changes_and_implicit_defaults_rejected(self):
        for key in ("palw_public_gc2", "palw_public_court", "other"):
            with patch.dict(self.candidate, {key: None}), self.assertRaisesRegex(ValueError, "expected_only"):
                self.review()
        with patch.dict(self.candidate["palw_common_duty"], sentinel=True), self.assertRaisesRegex(ValueError, "modified"):
            self.review()
        del self.stage["prior_params_id"]
        with self.assertRaisesRegex(ValueError, "fields"):
            self.review()

    def test_well_formed_but_different_predecessor_identity(self):
        self.stage["prior_identity_id"] = "6" * 64
        with self.assertRaisesRegex(ValueError, "wrong_predecessor_identity"):
            self.review()

    def test_diagnostic_preserves_authority_reasons(self):
        result = self.review()
        self.assertEqual(result["authorityReasons"], self.live["reasons"])
        self.assertEqual(result["predecessorIdentity"], check.PRIOR_IDENTITY)

    def test_descriptor_types_domains_and_bounds(self):
        for row, changes in (
                (self.stage, [("version", True), ("version", 2), ("network", "7"*128), ("genesis", "7"*128),
                              ("prior_params_id", "7"*64), ("prior_schedule_id", "7"*64), ("prior_identity_id", "0"*64),
                              ("prior_identity_id", "7"*128), ("admission_plan", "7"*128), ("activation_daa", 40000.0),
                              ("activation_daa", self.anchor["daa_score"]), ("activation_daa", check.MAX - 4160)]),
                (self.anchor, [("extra", 1), ("block", "0"*128), ("palw_state", "5"*64), ("daa_score", 28713),
                               ("blue_score", True), ("blue_score", check.MAX)])):
            for k, v in changes:
                with self.subTest(field=k, value=v), patch.dict(row, {k: v}), self.assertRaises(ValueError):
                    self.review()

    def test_inclusive_parent_and_last_finite_release(self):
        self.anchor["daa_score"] = 28714
        self.stage["activation_daa"] = check.MAX - 4161
        self.assertIn("anchor_does_not_match_captured_tip", self.review()["blockers"])
