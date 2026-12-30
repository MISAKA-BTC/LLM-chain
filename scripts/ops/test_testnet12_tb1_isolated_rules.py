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

    def test_isolated_restart_requires_separate_rule_identity(self):
        old = self.derive(self.summary)
        start = dict(normal_until_offset=4, from_offset=8, until_offset=10)
        new = isolated.descriptor(self.summary, "03"*32, self.trial, 141, restart=start)
        self.assertEqual(new, dict(old, receipt_calendar=True, restart=start))
        self.assertNotEqual(isolated.gen.rule_id(new), isolated.gen.rule_id(old))
        with self.assertRaises(ValueError):
            isolated.descriptor(self.summary, "03"*32, self.trial, 141, restart=dict(start, from_offset=1))

    def test_after_reopen_only_expected_fence_may_change(self):
        rules = self.derive(self.summary)
        descriptor = dict(rules=rules, id=isolated.gen.rule_id(rules), inputSha256=sha256(isolated.canonical(rules)).hexdigest())
        after = dict(self.summary, consensusParamsId="06"*32, consensusScheduleId="07"*32, tb1Generation=descriptor)
        isolated.compare(self.summary, rules, after)
        for change in [dict(genesis="08"*64),dict(tb1Generation=dict(descriptor,id="02"*64)),
                       dict(consensusScheduleId=self.summary["consensusScheduleId"])]:
            with self.assertRaises(ValueError):
                isolated.compare(self.summary, rules, dict(after, **change))

    def test_316_common_search_witness_is_private_descriptor_input(self):
        import testnet12_tb1_common_search as search

        data = json.loads((isolated.gen.preview.E/"tb1-calendar-1220.json").read_bytes())
        witness = search.search(data, (316,))
        self.assertEqual(witness["candidate"]["service"], 316)
        rules = isolated.descriptor(self.summary, "03"*32, witness, 141)
        self.assertEqual(rules, isolated.descriptor(self.summary, "03"*32, witness["candidate"], 141))
        self.assertEqual(rules["daa_after_start"], [[136, 143], [144, 152], [284, 316]])
        self.assertEqual(rules["genesis"], self.summary["genesis"])
        self.assertEqual(rules["activation_daa"], 141)
        for changed in (dict(stop="groups"), dict(candidate=None), dict(accepted=True),
                        dict(signingAuthorized=True), dict(nativeAdmissionConfirmed=True),
                        dict(publicTimingConfirmed=True)):
            with self.subTest(changed=changed), self.assertRaisesRegex(ValueError, "unsigned"):
                isolated.descriptor(self.summary, "03"*32, dict(witness, **changed), 141)

