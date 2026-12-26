from unittest import TestCase

import testnet12_tb1_rc3_cadence as cadence
from testnet12_tb1_native_preview import compact_rounds, E, read


class Cadence(TestCase):
    def test_exact_pair_and_same_stride(self):
        rows = [(None, i, i//2, i) for i in range(5)]
        hits, both = cadence.paired_closes(rows, compact_rounds(), 16, 368)
        self.assertEqual(hits[392, 410], 4)
        self.assertEqual(both[392, 410, 736], 4)
        self.assertEqual(both[392, 410, 745], 0)
        self.assertEqual(hits[396, 410], 0)  # EXEC at release
        self.assertEqual(hits[392, 414], 0)  # PANEL at release
        self.assertEqual(hits[394, 402], 0)  # too few children
        self.assertEqual(hits[387, 410], 2)  # Only the rotations with EXEC at 194 reach Final at 210.
        self.assertEqual(hits[386, 410], 0)
        self.assertEqual(hits[385, 410], 0)

    def test_skip_cannot_be_an_exact_close(self):
        rows = [(None, 2*i, i//2, i) for i in range(5)]
        hits, both = cadence.paired_closes(rows, compact_rounds(), 16, 368)
        self.assertEqual(both[784, 820, 1472], 4)
        self.assertFalse(any(a % 2 or p % 2 for a, p in hits))
        self.assertFalse(any(k % 2 for _, _, k in both))

    def test_invalid_history_or_deadline(self):
        rows = [(None, i, i//2, i) for i in range(5)]
        for bad in (rows[::-1], rows[:2], [(None, True, 0, 0), *rows[2:]]):
            with self.assertRaisesRegex(ValueError, "score cycle"):
                cadence.paired_closes(bad, compact_rounds(), 16, 368)
        with self.assertRaisesRegex(ValueError, "paid windows"):
            cadence.paired_closes(rows, compact_rounds(), 16, 367)

    def test_public_snapshot(self):
        history = read(E/"tb1-rc3-history-478.json")
        result = cadence.review(history)
        self.assertEqual(result, read(E/"tb1-cli-timing-578.json")["cadence"])
        self.assertEqual(result["commonPairAndStrideCounts"]["following"]["recent"], 0)
        self.assertEqual(result["commonPairAndStrideCounts"]["earlier"]["following"], 0)
        history["selectedScores"][7][1] += 1
        with self.assertRaisesRegex(ValueError, "wrong RC3 history"):
            cadence.review(history)

    def test_absolute_pairs_include_every_fixed_schedule_without_resetting_the_origin(self):
        rows = [(None, i, i//2, i) for i in range(7)]
        kwargs = dict(generations=4, lifecycle=[False, True, False, False, False, False], local_packets=True)
        pairs = cadence.independent_closes(rows, compact_rounds(), 16, 368, **kwargs)
        fixed = cadence.rolling_closes(rows, compact_rounds(), 16, 368, **kwargs)
        self.assertEqual(pairs[0], fixed[0].keys())
        for i in range(1, 4):
            self.assertTrue(fixed[i])
            self.assertNotIn((392, 410), pairs[i])
            self.assertTrue(all((a+i*stride, p+i*stride) in pairs[i] for a, p, stride in fixed[i]))
        kwargs['lifecycle'] = [True]*6
        self.assertFalse(any(cadence.independent_closes(rows, compact_rounds(), 16, 368, **kwargs)))

    def test_third_exec_window_separates_even_without_competing_transactions(self):
        report = cadence.rc3_close_ranges()
        for case, lower in (("observedOccupancy", 1870), ("empty", 1869)):
            rows = report[case]
            self.assertGreater(rows[1]["sharedPairs"], 0)
            self.assertEqual(rows[2]["sharedPairs"], 0)
            self.assertEqual(rows[2]["withMerges"]["exec"][0], lower)
            self.assertEqual(rows[2]["recent"]["exec"][1], 1867)
        self.assertEqual(report, read(E/"tb1-close-ranges-605.json"))

    def test_service_bound_matches_independent_two_period_walk(self):
        from bisect import bisect_left
        result = cadence.service_bound()
        self.assertEqual(result, read(E/"tb1-service-bound-621.json"))
        self.assertEqual(result["minimumGap"], 2)
        self.assertEqual(result["extraGapPerPeriodBlue"], 4)
        scores = read(E/"tb1-rc3-room-603.json")["selectedScores"]
        gaps = []
        for start in (2, 94):
            trace, steps, _ = cadence.repeat_scores(scores[start:], 1600, 1)
            daa = [row[2] for row in trace]
            values = []
            for service in range(344, 344+314):
                offsets = []
                for i in range(len(steps)):
                    origin = daa[i]+2*service
                    if start == 2:
                        publication = bisect_left(daa, origin+207)+3
                        final = cadence.earliest_paid_final(trace, publication)
                        pos = bisect_left(daa, daa[final]-16)
                    else:
                        pos = bisect_left(daa, origin+198)-1
                    offsets.append(trace[pos][1]-trace[i][1])
                values.append(min(offsets) if start == 2 else max(offsets))
            gaps.append(values)
        actual = [a-b for a, b in zip(*gaps)]
        self.assertGreaterEqual(min(actual), result["minimumGap"])
        self.assertEqual(actual[157:], [gap+4 for gap in actual[:157]])


class HeaderIntervals(TestCase):
    def test_wrap_and_cost_limits(self):
        def run(times, timing):
            rows = [(None, i, i//2, t) for i, t in enumerate(times)]
            return cadence.rolling_closes(rows, compact_rounds(), 16, 368, generations=4, timing=timing)

        times = [100, 150, 200, 250, 300]
        baseline = run(times, None)
        self.assertEqual(run(times, (0, 0)), baseline)
        self.assertEqual(run(times, (50, 50)), baseline)
        self.assertEqual(run(times, (51, 51)), run([v + 100000 for v in times], (51, 51)))
        for timing in ((10000, 0), (0, 10000)):
            self.assertFalse(any(run(times, timing)))
        for invalid in ((True, 0), (0, -1), (2.5, 0), (1,)):
            self.assertRaises(ValueError, run, times, invalid)
        self.assertRaises(ValueError, run, [0, 1, 2, 1, 3], (1, 1))


class ReleaseBounds(TestCase):
    def test_two_full_periods_by_forward_walk(self):
        result = cadence.release_bound()
        self.assertEqual(result, read(E/"tb1-release-bound-634.json"))
        self.assertEqual((result["notExcluded"], result["cases"]), (0, 1884))
        scores = read(E/"tb1-rc3-room-603.json")["selectedScores"]
        # Walk every phase without using repeat_scores or binary searches.
        def walk(start):
            steps = [(b[1]-a[1], b[2]-a[2]) for a, b in zip(scores[start:], scores[start+1:])]
            first, sixth, last = {}, {}, {}
            for i in range(len(steps)):
                blue = daa = 0
                recent = [0]
                for j in range(3000):
                    b, d = steps[(i+j) % len(steps)]
                    blue += b
                    daa += d
                    recent.append(blue)
                    if d and 900 <= daa <= 1260:
                        first[daa] = min(first.get(daa, blue), blue)
                        last[daa] = max(last.get(daa, 0), recent[-2])
                        later = blue + sum(steps[(i+j+k) % len(steps)][0] for k in range(1, 7))
                        sixth[daa] = min(sixth.get(daa, later), later)
                    if daa > 1260:
                        break
            return first, sixth, last

        low, panel_low, _ = walk(2)
        _, _, high = walk(94)
        for period in range(2):
            start = 934 + 157*period
            conflicts = [max(low[p-13]-high[e], panel_low[e]-high[p])
                         for e in range(start, start+157) for p in range(e+1, e+13)]
            self.assertEqual(min(conflicts), 1+2*period)
            self.assertEqual(min(conflicts), result["minimumConflictBlue"] + period*result["driftBluePerPeriod"])

    def test_early_release_exhausts_adjacent_windows(self):
        from testnet12_tb1_native_preview import inputs, late_exec_rounds, recovery
        result = cadence.early_release_bound()
        self.assertEqual(result, read(E/"tb1-early-release-635.json"))
        self.assertEqual(result["columnZero"], dict(limit=100000, overlapLanesOnly=142302,
                                                   adjacent=94407, oneDaaOverlap=165543))
        profile = inputs()[2]
        plan = late_exec_rounds()
        proposal = dict(rounds=plan, validFromDaa=0, evidenceUntilExclusive=512)
        retained = set()
        for ex in range(17, 198):
            plan["EXEC"]["releaseFromDaa"] = ex
            for panel in range(ex+1, min(215, ex+13)):
                plan["PANEL"]["releaseFromDaa"] = panel
                if panel < 205:
                    self.assertRaisesRegex(ValueError, "TB1 column 0", recovery.single_assignment_capacity,
                                           profile, proposal)
                else:
                    recovery.single_assignment_capacity(profile, proposal)
                    retained.add((ex, panel))
        self.assertEqual(retained, {(c["execRelease"], c["panelRelease"]) for c in result["cases"]})
        self.assertEqual(len(retained), 15)
        self.assertEqual(result["notExcluded"], 0)
        self.assertEqual(result["minimumConflictBlue"], 1)
        self.assertEqual(sum(c["execDeficitBlue"] <= 0 for c in result["cases"]), 1)
        fourth = result["fourthGeneration"]
        self.assertEqual(fourth["minExecReleaseFromRecovery"], 1033)
        self.assertGreaterEqual(fourth["minExecReleaseFromRecovery"], fourth["coveredFrom"])
