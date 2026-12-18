"""Exercise an incomplete test profile without issuing requests, signatures or payments."""
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import testnet12_mad2_prepare as prep
from test_testnet12_public_fence_preflight import snapshot


class Standalone(unittest.TestCase):
    def setUp(self):
        plan = prep.read_manifest(31001, prep.SERVICE_SEATS.read_bytes())["planId"]
        self.old = dict(palw_common_duty=dict(model_governance=dict(admission_plan=plan, service_until_exclusive=28714)))
        before = snapshot(31000, 31002, "a"*128)
        for node in before["nodes"]:
            node["selectedDaa"] = 31000
        candidate = dict(blue=31102, daa=31002, parents=["a"*128], palwStateRoot="e"*128)
        view = dict(candidate=candidate, nativePostStateRoot="e"*128, kernel={}, courtRows=91,
                    history=prep.gate.history_counts({}))
        self.tip = dict(before=before, after=deepcopy(before), matchingPeers=4, diagnosticOnly=True,
                        activationAllowed=False, crossingVerified=False, signingAuthorized=False, atomicSnapshot=False,
                        peerViews=[dict(peer=str(i), importEpoch=0, **deepcopy(view)) for i in range(4)], **view)

    def prepare(self, activation=31001, digest=None):
        prior, tip = json.dumps(self.old).encode(), json.dumps(self.tip).encode()
        with patch.object(prep.gate, "PROFILE_SHA256", sha256(prior).hexdigest()):
            return prep.prepare(prior, tip, digest or sha256(tip).hexdigest(), activation)

    def test_anchored_to_native_post_state_with_absolute_terms(self):
        raw, report = self.prepare()
        overlay = json.loads(raw)
        stage = overlay.pop(prep.first.STAGE)
        self.assertEqual(overlay, self.old)
        self.assertEqual(stage["adoption_anchor"]["palw_state"], self.tip["candidate"]["palwStateRoot"])
        self.assertNotEqual(stage["adoption_anchor"]["palw_state"], self.tip["before"]["checkpoint"]["palwCommitment"])
        self.assertEqual((report["serviceUntilExclusive"], report["ordinaryReleaseDaa"]), (35097, 35161))
        self.assertTrue(report["diagnosticOnly"])
        self.assertFalse(any(report[k] for k in ("nativeChecked", "crossingVerified", "ownerConsentVerified")))
        self.assertEqual(self.prepare(), (raw, report))
        _, later = self.prepare(31002)
        for field in ("profileSha256", "consentMessagesSha256", "stageId"):
            self.assertNotEqual(report[field], later[field])

    def test_wrong_hash_stale_capture_and_disagreement(self):
        with self.assertRaisesRegex(ValueError, "wrong_tip_receipt"):
            self.prepare(digest="0"*64)
        for activation in (True, 31000, 31003):
            with self.subTest(activation=activation), self.assertRaises(ValueError):
                self.prepare(activation)
        self.tip["peerViews"][1]["candidate"]["blue"] += 1
        with self.assertRaisesRegex(ValueError, "individual_tip_views_differ"):
            self.prepare()

    def test_reject_nonempty_history_and_different_committee(self):
        self.tip["history"]["activity"] = 1
        with self.assertRaisesRegex(ValueError, "missing_or_used_history"):
            self.prepare()
        self.tip["history"]["activity"] = 0
        self.old["palw_common_duty"]["model_governance"]["admission_plan"] = "b"*128
        with self.assertRaisesRegex(ValueError, "different_service_plan"):
            self.prepare()

    def test_publish_complete_file_without_overwriting_a_previous_review(self):
        raw, report = self.prepare()
        with tempfile.TemporaryDirectory() as directory:
            path = prep.save(Path(directory), raw)
            self.assertEqual(path.name, f'mad2-{report["profileSha256"]}.json')
            self.assertEqual(path.read_bytes(), raw)
            self.assertEqual(path.stat().st_mode & 0o077, 0)
            path.write_bytes(b"keep")
            with self.assertRaises(FileExistsError):
                prep.save(Path(directory), raw)
            self.assertEqual(path.read_bytes(), b"keep")
            self.assertEqual(list(Path(directory).iterdir()), [path])
