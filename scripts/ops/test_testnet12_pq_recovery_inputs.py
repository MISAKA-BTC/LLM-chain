from contextlib import redirect_stderr
import hashlib
from io import StringIO
import json
import unittest
from unittest.mock import MagicMock, patch

from testnet12_pq_recovery_inputs import ENROLLMENT_FIELDS, T12_GENESIS, check, commitments, compare_enrollment, main, read_evidence, template


def digest(byte):
    return (bytes([byte]) * 64).hex()


def filled(n=4):
    data = template()
    data.update(
        genesis=T12_GENESIS,
        network=hashlib.blake2b(
            b"\x0a\x00\x00\x00\x00\x00\x00\x00testnet-12" + bytes.fromhex(T12_GENESIS),
            key=b"misaka-palw/attempt-v2/network-domain/v1",
        ).hexdigest(),
        prior_policy=digest(1),
        crypto_generation=2,
        roster_generation=3,
        seats=[
            {
                "seat": digest(i),
                "operator": digest(i + 20),
                "slh_public_key": digest(i + 40),
                "possession_evidence": digest(i + 60),
                "independence_evidence": digest(i + 80),
            }
            for i in range(10, 10 + n)
        ],
    )
    data["plan"].update(
        restrictions=digest(4), frozen_policy=digest(5),
        successor_policy=digest(6), successor_descriptor=digest(7), minimum_notice=8,
    )
    data["capacity"] = {
        "max_frame_bytes": 100_000,
        "freeze": {
            "payer_policy": "ML-DSA-87", "carrier_transient_mass": 31_136, "reserved_transient_mass": 400,
        },
        "activation": {"carrier_transient_mass": 131_924, "reserved_transient_mass": 400},
    }
    refs = commitments(data)
    data["roster_commitment"] = refs["roster_commitment"]
    data["plan"]["commitment"] = refs["plan_commitment"]
    return data


class RecoveryInputsTest(unittest.TestCase):
    def test_template_and_unknown_fields_do_not_pass(self):
        with self.assertRaises(ValueError):
            check(template())
        data = filled()
        data["seats"][0]["secret_seed"] = "sensitive-example"
        with self.assertRaises(ValueError) as caught:
            check(data)
        self.assertNotIn("sensitive-example", str(caught.exception))

    def test_unsigned_report_uses_canonical_layout_and_contains_only_aggregates(self):
        data = filled()
        result = check(data)
        self.assertEqual(result, {
            "status": "unsigned_preparation_only",
            "authorization_verified": False,
            "roster_seats": 4,
            "quorum": 3,
            "frames": 1,
            "framed_vote_bytes": 89_519,
            "slh_signature_bytes": 89_376,
            "declared_remaining_transient_mass": {"freeze": 110_388, "activation": 9_600},
        })
        data["capacity"]["max_frame_bytes"] = 59_726
        result = check(data)
        self.assertEqual((result["frames"], result["framed_vote_bytes"]), (2, 89_659))

    def test_commitments_bind_order_generation_and_plan(self):
        for field in ("roster_generation", "crypto_generation"):
            data = filled()
            data[field] += 1
            with self.assertRaisesRegex(ValueError, "commitment"):
                check(data)
        data = filled()
        data["seats"][0], data["seats"][1] = data["seats"][1], data["seats"][0]
        with self.assertRaisesRegex(ValueError, "roster_commitment"):
            check(data)
        data = filled()
        data["plan"]["successor_policy"] = digest(11)
        with self.assertRaisesRegex(ValueError, "plan.commitment"):
            check(data)

    def test_duplicate_malformed_and_ambiguous_values_fail(self):
        for field in ("seat", "operator", "slh_public_key", "possession_evidence", "independence_evidence"):
            data = filled()
            data["seats"][1][field] = data["seats"][0][field]
            with self.assertRaisesRegex(ValueError, "duplicate"):
                check(data)
        for field, value in (("crypto_generation", True), ("roster_generation", -1), ("network", digest(2)), ("genesis", digest(3))):
            data = filled()
            data[field] = value
            with self.assertRaises(ValueError):
                check(data)
        data = filled()
        data["seats"][0]["slh_public_key"] = "AB" * 64
        with self.assertRaisesRegex(ValueError, "canonical lowercase"):
            check(data)

    def test_five_votes_and_dual_freeze_witness_cannot_fit(self):
        seven = filled(7)
        seven["capacity"] = None
        with self.assertRaisesRegex(ValueError, "5 SLH signatures alone require 595840.*500000.*95840"):
            check(seven)
        data = filled()
        data["capacity"]["freeze"].update(
            payer_policy="ML-DSA-87 AND SLH-DSA-SHAKE-256s", carrier_transient_mass=150_000,
        )
        with self.assertRaisesRegex(ValueError, "freeze:.*cannot fit"):
            check(data)

    def test_activation_accounts_for_reserved_mass_and_fixed_fee_witness(self):
        data = filled()
        data["capacity"]["activation"]["reserved_transient_mass"] += 9_600
        self.assertEqual(check(data)["declared_remaining_transient_mass"]["activation"], 0)
        data["capacity"]["activation"]["reserved_transient_mass"] += 1
        with self.assertRaisesRegex(ValueError, "activation:.*cannot fit"):
            check(data)
        data["capacity"]["activation"]["carrier_transient_mass"] = 100_000
        with self.assertRaisesRegex(ValueError, "activation.carrier_transient_mass"):
            check(data)


