import json
import struct
import unittest
from copy import deepcopy
from unittest.mock import patch

import testnet12_tb1_generation_calendar as cal
import testnet12_tb1_generation_candidate as cand

g = cal.g
tb = cal.tb


class BookingCapacityTests(unittest.TestCase):
    def test_retired_ids_and_exact_boundary(self):
        for peak, ceiling in [(5634, 3300), (5635, 3299), (4848 + 10 * 73, 3300), (4848 + 11 * 73, 3299),
                              (13412, 3241), (1 << 20, None)]:
            result = cand.booking_capacity(peak)
            self.assertEqual(result["freeAtConfiguredLimit"], 5634 - peak)
            self.assertEqual(result["storageCeiling"], ceiling)
            self.assertFalse(result["admissionVerified"])
        self.assertEqual(cand.MAXIMUM, 3300)

    def test_reject_unmeasured_or_invalid(self):
        for peak in (True, None, 0, -1, 1 << 64):
            with self.assertRaises(ValueError):
                cand.booking_capacity(peak)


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

    def reservation(self, blue_offset=0, daa_offset=0):
        key = bytes([1])*64
        plan = dict(rounds=g.preview.window_rounds(), evidenceUntilExclusive=512+daa_offset)
        for p in plan["rounds"].values():
            p["vssAndFreezeBlue"] = [b+blue_offset for b in p["vssAndFreezeBlue"]]
            p["releaseFromDaa"] += daa_offset
            p["deadlineExclusiveDaa"] += daa_offset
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

    def test_selected_exec_release_overlaps_panel_but_cannot_grant_approval(self):
        import testnet12_tb1_paid_overlap as overlap
        key, rows = self.reservation()
        parent = dict(block="old", blue=398, daa=197)
        quote = dict(point="old", candidateBlue=400, candidateDaa=197,
                     courtBucketAtParent=dict(block="old", evaluatedAtDaa=197))
        body = dict(existingMass=[100000, 344336, 0], paidGroupMass=[1, 2, 3])
        review = overlap.pressure(self.profile, rows, parent, quote, body)
        self.assertTrue(review["tb1PartitionFits"] and review["paidJobHeld"])
        self.assertFalse(review["signingAuthorized"] or review["nativeAdmissionConfirmed"]
                         or review["protectedMassConfirmed"])
        self.assertEqual(review["unresolvedCourt"], ["missingNewRate"])
        self.assertEqual(review["current"]["excess"], [0, 0])
        self.assertEqual(review["current"]["partitionExcess"], [0, 104338])
        panel = review["panelWithSameTraffic"][0]
        self.assertEqual((panel["blue"], panel["daa"], panel["combinedMass"][1]), (418, 198, 543260))
        self.assertEqual(panel["excess"], [0, 43260])
        self.assertIn(("PANEL", "freeze"), [(a["purpose"], a["stage"]) for a in panel["active"]])
        indexed = cal.decode_indexed(self.profile, rows, parent)
        self.assertEqual(cal.active_resources(indexed, 418, 204)[0][1], 198924)
        self.assertEqual(cal.active_resources(indexed, 418, 205)[0][1], 0)
        for bad in (dict(point="other"), dict(candidateBlue=401), dict(candidateDaa=True)):
            with self.assertRaises(ValueError):
                overlap.pressure(self.profile, rows, parent, dict(quote, **bad), body)
        with self.assertRaisesRegex(ValueError, "EXEC reservation"):
            overlap.pressure(self.profile, {}, parent, quote, body)

    def test_prior_court_and_new_quote_are_independent_of_tb1_partition(self):
        import testnet12_tb1_paid_overlap as overlap
        _, rows = self.reservation()
        parent = dict(block="old", blue=398, daa=197)
        rate = dict(compute_mass=100, transient_mass=1000, verification_units=2)
        demand = dict(candidateBlue=400, candidateDaa=197, lastHard=212, service=rate, period=2, width=180)
        quote = dict(point="old", candidateBlue=400, candidateDaa=197,
                     courtBucketAtParent=dict(block="old", evaluatedAtDaa=197, nativeAggregateInput=demand))
        body = dict(existingMass=[100000, 300076, 0], paidGroupMass=[1, 2, 3])
        suffix = (220).to_bytes(8, "big") + bytes([2])*64
        vector, owner = b"G14SVEC1"+suffix, b"G14SWIN1"+suffix
        rows[vector] = struct.pack("<5Q", 100, 198, 7, 1, 9)
        with self.assertRaisesRegex(ValueError, "Court rate"):
            overlap.court(rows, 197)
        rows[owner] = struct.pack("<QQB", 188, 198, 1)
        result = overlap.pressure(self.profile, rows, parent, quote, body)
        self.assertEqual(result["panelWithSameTraffic"][0]["excess"], [0, 1])
        self.assertEqual(overlap.court(rows, 198), ([7, 1, 9], []))
        self.assertEqual(overlap.court(rows, 199), ([0, 0, 0], []))
        rows[owner] = struct.pack("<QQB", 188, 197, 1)
        with self.assertRaisesRegex(ValueError, "Court window"):
            overlap.court(rows, 197)
        del rows[owner]
        claim = b"x"*64
        rows[b"G14SSLT1"+suffix] = b"\x01"+claim+b"\x01"
        rows[b"G14CLK01"+claim] = struct.pack("<7QI", 120, 156, 198, 200, 220, 0, 0, 0)
        with self.assertRaisesRegex(ValueError, "Claim rate"):
            overlap.court(rows, 197)
        rows[b"G14VCLM1"+claim] = rows[vector][16:]
        self.assertEqual(overlap.court(rows, 199), ([7, 1, 9], ["postHardDuty"]))
        self.assertEqual(overlap.court(rows, 197)[0], [7, 1, 9])
        rows[b"G14TRSV5"+suffix] = struct.pack("<BBQ", 2, 1, 180)
        self.assertEqual(overlap.court(rows, 197, [2, 10, 1]), ([7, 10, 10], ["sharedCourtTurns"]))
        rows[b"G14TRSV5"+suffix] = struct.pack("<BBQ", 2, 2, 180)
        with self.assertRaisesRegex(ValueError, "marker turn"):
            overlap.court(rows, 197)

    @staticmethod
    def paid_fees():
        def fee(index, purpose):
            point = dict(transactionId="03"*64, index=index)
            return dict(fundingOutpoint=point, purpose=purpose, computeMass=100, transientMass=200, storageMass=10)
        return dict(feeQuotes=[fee(0, "exec-close"), fee(1, "program"), fee(2, "retained-panel-direction")],
                    panelDirectionFeeQuotes=[fee(3, "panel-direction")])

    def test_template_fees_conflicts_and_commitment(self):
        import testnet12_tb1_paid_overlap as overlap
        from test_testnet12_mad2_room import block, payment
        fees = self.paid_fees()
        body = block(payment())
        load = overlap.traffic(body, fees)
        self.assertEqual(load["existingMass"], [18201, 29964, 0])
        self.assertEqual(load["paidGroupMass"], [400, 800, 40])
        with self.assertRaisesRegex(ValueError, "fee input conflict"):
            overlap.traffic(block(payment("03"*64+":3")), fees)
        body["transactions"][1]["mass"] = 1
        with self.assertRaisesRegex(ValueError, "template body"):
            overlap.traffic(body, fees)
        fees["feeQuotes"][0]["computeMass"] = True
        with self.assertRaises(ValueError):
            overlap.traffic(block(), fees)

    def test_unsigned_fleet_rechecks_same_template_even_at_unchanged_tip(self):
        import testnet12_tb1_paid_overlap as overlap
        from test_testnet12_first_exec import FirstExec, PROFILE, MODEL, STATE_PARENT, BLOCK
        from test_testnet12_mad2_room import block, payment
        fixture = FirstExec()
        fixture.setUp()
        quote = dict(fixture.preview, **self.paid_fees(),
                     courtBucketAtParent=dict(block=STATE_PARENT, evaluatedAtDaa=34240))
        _, rows = self.reservation(132002-400, 34240-197)
        root = "ee"*64

        class Peer:
            def __init__(self, reader):
                self.reader = reader
                self.calls = 0

            def call(self, method, params=None):
                if method != "getBlockTemplate":
                    return self.reader.call(method, params)
                self.calls += 1
                b = block(payment(size=int(self.calls > 1 and changed)))
                b["header"].update(blueScore=132002, daaScore=34240, parentsByLevel=[[BLOCK]], palwStateRoot=root)
                return dict(isSynced=True, block=b)

        def proof(peer, checkpoint):
            self.assertEqual((checkpoint["block"], checkpoint["parentStateRoot"]), (BLOCK, "88"*64))
            return rows

        def run():
            return overlap.observe_paid_overlap([Peer(r) for r in fixture.clients], [r.pin for r in fixture.clients],
                                                PROFILE, MODEL, registration=quote)
        with patch.object(overlap, "post_root", return_value=root), patch.object(overlap, "read_committed_court_rows", proof):
            changed = False
            review = run()
            self.assertTrue(review["paidJobHeld"] and review["fundingPreviewMatched"])
            self.assertFalse(review["signingAuthorized"])
            changed = True
            with self.assertRaisesRegex(ValueError, "changed template"):
                run()
