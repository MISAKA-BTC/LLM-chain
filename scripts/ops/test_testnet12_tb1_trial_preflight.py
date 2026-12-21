from copy import deepcopy
from hashlib import sha256
from pathlib import Path
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_tb1_continuous_setup as fixtures
import testnet12_tb1_common_search as search
import testnet12_tb1_trial_preflight as preflight


class TrialPreflight(TestCase):
    @classmethod
    def setUpClass(cls):
        data = preflight.document((preflight.isolated.gen.preview.E/"tb1-calendar-1220.json").read_bytes())
        cls.witness = search.search(data, (316,))

    def setUp(self):
        self.fixture = fixtures.ContinuousSetupTest()
        self.addCleanup(self.fixture.doCleanups)
        self.fixture.setUp()
        self.template = self.fixture.plan
        del self.template["roleTermsHex"]
        for row in self.template["candidates"]:
            del row["source"], row["split"]
        rules = preflight.isolated.descriptor(
            self.template["before"], sha256(self.fixture.manifest).hexdigest(), self.witness, 141,
        )
        self.template["installed"]["tb1Generation"] = dict(
            rules=rules, id=preflight.holders.tb.generation_rule_id(rules),
            inputSha256=sha256(preflight.canonical(rules)).hexdigest(),
        )

    def assemble(self):
        fs = SimpleNamespace(f_bavail=12, f_frsize=1 << 30)
        with patch.object(preflight.setup.os, "statvfs", return_value=fs):
            return preflight.assemble(self.template, self.fixture.manifest, self.witness, 120)

    def test_fresh_private_opening_is_bound_to_the_actual_predecessor_and_current_seats(self):
        t = self.template
        materials = {r["bond"]: r["material"] for r in t["candidates"]}
        def create(seats):
            return preflight.opening(self.fixture.manifest, t["before"], t["installed"], t["predecessor"],
                                     materials, seats=seats, valid_from=141, exposure=100_000_000)
        t["proposal"] = create([0, 1, 2, 3])
        self.assertEqual(t["proposal"], create([3, 1, 0, 2]))
        plan, cap = self.assemble()
        self.assertFalse(cap["signingAuthorized"])
        self.assertEqual(plan["proposal"]["stableAnchor"], t["before"]["genesis"])
        self.assertEqual(plan["proposal"]["serviceUntilExclusive"], 457)
        self.assertEqual(plan["roleTermsHex"][128:256], t["installed"]["tb1Generation"]["id"])
        with self.assertRaisesRegex(ValueError, "four opening"):
            create([0, 0, 1, 2])
        with patch.dict(t["predecessor"], premineTxid="cd"*64), self.assertRaisesRegex(ValueError, "predecessor"):
            create([0, 1, 2, 3])

    def test_builds_existing_prepare_duty_input_without_installing_authority(self):
        original = deepcopy(self.template)
        plan, capacity = self.assemble()
        self.assertEqual(self.template, original)
        self.assertFalse(self.fixture.calls)
        self.assertEqual(len(plan["proposal"]["seats"]), 4)
        self.assertEqual(len(plan["candidates"]), 8)
        self.assertEqual(plan["successors"], 6)
        self.assertEqual(plan["proposal"]["serviceUntilExclusive"], 141+316)
        self.assertEqual(capacity["rolesIndexedFreeBytes"], 6084)
        self.assertFalse(capacity["splitChecked"] or capacity["signingAuthorized"])

        self.fixture.plan = plan
        scratch = Path(plan["manifest"]).parent / "preflight"
        scratch.mkdir(mode=0o700)
        authority = preflight.setup.Authority("misaka", plan, scratch)
        fs = SimpleNamespace(f_bavail=12, f_frsize=1 << 30)
        with patch.object(preflight.setup.os, "statvfs", return_value=fs):
            requests, report = preflight.setup.review("prepare-duty", plan, self.fixture.manifest, authority)
        self.assertEqual(set(requests), set(range(8)))
        self.assertTrue(all("duty-keys.prepared.json" in outputs for outputs in requests.values()))
        self.assertFalse(report["allSignaturesVerified"] or report["runtimeConfigurationInstalled"])

    def test_refuses_old_duty_split_and_unrelated_installed_rule(self):
        with patch.dict(self.template, roleTermsHex="old"), self.assertRaisesRegex(ValueError, "fresh"):
            self.assemble()
        with patch.dict(self.template["candidates"][0], split={}), self.assertRaisesRegex(ValueError, "public candidate"):
            self.assemble()
        rules = self.template["installed"]["tb1Generation"]["rules"]
        with patch.dict(rules, activation_daa=142), self.assertRaisesRegex(ValueError, "activate after"):
            self.assemble()
