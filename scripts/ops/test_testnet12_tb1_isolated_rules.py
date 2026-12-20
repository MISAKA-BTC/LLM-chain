import json
from hashlib import sha256
from unittest import TestCase

import testnet12_tb1_isolated_rules as isolated


class IsolatedRuleTest(TestCase):
    def setUp(self):
        self.summary = dict(network="devnet-1", genesis="01"*64, predecessorPlan="02"*64,
                            manifestSha256="03"*32, capacityPolicy=isolated.tb.ADOPTED_STAGE_POLICY_ID,
                            shortCourtProfile=False, build=dict(privateIntegrationConfig=True),
                            recoveryDaa=40, consensusParamsId="04"*32, consensusScheduleId="05"*32)
        self.trial = json.loads((isolated.gen.preview.E/"tb1-calendar-1220.json").read_bytes())["trials"]["early"]

    def derive(self, summary, daa=141):
        return isolated.descriptor(summary, "03"*32, self.trial, daa)

    def test_private_identity_and_activation_only(self):
        rules = self.derive(self.summary)
        self.assertEqual(rules["genesis"], self.summary["genesis"])
        self.assertEqual(rules["activation_daa"], 141)
        self.assertEqual(rules["max_shift"], 15)
        self.assertNotIn("anchor", rules)
        self.assertNotEqual(self.trial["activation"], rules["activation_daa"])
        with self.assertRaises(ValueError):
            self.derive(self.summary, 40)
        for key, value in [("network", "testnet-12"), ("genesis", isolated.tb.GENESIS),
                           ("predecessorPlan", isolated.tb.PREDECESSOR), ("manifestSha256","01"*32),
                           ("shortCourtProfile", True), ("tb1Generation",{}), ("build",dict(privateIntegrationConfig=False))]:
            with self.assertRaises(ValueError):
                self.derive(dict(self.summary, **{key:value}))

    def test_after_reopen_only_expected_fence_may_change(self):
        rules = self.derive(self.summary)
        descriptor = dict(rules=rules, id=isolated.gen.rule_id(rules), inputSha256=sha256(isolated.canonical(rules)).hexdigest())
        after = dict(self.summary, consensusParamsId="06"*32, consensusScheduleId="07"*32, tb1Generation=descriptor)
        isolated.compare(self.summary, rules, after)
        for change in [dict(genesis="08"*64),dict(tb1Generation=dict(descriptor,id="02"*64)),
                       dict(consensusScheduleId=self.summary["consensusScheduleId"])]:
            with self.assertRaises(ValueError):
                isolated.compare(self.summary, rules, dict(after, **change))
