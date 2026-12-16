"""Reject additional carrier funding before either native builder can sign."""
import json
import unittest
from types import SimpleNamespace
from unittest.mock import Mock, patch

from smol_admission_carriers import prepare


class ProposalFundingTests(unittest.TestCase):
    def test_third_disclosure_fee_is_not_a_two_carrier_request(self):
        for override in (None, "node.json"):
            for extra in ({}, {"disclosureFee": {"fee_cap": 1}}):
                with self.subTest(override=override, extra=extra):
                    args = SimpleNamespace(stage="proposal", history=None, request=Mock(), override_params_file=override)
                    args.request.read_text.return_value = json.dumps({"fees": [{}, {}], "canonicalWork": extra})
                    rpc = Mock()
                    with patch("smol_admission_carriers.subprocess.run") as sign:
                        with self.assertRaisesRegex(ValueError, "extra disclosure fee"):
                            prepare(args, rpc)
                        sign.assert_not_called()
                    self.assertEqual(rpc.mock_calls, [])
