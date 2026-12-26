from unittest import TestCase

from testnet12_tb1_native_preview import compact_rounds, E, read
from testnet12_tb1_rc3_cadence import rolling_closes
from testnet12_tb1_rc3_room import cycle, prefix_once


class RollingCloses(TestCase):
    def setUp(self):
        self.flat = [(None, n, n//2, n) for n in range(5)]
        self.plan = compact_rounds()
        self.key = (392, 410, 736)

    def counts(self, rows, key, busy=None):
        choices = rolling_closes(rows, self.plan, 16, 368, generations=4, lifecycle=busy)
        return [choices[0][key[:2]], *(r[key] for r in choices[1:])]

    def test_each_rollover_keeps_the_original_phase_and_joint_stride(self):
        self.assertEqual(self.counts(self.flat, self.key), [4]*4)
        # The next epoch alone fits. Its shift may not be reset to 736.
        self.assertEqual(self.counts(self.flat, (392, 410, 738)), [4, 4, 0, 0])
        self.assertEqual(self.counts(self.flat, (392, 410, 737)), [4, 4, 4, 2])
        self.assertEqual(self.counts(self.flat, (392, 410, 745)), [4, 0, 0, 0])

    def test_recovery_uses_the_step_ending_at_the_origin_including_wrap(self):
        self.assertEqual(self.counts(self.flat, self.key, [False]*3+[True]), [3]*4)
        self.assertEqual(self.counts(self.flat, self.key, [True]*4), [0]*4)
        for mask in ([], [False]*3, [False, True, False, 0]):
            with self.assertRaisesRegex(ValueError, "lifecycle flag"):
                self.counts(self.flat, self.key, mask)
        for depth in (1, 5, True):
            with self.assertRaisesRegex(ValueError, "paid horizon"):
                rolling_closes(self.flat, self.plan, 16, 368, generations=depth)

    def test_paired_clock_upper_bounds_actual_ordinary_worker_fit(self):
        receipt = read(E/"tb1-worker-traffic-512.json")
        history = read(E/receipt["history"])
        for start in (2, 94, 142):
            rows = history["selectedScores"][start:]
            busy = receipt["occupied"][start+1:]
            bounds = self.counts(rows, self.key, busy)
            run = cycle(rows, self.plan, (736, 368), history["phases"], 16, generations=4, lifecycle=busy)
            for g, bound in enumerate(bounds):
                self.assertLessEqual(run["generations"][g]["continuing"], bound)
            if start == 2:
                self.assertEqual(bounds, [52, 0, 0, 0])
            if start == 94:
                self.assertEqual(bounds, [55]*4)

    def test_prefix_does_not_inherit_a_lifecycle_flag_from_the_tail(self):
        rows = [(None, n, n//2, n) for n in range(9)]
        rates = read(E/"tb1-rc3-room-465.json")["phases"]

        def run(flags, split=4, history=rows):
            return prefix_once(history, split, flags, self.plan, (736, 368), rates, 16)

        actual = run([True, False, True, False, False, False, False, False, False])
        self.assertEqual(actual["suffixSteps"], 4)
        trials = actual["byExtraBlue"]["0"]
        self.assertEqual(trials[0]["outcomes"], dict(occupiedRecovery=2, timingAndSlots=2))
        self.assertEqual([g["continuing"] for g in trials], [2]*4)
        # Only the four origins in the prefix can attempt recovery.
        self.assertEqual(run([False]*4+[True]+[False]*4)["byExtraBlue"]["0"][0]["continuing"], 4)
        for flags, split in (([False]*8, 4), ([False]*9, 8), ([0]*9, 4), ([True]*9, 0)):
            with self.assertRaisesRegex(ValueError, "missing observed"):
                run(flags, split)
        with self.assertRaisesRegex(ValueError, "invalid observed prefix"):
            run([False]*9, history=[rows[1], *rows[1:]])

    def test_later_exec_trial_keeps_the_other_seventeen_cuts_and_all_daa_terms(self):
        from testnet12_tb1_native_preview import LATE_EXEC, late_exec_rounds, inputs, _prepare
        late = late_exec_rounds()
        self.assertEqual(late["EXEC"]["vssAndFreezeBlue"][-1], 394)
        late["EXEC"]["vssAndFreezeBlue"][-1] -= 2
        self.assertEqual(late, self.plan)
        receipt = read(E/"tb1-native-preview-511.json")
        trial, body, opening = _prepare(LATE_EXEC, receipt["point"], receipt["candidate"], receipt["stableAnchor"], inputs())
        self.assertEqual((len(body), len(opening)), (1708, 400))
        self.assertEqual(trial["original"]["closeBlueGap"], 16)
        self.assertTrue(trial["original"]["fitsEarliestOriginal"])
        self.assertNotEqual(trial["firstSuccessor"], receipt["trials"][0]["firstSuccessor"])
        self.assertNotEqual(trial["bodySha256"], receipt["trials"][0]["bodySha256"])

    def test_updated_four_node_history_respects_the_same_calendar(self):
        from testnet12_tb1_native_preview import late_exec_rounds, COMPACT, LATE_EXEC
        from testnet12_registrant_observation import digest
        history = read(E/"tb1-rc3-room-517.json")
        corrected = read(E/"tb1-cli-timing-578.json")
        comparison = read(E/"tb1-shift-519.json")
        self.assertEqual(comparison["historyDigest"], digest(history))
        rows = history["selectedScores"]
        flags = history["occupied"]
        self.assertEqual((len(rows), len(flags), sum(flags)), (179, 179, 41))
        self.assertEqual(history["previous"], digest(read(E/"tb1-rc3-room-510.json")))
        self.assertEqual(history["priorOccupancy"], digest(read(E/"tb1-worker-traffic-512.json")))
        self.assertEqual(rows[:165], read(E/"tb1-rc3-room-510.json")["selectedScores"])
        self.assertEqual(flags[:165], read(E/"tb1-worker-traffic-512.json")["occupied"])
        for mode, plan, label in [(COMPACT, self.plan, 511), (LATE_EXEC, late_exec_rounds(), 519)]:
            case = comparison["cases"][mode]
            self.assertEqual(case["previewDigest"], digest(read(E/f"tb1-native-preview-{label}.json")))
            self.assertEqual(plan, case["plan"])
            args = (plan, (736, 368), history["phases"], 16)
            self.assertEqual(prefix_once(rows[2:], 92, flags[2:], *args), corrected["shifted"][mode]["afterOnePass"])
            for name, i in comparison["windowStartIndices"].items():
                trial = cycle(rows[i:], *args, generations=4, lifecycle=flags[i+1:])
                self.assertEqual(trial, corrected["shifted"][mode]["repeated"][name])
        for label, busy in (("noConflicts", False), ("observedLifecycle", True)):
            choices = [rolling_closes(rows[i:], self.plan, 16, 368, generations=4,
                                      lifecycle=flags[i+1:] if busy else None) for i in (2, 94)]
            shared = [len(set(a) & set(b)) for a, b in zip(*choices, strict=True)]
            self.assertEqual(shared, corrected["shared"][label])
            self.assertEqual(shared, [45, 0, 0, 0])

    def test_four_node_local_packet_conflicts_follow_the_selected_child(self):
        from testnet12_tb1_native_preview import late_exec_rounds
        from testnet12_registrant_observation import digest

        history = read(E/"tb1-rc3-room-550.json")
        previous = read(E/"tb1-rc3-room-517.json")
        result = read(E/"tb1-cli-timing-578.json")
        self.assertEqual(history["previous"], digest(previous))
        self.assertEqual(history["priorOccupancy"], digest(previous["occupied"]))
        self.assertEqual(result["historyDigest"], digest(history))
        rows, flags = history["selectedScores"], history["occupied"]
        self.assertEqual((len(rows), len(flags), sum(flags)), (225, 225, 53))
        self.assertEqual(rows[:179], previous["selectedScores"])
        self.assertEqual(flags[:179], previous["occupied"])
        self.assertEqual((result["width"], result["stride"]), (16, [736, 368]))
        for mode in ("upper", "local"):
            case = result["cases"][mode]
            local = mode == "local"
            bounds = [rolling_closes(rows[i:], self.plan, 16, 368, generations=4,
                                     lifecycle=flags[i+1:], local_packets=local) for i in (2, 94)]
            self.assertEqual([len(set(a) & set(b)) for a, b in zip(*bounds, strict=True)], case["shared"])
            for plan in (self.plan, late_exec_rounds()):
                ex = plan["EXEC"]["vssAndFreezeBlue"][-1]
                args = (plan, (736, 368), history["phases"], 16)
                expected = case[str(ex)]
                self.assertEqual(prefix_once(rows[2:], 92, flags[2:], *args, local_packets=local), expected["once"])
                for start, limits in zip((2, 94), bounds, strict=True):
                    trial = cycle(rows[start:], *args, generations=4, lifecycle=flags[start+1:], local_packets=local)
                    self.assertEqual(trial["generations"], expected[str(start)])
                    for g, actual in enumerate(trial["generations"]):
                        key = (ex, 410, 736) if g else (ex, 410)
                        self.assertLessEqual(actual["continuing"], limits[g][key])
        self.assertEqual([g["continuing"] for g in result["cases"]["local"]["392"]["94"]], [82, 60, 48, 47])
        self.assertEqual([g["continuing"] for g in result["cases"]["local"]["394"]["94"]], [77, 57, 47, 41])