class IsolatedEdgeTest(TestCase):
    def test_edge_domains_and_isolation(self):
        from test_testnet12_tb1_generation import rules
        import struct
        from hashlib import sha3_512
        base = dict(rules(), receipt_calendar=True)
        start = dict(normal_until_offset=4, from_offset=8, until_offset=10)
        ids = ["01"*64, "02"*64, "03"*64]
        words = [7]
        for n in (269, 285, 288):
            words.extend([n, n+3, 2, 1]+[0]*8)
        raw = struct.pack("<8s37Q", b"TB1FPL01", *words)
        full = dict(base, restart=start, edge_commitments=ids, follow_plan=raw.hex())
        domain = b"MISAKA/TB1/selected-generation/"
        cal = bytes.fromhex(isolated.gen.rule_id(base))
        edges = sha3_512(domain+b"edges/v1"+cal+bytes.fromhex("".join(ids))).digest()
        follow = sha3_512(domain+b"follow/v1"+edges+raw).digest()
        expected = sha3_512(domain+b"restart/v1"+follow+struct.pack("<3Q",4,8,10)).hexdigest()
        self.assertEqual(isolated.isolated_id(full), expected)
        protected = dict(full)
        for k, name in isolated.CONTROLS:
            protected[k] = True
            follow = sha3_512(domain+name.encode()+follow).digest()
            self.assertEqual(isolated.isolated_id(protected),
                             sha3_512(domain+b"restart/v1"+follow+struct.pack("<3Q",4,8,10)).hexdigest())
            with self.assertRaises(ValueError):
                isolated.isolated_id(dict(protected, **{k:1}))
        for k, _ in isolated.CONTROLS[:-1]:
            with self.assertRaises(ValueError):
                isolated.isolated_id(dict(protected, **{k:False}))
        with self.assertRaises(ValueError):
            isolated.isolated_id(dict(protected, genesis=isolated.tb.GENESIS))
        self.assertNotEqual(isolated.isolated_id(dict(full, edge_commitments=ids[::-1])), expected)
        with self.assertRaises(ValueError):
            isolated.gen.rule_id(full)
        for patch in [dict(genesis=isolated.tb.GENESIS), dict(edge_commitments=ids[:2]),
                      dict(edge_commitments=ids[:2]+ids[:1]), dict(receipt_calendar=False),
                      dict(follow_plan=raw.hex().upper()), dict(follow_plan=raw.hex()[:-2]),
                      dict(follow_plan=None)]:
            with self.assertRaises(ValueError):
                isolated.isolated_id(dict(full, **patch))
        for index, value in [(1,0), (2,268), (3,0), (4,2), (25,287), (26,2**64-1)]:
            changed = words.copy()
            changed[index] = value
            with self.assertRaises(ValueError):
                isolated.follow_bytes(struct.pack("<8s37Q", b"TB1FPL01", *changed).hex())

    def test_unsigned_edge_descriptor_reopen(self):
        import struct
        fixture = IsolatedRuleTest()
        fixture.setUp()
        before = fixture.summary
        windows = [v for n in (269, 285, 288) for v in (n, n+3, 2, 1, *([0]*8))]
        edge = dict(edge_commitments=["01"*64, "02"*64, "03"*64],
                    follow_plan=struct.pack("<8s37Q", b"TB1FPL01", 7, *windows).hex())
        restart = dict(normal_until_offset=4, from_offset=8, until_offset=10)
        rules = isolated.descriptor(before, "03"*32, fixture.trial, 141, restart=restart, edge=edge)
        binding = dict(rules=rules, id=isolated.isolated_id(rules), inputSha256=sha256(isolated.canonical(rules)).hexdigest())
        # Same ID as generation/plan_wire.rs, including the outer restart domain.
        self.assertEqual(binding["id"], (
            "5388ed158dfde26e52a6db29d68dc2c18c6348244493002dbca0821542958f86"
            "994768cdff90ff4c8c838567fb369bc295b423a0f311abce8a96f42dd113f944"
        ))
        after = dict(before, tb1Generation=binding, consensusParamsId="06"*32, consensusScheduleId="07"*32)
        isolated.compare(before, rules, after)
        controls = {k:True for k, _ in isolated.CONTROLS}
        live = isolated.descriptor(before, "03"*32, fixture.trial, 141, restart=restart, edge=edge, controls=controls)
        self.assertEqual(isolated.isolated_id(live), (
            "3fba11e4079d8750b5b29241b4859d531dc08ecd5fd219ad4514c80a7b866ce8"
            "8cd32fd40da223d5eea636137796f97ef96abb8902e4846b5bac109731128da3"
        ))
        installed = dict(after, tb1Generation=dict(rules=live, id=isolated.isolated_id(live),
                         inputSha256=sha256(isolated.canonical(live)).hexdigest()))
        self.assertEqual(isolated.reproduce(before, "03"*32, fixture.trial, installed), live)
        with self.assertRaises(ValueError):
            isolated.compare(before, rules, installed)
        with self.assertRaises(ValueError):
            isolated.compare(before, dict(rules, edge_commitments=edge["edge_commitments"][::-1]), after)
        with self.assertRaises(ValueError):
            isolated.compare(dict(before, consensusParamsId="08"*32), rules, after)
        with self.assertRaises(ValueError):
            isolated.descriptor(before, "03"*32, fixture.trial, 141, edge=edge)


