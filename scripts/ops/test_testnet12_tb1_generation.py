import struct
from unittest import TestCase

import testnet12_tb1_generation as g


def rules():
    return dict(prior_params="01"*32, prior_schedule="02"*32, genesis="03"*64, activation_daa=500,
                blue_after_result=[[110,130,150,170,190,210], [60,80,100,120,140,230], [240,260,280,300,320,340]],
                daa_after_start=[[100,110],[112,120],[160,185]], max_shift=3)


class GenerationTest(TestCase):
    def test_rust_rules_vector(self):
        v = rules()
        self.assertEqual(g.rule_id(v), "f844288746a56235b9a47680852cafe37c6d0d8ab463f371156a82e1a92a461a"
                                       "d93f2f49dd0c1aeeb9cd021bbbc7e9c329beaf39b1ffcd9cba44c5d3fbcfe53b")
        with self.assertRaises(ValueError):
            g.rule_id(dict(v, max_shift=16))
        v["blue_after_result"][1][-1] = 218
        with self.assertRaises(ValueError):
            g.rule_id(v)

    def test_signed_receipt_and_restart_domains(self):
        import hashlib
        v = rules()
        start = dict(normal_until_offset=4, from_offset=8, until_offset=100)
        material = (bytes([1])*32 + bytes([2])*32 + bytes([3])*64
                    + struct.pack("<25QB", 500, *sum(v["blue_after_result"] + v["daa_after_start"], []), 3))
        calendar = hashlib.sha3_512(b"MISAKA/TB1/selected-generation/rules/v2" + material).digest()
        v.update(receipt_calendar=True)
        self.assertEqual(g.rule_id(v), calendar.hex())
        v.update(restart=start)
        expected = hashlib.sha3_512(b"MISAKA/TB1/selected-generation/restart/v1" + calendar
                                   + struct.pack("<3Q", 4, 8, 100)).hexdigest()
        self.assertEqual(g.rule_id(v), expected)
        enrolled = hashlib.sha3_512(b"MISAKA/TB1/selected-generation/intent/v1" + calendar).digest()
        self.assertEqual(g.rule_id(dict(v, candidate_intent=True)), hashlib.sha3_512(
            b"MISAKA/TB1/selected-generation/restart/v1" + enrolled + struct.pack("<3Q", 4, 8, 100)).hexdigest())
        self.assertEqual(g.rule_id(dict(v, candidate_intent=False)), expected)
        bounded = hashlib.sha3_512(b"MISAKA/TB1/selected-generation/funded-controls/v1" + enrolled).digest()
        self.assertEqual(g.rule_id(dict(v, candidate_intent=True, bounded_role_controls=True)), hashlib.sha3_512(
            b"MISAKA/TB1/selected-generation/restart/v1" + bounded + struct.pack("<3Q", 4, 8, 100)).hexdigest())
        self.assertEqual(g.rule_id(dict(v, bounded_role_controls=False)), expected)
        for change in (dict(candidate_intent=1), dict(candidate_intent=True, receipt_calendar=False),
                       dict(bounded_role_controls=True), dict(candidate_intent=True, bounded_role_controls=1)):
            with self.assertRaises(ValueError):
                g.rule_id(dict(v, **change))
        self.assertEqual(g.RESTART_BYTES, 450)
        for change in (dict(from_offset=3), dict(until_offset=101), dict(normal_until_offset=True),
                       dict(extra=1), dict(from_offset=100)):
            with self.assertRaises(ValueError):
                g.rule_id(dict(v, restart=dict(start, **change)))
        v["blue_after_result"][0][4] = 208
        with self.assertRaises(ValueError):
            g.rule_id(v)

    def test_retention_and_signed_terms(self):
        v = dict(rules(), genesis=g.tb.GENESIS)
        identity = dict(genesis=g.tb.GENESIS, params=v["prior_params"], schedule=v["prior_schedule"])
        _, bindings, profile, trials = g.preview.inputs()
        proposal, terms, _ = g.preview.schedule(g.preview.POST_ENROLLMENT, "04"*64, dict(daa=30000, blue=120000), bindings, trials)
        with self.assertRaises(ValueError):
            g.review(proposal, terms, v, identity, profile, indexed=False)
        terms["next_schedule"] = g.rule_id(v)
        with self.assertRaisesRegex(ValueError, "complaint"):
            g.review(proposal, terms, v, identity, profile, indexed=False)
        rounds = g.preview.window_rounds()
        v["blue_after_result"] = [rounds[p]["vssAndFreezeBlue"] for p in g.PURPOSES]
        terms["next_schedule"] = g.rule_id(v)
        with self.assertRaisesRegex(ValueError, "exceeds ROLE"):
            g.review(proposal, terms, v, identity, profile, indexed=False)
        terms["max_candidates"] = 3347
        raw = bytes.fromhex(terms["next_suite"]+terms["next_schedule"])+struct.pack("<4QI", 30368,30736,30880,
                                                                                   g.preview.EXPOSURE,3347)
        proposal["rounds"]["ROLE"]["freezePolicy"] = g.tb.hash_bytes("MISAKA/TB1/common-role/terms/v1", raw).hex()
        self.assertEqual(g.review(proposal, terms, v, identity, profile, indexed=False)["remainingBytes"], 87)
        with self.assertRaisesRegex(ValueError, "exceeds ROLE"):
            g.review(proposal, terms, v, identity, profile, indexed=True)
        with self.assertRaisesRegex(ValueError, "commitment"):
            g.review(proposal, dict(terms, exposure_sompi=1), v, identity, profile, indexed=False)

    def test_never_substitute_after_jump(self):
        v = rules()
        trace = [(None, 0, 0, 0), (None, 2, 0, 1), (None, 4, 1, 2)]
        rounds = {p:dict(vssAndFreezeBlue=[1,2,3,4,5,6], releaseFromDaa=100) for p in g.PURPOSES}
        result = g.replay(trace, [False, False], rounds, 200, v, g.preview.inputs()[2], 16)
        self.assertEqual(result["outcomes"], [{"missingCutByServiceEnd":2}] + [{}]*5)
        detail = g.replay(trace, [False, False], rounds, 200, v, g.preview.inputs()[2], 16, explain_cuts=True)
        self.assertEqual(detail.pop("firstMissingCut"), [{"EXEC.0.blueSkipped":2}] + [{}]*5)
        self.assertEqual(detail, result)
        for n in (4, 7, 12):
            out = g.replay(trace, [False, False], rounds, 200, v, g.preview.inputs()[2], 16, generations=n)
            self.assertEqual(out["outcomes"], [{"missingCutByServiceEnd":2}] + [{}]*(n-1))

    def test_unsigned_generation_review_checks_seats_and_both_paid_windows(self):
        v = dict(rules(), genesis=g.tb.GENESIS, activation_daa=40000)
        identity = dict(genesis=g.tb.GENESIS, params=v["prior_params"], schedule=v["prior_schedule"])
        _, bindings, _, trials = g.preview.inputs()
        proposal, terms, _ = g.preview.schedule(g.preview.POST_ENROLLMENT, "04"*64, dict(daa=40000, blue=150000), bindings, trials)
        rounds = g.preview.window_rounds()
        v.update(blue_after_result=[[x+112 for x in rounds[p]["vssAndFreezeBlue"]] for p in g.PURPOSES],
                 daa_after_start=[[rounds[p]["releaseFromDaa"], rounds[p]["deadlineExclusiveDaa"]] for p in g.PURPOSES])

        def commit():
            terms.update(next_schedule=g.rule_id(v), max_candidates=3347)
            raw = bytes.fromhex(terms["next_suite"]+terms["next_schedule"])+struct.pack(
                "<4QI", 40368, 40736, 40880, g.preview.EXPOSURE, 3347)
            proposal["rounds"]["ROLE"]["freezePolicy"] = g.tb.hash_bytes("MISAKA/TB1/common-role/terms/v1", raw).hex()

        def evaluate():
            return g.prepare_review(proposal, terms, v, identity, indexed=False)

        commit()
        report = evaluate()
        self.assertEqual((report["reviewBytes"], report["initialMinimumBlocks"]), (12228, 5))
        self.assertNotEqual(report["keyBoundAssignment"], report["dutyAssignment"])
        self.assertTrue(report["diagnosticPolicy"])
        self.assertFalse(report["signingAuthorized"] or report["adopted"] or report["submitted"])
        self.assertEqual(report["relativeSuccessor"]["paidFinal"]["latestPossibleFinalDaa"], 213)
        proposal["seats"].reverse()
        with self.assertRaisesRegex(ValueError, "bond order"):
            evaluate()
        proposal["seats"].reverse()
        v["daa_after_start"][1] = [214, 222]
        commit()
        with self.assertRaisesRegex(ValueError, "paid Final"):
            evaluate()
