import json
import struct
import unittest
from copy import deepcopy
from unittest.mock import patch

import testnet12_tb1_generation_calendar as cal
import testnet12_tb1_generation_candidate as cand

g = cal.g
tb = cal.tb


class CandidateTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = json.loads((g.preview.E/"tb1-calendar-1220.json").read_bytes())
        cls.profile = g.preview.inputs()[2]

    def test_accounting_with_both_rows(self):
        self.assertEqual([cand.storage(n)["indexedFree"] for n in (24, 3300, 3347, 3352)], [438516,6084,-120,-780])
        self.assertEqual(cand.storage(3300)["free"], 6291)

    def test_finite_service_horizon(self):
        self.assertEqual(cand.service_horizon(100, 7), (2676, 2820))
        self.assertEqual(cand.service_horizon(100, 8), (3044, 3188))
        for start, count in [(100, 0), (100, True), (2**64-368, 1), (2**64-512, 1)]:
            with self.assertRaises(ValueError):
                cand.service_horizon(start, count)

    def test_explicit_unsigned_candidates_only(self):
        for trial in self.data["trials"].values():
            r = cand.plan(self.data["identity"], **trial, indexed=True)
            self.assertFalse(r["adopted"] or r["diagnosticPolicy"] or r["signingAuthorized"] or r["submitted"])
            self.assertEqual(r["generationSevenServiceEnd"], trial["daa"] + 7*368)
            self.assertEqual(r["generationSevenEvidenceEnd"], trial["daa"] + 7*368 + 144)
            self.assertEqual(r["panelPolicy"], g.preview.PANEL)
            self.assertNotEqual(r["suite"], g.preview.SUITE)
            self.assertNotEqual(r["execPolicy"], g.preview.EXEC)
            self.assertEqual(len(r["requiredBindings"]), 4)
            self.assertEqual(r["roleBytes"], 1042492)
            self.assertEqual(r["initialQuorum"], 3)
            jobs = r["requiredBindings"]
            self.assertEqual([j["bond"] for j in jobs if j["possessionTransfer"] == "TB1KPF01"], [6])
            self.assertEqual(len({j["bindingBodySha256"] for j in jobs}), 4)
            self.assertTrue(all(j["bindingBodyBytes"] == 3045 for j in jobs))
            self.assertEqual(sum(j["feeCapSompi"] for j in jobs), 2608248)

    def test_each_opening_carrier_needs_positive_change_and_consistent_totals(self):
        report = cand.plan(self.data["identity"], **self.data["trials"]["early"], indexed=True)
        jobs, estimate = report["requiredBindings"], report["initialFeeEstimate"]
        funding, stages = cand.reference_funding(jobs)
        with patch.object(cand, "reference_funding", return_value=(funding, stages)):
            for stage, row in stages.items():
                with self.subTest(stage=stage), patch.dict(row, amountSompi=row["feeCapSompi"]), self.assertRaises(ValueError):
                    cand.opening_fees(estimate, jobs)
            for kind in ("threeSignatures", "fourSignatures"):
                with patch.dict(estimate["feesSompi"]["total"], {kind: 1}), self.assertRaises(ValueError):
                    cand.opening_fees(estimate, jobs)

    def test_unsigned_316_opening_binds_only_the_selected_relative_rule(self):
        trial = dict(self.data["trials"]["early"], service=316,
                     initial=[[135,189,206,224,240,269],[36,85,101,119,135,286],[287,341,358,375,391,564]],
                     successor=[[172,224,244,262,278,331],[71,120,139,155,172,347],[350,404,422,438,454,625]],
                     windows=[[136,143],[144,152],[284,316]], successor_windows=[[136,143],[144,152],[284,316]])
        blue = trial["blue"] + 570
        start = trial["daa"] + 316
        shift = 15
        raw = b"".join(struct.pack("<8Q", *(blue+x+shift for x in cuts), start+lo, start+hi) + policy
                       for cuts, (lo, hi), policy in zip(trial["successor"], trial["successor_windows"],
                       (bytes.fromhex(cand.EXEC), bytes.fromhex(g.preview.PANEL), bytes(64))))
        opening = raw + struct.pack("<QQ", 0, 316)
        identity = self.data["identity"]
        report = cand.preflight(identity, trial, indexed=True, opening=(opening, blue, shift))
        self.assertFalse(report["signingAuthorized"] or report["submitted"] or report["paymentAuthorized"]
                         or report["nativeAdmissionConfirmed"] or report["adopted"])
        self.assertEqual(report["isolatedAlternatingClock"]["checkedPatterns"], 64)
        self.assertEqual(report["isolatedAlternatingClock"]["completedOrigins"], [0, 1])
        self.assertEqual((report["generationSevenServiceEnd"], report["generationSevenEvidenceEnd"]),
                         (trial["daa"]+2212, trial["daa"]+2356))
        self.assertNotEqual(report["ruleId"], report["initialScheduleId"])
        self.assertEqual((report["blueStride"], report["daaStride"]), (0, 316))
        self.assertEqual(report["derivedOpening"]["shift"], 15)
        self.assertFalse(report["derivedOpening"]["firstAdmissibleShiftConfirmed"])
        self.assertEqual(report["initialFeeEstimate"]["feesSompi"]["total"]["threeSignatures"], 3162273)
        self.assertEqual(report["initialFeeEstimate"]["sompiPerComputeMass"], 10)
        self.assertFalse(report["initialFunding"]["fourSignaturesFit"])
        estimate = deepcopy(report["initialFeeEstimate"])
        estimate["feesSompi"]["recovery"]["threeSignatures"] += 1
        with self.assertRaisesRegex(ValueError, "fee caps"):
            cand.opening_fees(estimate, report["requiredBindings"])
        split = dict(trial, windows=[[135,142],[143,151],[284,316]])
        other = cand.unsigned_trial(identity, **split, indexed=True, opening=(opening, blue, shift))
        self.assertEqual(report["ruleId"], other["ruleId"])
        self.assertNotEqual(report["initialScheduleId"], other["initialScheduleId"])
        for bad in [(raw + struct.pack("<QQ", 1, 316), blue, shift),
                    (raw + struct.pack("<QQ", 0, 368), blue, shift),
                    (opening[:320]+bytes([1])+opening[321:], blue, shift),
                    (opening+b"x", blue, shift), (opening, blue+1, shift),
                    (opening, blue, 16), (opening, blue, True), (opening, 2**64-1, 0)]:
            with self.assertRaises(ValueError):
                cand.unsigned_trial(identity, **trial, indexed=True, opening=bad)
        for change in (dict(activation=trial["daa"]+1), dict(service=True), dict(service=315),
                       dict(successor_windows=None), dict(signingAuthorized=True)):
            with self.assertRaises(ValueError):
                cand.preflight(identity, dict(trial, **change), indexed=True)
        for key in ("service", "successor_windows"):
            with self.assertRaises(ValueError):
                cand.preflight(identity, {k:v for k,v in trial.items() if k != key}, indexed=True)

    def test_unsigned_g1_cli_reads_the_pinned_trial_without_exporting_a_request(self):
        import contextlib
        import io
        import sys
        import testnet12_tb1_rc3 as rc
        from pathlib import Path
        from tempfile import TemporaryDirectory
        from unittest.mock import patch
        trial = dict(self.data["trials"]["early"], service=368,
                     successor_windows=self.data["trials"]["early"]["windows"])
        with TemporaryDirectory() as root:
            profile = Path(root)/"profile"
            profile.write_text('{"palw_common_duty":{}}')
            data = Path(root)/"trial"
            data.write_text(json.dumps(trial))
            argv = ["tool", "--unsigned-g1", "--original", str(profile), "--profile", str(profile),
                    "--release", str(profile), "--trial", str(data)]
            with patch.object(sys, "argv", argv), contextlib.redirect_stdout(io.StringIO()) as output:
                with self.assertRaisesRegex(ValueError, "different T12 profile"):
                    tb.main()
                with patch.object(rc, "pins", return_value=(self.data["identity"], dict(activation_daa=32101))):
                    tb.main()
                report = json.loads(output.getvalue())
                self.assertEqual(report["status"], "UNADOPTED_CANDIDATE")
                self.assertEqual(report["serviceSpanDaa"], 368)
                self.assertFalse(report["submitted"] or report["signingAuthorized"])
                self.assertEqual(set(Path(root).iterdir()), {profile, data})

    def test_unsigned_g1_cli_excludes_legacy_exports_and_rpc(self):
        import contextlib
        import io
        import sys
        from unittest.mock import patch
        for flag in ("--body-out", "--review-out", "--carrier-out", "--signature", "--preview-rpc-port"):
            argv = ["tool", "--unsigned-g1", "--original", "missing", "--profile", "missing",
                    "--release", "missing", "--trial", "missing", flag, "unexpected"]
            with patch.object(sys, "argv", argv), contextlib.redirect_stderr(io.StringIO()) as err, self.assertRaises(SystemExit):
                tb.main()
            self.assertIn("unrecognized arguments", err.getvalue())

    def test_late_or_missing_binding_lead_rejected(self):
        for what in ("expiry", "lead"):
            t = deepcopy(self.data["trials"]["early"])
            if what == "lead":
                t["initial"][1][0] = 4
            else:
                t["windows"][0][1] += 1
            with self.assertRaises(ValueError):
                cand.plan(self.data["identity"], **t, indexed=False)

    def test_first_passing_shift_never_replaced(self):
        # Prior ROLE reserves through Blue 620 inclusive. The incoming
        # PANEL complaint starts one edge after its first cut (Blue +64).
        # Exercise every possible answer and the exhausted boundary.
        _, rows = self.reservation()
        for needed in range(17):
            blue = 556-needed
            capture = dict(parent=dict(block="same", blue=blue, daa=350), child=dict(parent="same"),
                           rows={k.hex(): v.hex() for k, v in rows.items()})
            proj = cal.Projection(self.profile, capture, 144)
            proj.prior = proj.initial.copy()
            proj.blue, proj.daa, proj.service = blue, 350, 368
            rounds = g.preview.window_rounds()
            chosen = proj.choose(rounds, 0, (0,0), 15)
            self.assertEqual(set(proj.checked), set(range(16)))
            self.assertEqual(list(proj.passed), list(range(needed,16)))
            if needed == 16:
                self.assertIsNone(chosen)
                self.assertFalse(proj.chosen)
            else:
                self.assertEqual(proj.chosen, {needed:1})
                self.assertEqual(chosen["EXEC"]["vssAndFreezeBlue"][0], 240+needed)
                self.assertEqual(chosen["EXEC"]["releaseFromDaa"], 198)
                self.assertEqual(rounds["EXEC"]["vssAndFreezeBlue"][0], 240)
        with self.assertRaises(ValueError):
            proj.choose(rounds, 1, (1,1), 16)

    def reservation(self):
        key = bytes([1])*64
        plan = dict(rounds=g.preview.window_rounds(), evidenceUntilExclusive=512)
        blue, daa = tb.assignment_windows(self.profile, plan, 10, 8)
        windows = [w for i in range(3) for w in blue[6*i:6*i+6]+daa[3*i:3*i+3]]
        raw = key+bytes.fromhex(tb.ADOPTED_STAGE_POLICY_ID)+struct.pack("<QQ",10,8)
        raw += b"".join(struct.pack("<8Q",lo,hi,*r) for lo,hi,r in windows)
        return key, {cal.ACTIVE:struct.pack("<I",1)+key, cal.RECORD+key:raw}

    def test_active_case_holds_expired_evidence(self):
        key, rows = self.reservation()
        parent = dict(blue=700,daa=520)
        aged = cal.decode(self.profile, rows, parent)
        self.assertTrue(cal.fits(self.profile, aged*4, 700, 520))
        rows[cal.CASE+key+b"pending"] = b"x"
        held = cal.decode(self.profile, rows, parent)
        self.assertTrue(cal.fits(self.profile, held*3, 700, 520))
        self.assertFalse(cal.fits(self.profile, held*4, 700, 520))
        self.assertFalse(cal.fits(self.profile, held*2, 100, 199))

    def test_refuse_wrong_index_policy_or_windows(self):
        key, rows = self.reservation()
        for bad in ({cal.ACTIVE:b"x"}, {cal.ACTIVE:rows[cal.ACTIVE]}, {cal.ACTIVE:struct.pack("<I",2)+key*2},
                    {**rows,cal.RECORD+key:bytes(1872)}, {**rows,cal.RECORD+key:rows[cal.RECORD+key][:-8]+bytes(8)}):
            with self.assertRaises(ValueError):
                cal.decode(self.profile, bad, dict(blue=700,daa=520))

    def test_saved_early_trace_is_reproducible(self):
        h = self.data["histories"]["registration"]
        trial = self.data["trials"]["early"]
        r = cal.simulate(h, trial, self.data["identity"], indexed=self.data["indexed"])
        self.assertEqual(json.loads(json.dumps(r)), self.data["results"]["early"]["registration"])
        self.assertEqual(r["outcomes"][3]["timingAndSlots"], 4)
        self.assertFalse(r["accepted"])
        self.assertEqual(set(r["reservations"]["checked"]), set(map(str, range(16))))

    def test_unsigned_alternate_survives_both_s2_phases_with_mixed_publication(self):
        def check(trial):
            report = cand.preflight(self.data["identity"], trial, indexed=self.data["indexed"])
            self.assertFalse(report["signingAuthorized"] or report["submitted"])
            return report["isolatedAlternatingClock"]

        original = self.data["trials"]["early"]
        self.assertFalse(check(original)["fitsBothPhases"])
        trial = deepcopy(original)
        # New unsigned trial only. Keep all DAA windows, advance the ROLE
        # freeze six Blue slots without shortening any ROLE VSS interval.
        trial["initial"][0][-1] = 358
        trial["initial"][1][-1] = 374
        trial["successor"] = deepcopy(self.data["trials"]["weighted"]["successor"])
        trial["successor"][1][-1] = 483
        self.assertEqual(check(trial), dict(completedOrigins=[0, 1], checkedPatterns=64,
                         fitsBothPhases=True, nativeAdmissionConfirmed=False, publicTimingConfirmed=False))
        self.assertEqual(original["successor"][2][-1], 733)

    def test_unsigned_calendar_search_separates_isolated_and_historical_clocks(self):
        import testnet12_tb1_clock_search as search
        original = deepcopy(self.data)
        report = search.compare(self.data, "early")
        self.assertEqual(original, self.data)
        self.assertFalse(report["accepted"] or report["signingAuthorized"] or report["nativeAdmissionConfirmed"])
        self.assertEqual(report["unchangedWindows"], original["trials"]["early"]["windows"])
        self.assertEqual(report["attempts"][-1]["lead"], 8)
        self.assertEqual(report["attempts"][-1]["checkedPatterns"], 64)
        self.assertEqual(report["attempts"][-1]["completedOrigins"], [0, 1])
        self.assertEqual(report["initial"][1][-1], 374)
        registration = report["traces"]["registration"]["bounds"]
        self.assertEqual(registration["minimumPanelBlue"], 375)
        self.assertEqual(registration["relaxedOrigins"], 0)
        self.assertGreater(report["traces"]["allocation"]["bounds"]["relaxedOrigins"], 0)
        self.assertFalse(any(t["commonOrigins"] for t in report["traces"].values()))

    def test_selected_role_delay_keeps_original_deadline_and_cut(self):
        # The isolated second generation's opening binds the predecessor
        # result at 911. Blue 1644 is already at the original DAA 821 release.
        rows = [(None, blue, (blue-1)//2, 0) for blue in range(1, 1707)]
        close = 902-1
        self.assertEqual(rows[g.role_publication(rows, close, 453, 485, (), 0)][1], 910)
        result = g.role_publication(rows, close, 453, 485, (), 1)
        self.assertEqual(rows[result][1], 911)
        self.assertEqual(rows[result+733][2], 821)
        self.assertTrue(all(rows[result+733+i][2] >= 821 for i in range(16)))
        self.assertIsNone(g.role_publication(rows, close, 453, 455, (), 1))
        self.assertIsNone(g.role_publication(rows, close, 453, 485, (), len(rows)))
        for bad in (True, -1, 0.5):
            with self.assertRaisesRegex(ValueError, "publication lag"):
                g.role_publication(rows, close, 453, 485, (), bad)

    def test_publication_lag_propagates_through_reservation_and_handover(self):
        history = self.data["histories"]["registration"]
        trial = self.data["trials"]["early"]
        report = cal.simulate(history, trial, self.data["identity"], indexed=self.data["indexed"],
                              generations=6, role_result_lag=1)
        self.assertEqual(report["roleResultExtraBlocks"], 1)
        self.assertFalse(report["accepted"])
        baseline = cal.simulate(history, trial, self.data["identity"], indexed=self.data["indexed"], generations=6)
        self.assertNotEqual(report["reservations"], baseline["reservations"])
        self.assertEqual(report["outcomes"][-1].get("timingAndSlots", 0), 0)
        self.assertEqual(set(report["reservations"]["checked"]), set(map(str, range(16))))

    def test_blue_gap_daa_stall_and_occupied(self):
        h = deepcopy(self.data["histories"]["registration"])
        def run():
            return cal.simulate(h, self.data["trials"]["early"], self.data["identity"], indexed=True)
        h.pop("end")
        h.pop("headerDeltasMs")
        h["steps"] = [h["steps"][0]] + [[1,0,True], [3,1,True], [1,0,True]]
        self.assertFalse(run()["outcomes"][0].get("timingAndSlots",0))
        h["steps"][0][0] += 1
        with self.assertRaisesRegex(ValueError,"detached"):
            run()

    def test_header_time_does_not_change_a_shift_or_deadline(self):
        h = deepcopy(self.data["histories"]["registration"])
        trial = self.data["trials"]["early"]
        h["headerDeltasMs"] = [-1]*len(h["steps"])
        r = cal.simulate(h, trial, self.data["identity"], indexed=False)
        actual = self.data["results"]["early"]["registration"]
        self.assertEqual(r["outcomes"], actual["outcomes"])
        self.assertEqual(r["reservations"], actual["reservations"])
        self.assertLess(max(r["fourGenerationMinIntakeMs"]), 0)


    def test_six_cycles_keep_the_same_origin_and_all_original_deadlines(self):
        for label, expected in (("registration", 2), ("allocation", 12), ("joined", 2)):
            h = self.data["histories"][label]
            result = cal.simulate(h, self.data["trials"]["early"], self.data["identity"], indexed=False, generations=6)
            self.assertEqual(result["outcomes"][:4], self.data["results"]["early"][label]["outcomes"])
            self.assertEqual(result["outcomes"][5]["timingAndSlots"], expected)
            self.assertNotIn("fourGenerationMinIntakeMs", result)
            self.assertFalse(result["accepted"])
            self.assertFalse(result["reservations"]["nativeAdmissionConfirmed"])

    def test_mixed_lag_cannot_pool_distinct_starting_phases(self):
        history = self.data["histories"]["registration"]
        trial = self.data["trials"]["early"]
        args = (history, trial, self.data["identity"])
        result = cal.mixed_role_delays(*args, indexed=False)
        self.assertEqual([r["surviving"] for r in result["checks"]], [2, 2, 1, 1, 0])
        self.assertEqual(result["completedOrigins"], [])
        self.assertFalse(result["allPatternsChecked"] or result["accepted"])
        for check in result["checks"]:
            full = cal.simulate(*args, indexed=False, generations=6, role_result_lag=check["lags"], report_origins=True)
            phases = set(full["completedOrigins"])
            self.assertEqual(len(phases), full["outcomes"][-1].get("timingAndSlots", 0))
            if not any(check["lags"]):
                common = phases
            common &= phases
            self.assertEqual(len(common), check["surviving"])

    def test_reject_incomplete_or_invalid_generation_inputs(self):
        args = self.data["histories"]["registration"], self.data["trials"]["early"], self.data["identity"]
        for changes in (dict(role_result_lag=[0]*5), dict(role_result_lag=[0]*5+[True]),
                        dict(role_result_lag=[0]*5+[-1]), dict(origins=[0, 0]), dict(origins=[-1])):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                cal.simulate(*args, indexed=False, generations=6, **changes)