class SuccessionTest(TestCase):
    def setUp(self):
        fixture = IsolatedRuleTest()
        fixture.setUp()
        self.trial = fixture.trial
        self.before = dict(fixture.summary, commonRoleReleaseV2=dict(
            descriptor=dict(activation_daa=140, genesis=fixture.summary["genesis"]), inputSha256="33"*32))
        self.start = dict(normal_until_offset=4, from_offset=8, until_offset=10)
        self.controls = {name:True for name, _ in isolated.CONTROLS}
        self.plan = dict(calendars=["11"*64, "22"*64], open=[[1,3,2],[4,6,5]],
                         close=[[17,19,18],[12,14,13]], service=[[17,31,33],[19,30,39],[12,25,25]],
                         exposure_sompi=123456, max_candidates=4, max_edges=18,
                         resources=[1,2,3,4,5,6], opportunities=[7,8,9])

    def test_matches_rust_id_after_edge_controls_and_restart(self):
        import struct
        words = [v for n in (269, 285, 288) for v in (n,n+3,2,1,*([0]*8))]
        edge = dict(edge_commitments=["01"*64,"02"*64,"03"*64],
                    follow_plan=struct.pack("<8s37Q",b"TB1FPL01",7,*words).hex())
        rules = isolated.descriptor(self.before, "03"*32, self.trial, 141, restart=self.start, edge=edge,
                                    controls=self.controls, succession=self.plan)
        expected = ("b2d679c5723895c799cf328e4d4cd282cc3a44d7307152488b0f1d43b55258a1"
                    "dd3da7c0755943fe1ce14cdf0b1c444e7f67fa4fe327f8bca63a5b35d0383b87")
        self.assertEqual(isolated.isolated_id(rules), expected)
        self.assertEqual(isolated.gen.rule_id(rules), expected)
        self.assertEqual(len(isolated.tb.succession_bytes(self.plan)), 384)
        generation = dict(rules=rules, id=expected, firstExecV4Daa=142)
        generation.update(inputSha256=sha256(isolated.generation_bytes(generation)).hexdigest())
        after = dict(self.before, tb1Generation=generation, consensusParamsId="06"*32, consensusScheduleId="07"*32)
        self.assertEqual(isolated.reproduce(self.before, "03"*32, self.trial, after), rules)
        old = rules.copy()
        del old["succession"]
        self.assertEqual(isolated.isolated_id(old),
            "3fba11e4079d8750b5b29241b4859d531dc08ecd5fd219ad4514c80a7b866ce8"
            "8cd32fd40da223d5eea636137796f97ef96abb8902e4846b5bac109731128da3")

    def test_unfunded_or_public_is_not_a_succession_profile(self):
        from test_testnet12_tb1_generation import rules
        complete = dict(rules(), receipt_calendar=True, restart=self.start, candidate_intent=True,
                        bounded_role_controls=True, succession=self.plan)
        expected = isolated.gen.rule_id(complete)
        self.assertEqual(isolated.isolated_id(complete), expected)
        self.assertNotEqual(expected, isolated.isolated_id(dict(complete, succession=dict(self.plan, max_edges=19))))
        for key in ("receipt_calendar", "restart", "candidate_intent", "bounded_role_controls"):
            with self.subTest(key=key), self.assertRaises(ValueError):
                isolated.isolated_id({k:v for k,v in complete.items() if k != key})
        for change in (dict(genesis=isolated.tb.GENESIS), dict(activation_daa=2**64-1), dict(succession=None)):
            with self.assertRaises(ValueError):
                isolated.gen.rule_id(dict(complete, **change))
        for wrong in (None, 141, 142, True):
            role = None if wrong is None else dict(descriptor=dict(activation_daa=wrong,genesis=self.before["genesis"]))
            with self.assertRaises(ValueError):
                isolated.descriptor(dict(self.before,commonRoleReleaseV2=role), "03"*32, self.trial, 141,
                                    restart=self.start, controls=self.controls, succession=self.plan)

    def test_exact_schedule_types_sizes_span_and_order(self):
        from copy import deepcopy
        check = isolated.tb.succession_bytes
        for patch in (dict(max_candidates=3),dict(max_candidates=2**32),dict(max_edges=17),
                      dict(max_edges=2**32),dict(exposure_sompi=0),dict(exposure_sompi=2**64),
                      dict(resources=[1,2,3,4,5]),dict(opportunities=[1,2,True]),
                      dict(calendars=["01"*64]*2),dict(calendars=["00"*64,"02"*64]),
                      dict(extra=1),dict(open=[[1,1,2],[4,6,5]]),dict(service=[[17,31,33],[19,30,39]])):
            with self.subTest(patch=patch), self.assertRaises(ValueError):
                check(dict(self.plan,**patch))
        for name, rows in (("close",2),("service",3)):
            for i in range(rows):
                for j in range(3):
                    altered = deepcopy(self.plan)
                    row = altered[name][i]
                    if name == "close":
                        row[j] -= 1
                    else:
                        row[j] = [self.plan["close"][int(i==2)][0]-1, row[0], row[1]-1][j]
                    with self.subTest(name=name,i=i,j=j), self.assertRaises(ValueError):
                        check(altered)
        for name in ("resources", "opportunities"):
            for i in range(len(self.plan[name])):
                changed = deepcopy(self.plan)
                changed[name][i] = 0
                with self.assertRaises(ValueError):
                    check(changed)