class RecoveryEnrollmentAuditTest(unittest.TestCase):
    def setUp(self):
        self.data = filled()
        self.audit = {
            "version": 1,
            "selected_parent": digest(81),
            "selected_state": digest(82),
            "authority": "t12_activation_manifest",
            "authority_reference": digest(83),
            "enrollment": json.loads(json.dumps({k: self.data[k] for k in ENROLLMENT_FIELDS})),
        }

    def compare(self, *, audit_pin=None, packet_pin=None, parent=None, state=None):
        raw = json.dumps(self.audit).encode()
        digest_pin = hashlib.sha256(raw).hexdigest()
        return compare_enrollment(
            {"recovery": self.data, "enrollmentEvidence": packet_pin or digest_pin}, raw,
            audit_sha256=audit_pin or digest_pin, selected_parent=parent or digest(81), selected_state=state or digest(82),
        )

    def test_recovery_cli_hides_file_errors_and_bounds_reads(self):
        size_limit = 64 << 20
        path = MagicMock()
        stream = path.open.return_value.__enter__.return_value
        oversized = MagicMock()
        oversized.__len__.return_value = size_limit + 1
        stream.read.return_value = oversized
        with self.assertRaisesRegex(ValueError, "record too large"):
            read_evidence(path)
        stream.read.assert_called_once_with(size_limit + 1)

        argv = ["preparation", "audit", "--audit-sha256", "a" * 64,
                "--selected-parent", digest(81), "--selected-state", digest(82)]
        output = StringIO()
        with patch("testnet12_pq_recovery_inputs.read_evidence", side_effect=OSError("example-secret")), \
                redirect_stderr(output):
            self.assertEqual(main(argv), 2)
        self.assertEqual(output.getvalue(), "invalid or unavailable recovery evidence\n")

    def test_matches_only_pinned_audit_and_does_not_authorize(self):
        report = self.compare()
        self.assertEqual(report["status"], "matched_independent_enrollment_audit")
        self.assertIs(report["authorization_verified"], False)
        self.assertEqual(report["selected_parent"], digest(81))
        self.assertEqual(report["declared_remaining_transient_mass"]["activation"], 9_600)
        with self.assertRaisesRegex(ValueError, "SHA-256 pin mismatch"):
            self.compare(audit_pin="ab" * 32)
        with self.assertRaisesRegex(ValueError, "enrollment audit reference mismatch"):
            self.compare(packet_pin="ab" * 32)
        with self.assertRaisesRegex(ValueError, "wrong selected_parent"):
            self.compare(parent=digest(84))
        with self.assertRaisesRegex(ValueError, "wrong selected_state"):
            self.compare(state=digest(84))

    def test_compares_order_evidence_and_authorized_plan(self):
        enrollment = self.audit["enrollment"]
        seats = enrollment["seats"]
        seats.reverse()
        with self.assertRaisesRegex(ValueError, "mismatch in seats"):
            self.compare()
        seats.reverse()
        seats[0]["possession_evidence"] = digest(99)
        with self.assertRaisesRegex(ValueError, "mismatch in seats"):
            self.compare()
        seats[0]["possession_evidence"] = self.data["seats"][0]["possession_evidence"]
        enrollment["plan"]["successor_descriptor"] = digest(99)
        with self.assertRaisesRegex(ValueError, "mismatch in plan"):
            self.compare()
        self.audit["authority"] = "legacy_freeze"
        with self.assertRaisesRegex(ValueError, "unrecognized plan authority"):
            self.compare()


if __name__ == "__main__":
    unittest.main()
