import json
from pathlib import Path
import unittest

from assemble_testnet12_paid_profile import assemble


ROOT = Path(__file__).resolve().parents[2]


class InitialPaidProfileTests(unittest.TestCase):
    def test_node_fixture_and_boundary_relocation(self):
        manifest = (ROOT / 'docs/evidence/palw/testnet12-mad2-service-seats-public.json').read_bytes()
        fixture = json.loads((ROOT / 'misaka/apps/cli/tests/fixtures/testnet12-paid-review-only.json').read_text())
        self.assertEqual(assemble(100_000, manifest), fixture)
        cut = 30_000
        moved = assemble(cut, manifest)['palw_common_duty']
        expected = fixture['palw_common_duty']
        for key in ('recovery_daa', 'winner_registration_daa'):
            expected[key] = cut
        for key in ('post_final', 'court_clock', 'bond_policy', 'supplier_attribution', 'local_evidence', 'split_filing'):
            expected[key]['from_daa'] = cut
        expected['model_governance'].update(activation_daa=cut, service_until_exclusive=cut + 4096)
        self.assertEqual(moved, expected)
        self.assertEqual(moved['bond_policy']['service_period_daa'], 64)
        self.assertTrue(moved['model_governance']['service_grant'])
