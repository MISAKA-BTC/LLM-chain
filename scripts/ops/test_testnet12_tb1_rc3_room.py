from copy import deepcopy
from unittest import TestCase
from unittest.mock import patch

import testnet12_tb1_rc3_room as room
from testnet12_tb1_native_preview import COMPACT, E, PACE, WINDOW, compact_rounds, inputs, pace_rounds, read, window_rounds
from testnet12_registrant_observation import digest


class Room(TestCase):
    @classmethod
    def setUpClass(cls):
        cls.resources = inputs()
        cls.rates = {k: room.stage_rates(v) for k, v in cls.resources[2]["phases"].items()}
        cls.flat = [(None, i, i//2, i) for i in range(5)]

    def test_fixed_deadlines_and_disjoint_preparation(self):
        dense = self.resources[3]["dense"]["rounds"]
        for plan in (compact_rounds(), pace_rounds(self.resources[3]), window_rounds()):
            for key, row in plan.items():
                for clock in ("releaseFromDaa", "deadlineExclusiveDaa"):
                    self.assertEqual(row[clock], dense[key][clock])
            self.assertLess(plan["PANEL"]["vssAndFreezeBlue"][4], plan["EXEC"]["vssAndFreezeBlue"][0])
        changed = deepcopy(self.resources[3])
        changed["dense"]["rounds"]["EXEC"]["vssAndFreezeBlue"][1] += 1
        with self.assertRaisesRegex(ValueError, "widths"):
            pace_rounds(changed)

    def test_window_trial_extrapolation_is_separate_from_observed_coverage(self):
        report = read(E/"tb1-rc3-room-485.json")
        history = read(E/"tb1-rc3-history-478.json")["selectedScores"]
        rows = report["selectedScores"]
        self.assertEqual(rows[:len(history)], history)
        self.assertEqual(rows[-1], report["last"])
        self.assertEqual(report["observation"]["point"]["block"], rows[-1][0])
        self.assertEqual(room.observed_cuts(rows, window_rounds()), report["observed"])
        self.assertEqual(report["observed"]["firstUncovered"], 128)
        for name, window in dict(fit=history[2:], earlier=history[2:59], following=history[58:],
                                 extended=rows[2:], increment=rows[len(history)-1:]).items():
            with self.subTest(name=name):
                run = room.cycle(window, window_rounds(), (752, 368), report["phases"],
                                 report["finalWidth"], generations=4)
                self.assertEqual(run, read(E/"tb1-worker-clock-509.json")["replayed485"][name])
        self.assertFalse(report["adopted"] or report["signingInput"])

    def test_extended_history_does_not_establish_successor_readiness(self):
        old = read(E/"tb1-rc3-room-485.json")
        report = read(E/"tb1-rc3-room-500.json")
        rows = report["selectedScores"]
        n = len(old["selectedScores"])
        self.assertEqual(rows[:n], old["selectedScores"])
        self.assertEqual(report["previewSha256"], old["previewSha256"])
        self.assertEqual(rows[-1][1:3], [131122, 32172])
        self.assertEqual(report["observation"]["point"]["block"], rows[-1][0])
        self.assertEqual(room.observed_cuts(rows, window_rounds()), report["observed"])
        self.assertEqual(report["observed"]["firstUncovered"], 152)
        for name, window in dict(extended=rows[2:], increment=rows[n-1:]).items():
            run = room.cycle(window, window_rounds(), (752, 368), old["phases"], old["finalWidth"], generations=4)
            self.assertEqual(run, report["cycleSensitivity"][name])
            self.assertEqual(run["generations"][1]["continuing"], 0)
        self.assertFalse(report["adopted"] or report["signingInput"])

    def test_ordinary_lifecycle_occupancy_stays_with_its_selected_edge(self):
        receipt = read(E/"tb1-worker-traffic-512.json")
        report = read(E/receipt["history"])
        preview = read(E/receipt["preview"])
        self.assertEqual((digest(report), digest(preview)), (receipt["historyDigest"], receipt["previewDigest"]))
        identity = read(E/"tb1-rc3-trace-456.json")["rc3"]
        with patch.object(room.rc3, "check_assets") as check:
            plan, stride, _ = room.fixed_preview(preview, receipt["observation"], report["first"], None, identity, COMPACT)
            check.assert_called_once_with(preview, None)
        rows, busy = report["selectedScores"], receipt["occupied"]
        self.assertEqual((len(rows), len(busy), sum(busy)), (165, 165, 38))
        for key, start in (("full", 2), ("recent", 94), ("additional", 142)):
            baseline = report["cycleSensitivity"]["465"][key]
            self.assertEqual(receipt["windows"][key]["empty"], baseline)
            trial = room.cycle(rows[start:], plan, stride, self.rates, 16, generations=4, lifecycle=busy[start+1:])
            self.assertEqual(trial, read(E/"tb1-cli-timing-578.json")["windows"][key])
        recent = read(E/"tb1-cli-timing-578.json")["windows"]["recent"]["generations"]
        self.assertEqual([g["continuing"] for g in recent], [55, 55, 55, 55])
        self.assertEqual(recent[0]["outcomes"]["occupiedRecovery"], 15)
        for bad in ([], [False]*5, [False]*3+[1]):
            with self.assertRaisesRegex(ValueError, "lifecycle flag"):
                room.cycle(self.flat, plan, stride, self.rates, 16, lifecycle=bad)

    def test_keep_first_origin_for_rollover(self):
        def counts(stride):
            report = room.cycle(self.flat, compact_rounds(), (stride, 368), self.rates, 16)
            return [r["continuing"] for r in report["generations"]]
        self.assertEqual(counts(736), [4, 4])
        self.assertEqual(counts(745), [4, 0])
        report = room.cycle(self.flat, pace_rounds(self.resources[3]), (774, 368), self.rates, 16)
        self.assertEqual(report["generations"][0]["outcomes"], dict(lateClose=4))
        self.assertEqual(report["generations"][1]["entering"], 0)

    def test_coverage_is_not_success(self):
        plan = compact_rounds()
        rows = [(None, i, i//2, i) for i in range(58) if i != 56]
        self.assertEqual(room.observed_cuts(rows, plan),
                         dict(cuts=[dict(cut=56, covered=2, allThrough=1)], firstUncovered=120))
        self.assertEqual(room.observed_cuts(rows[:10], plan), dict(cuts=[], firstUncovered=56))
        for bad in (rows[:2], rows[::-1], rows[::4]):
            with self.assertRaisesRegex(ValueError, "invalid score"):
                room.cycle(bad, plan, (736, 368), self.rates, 16)

    def test_competing_heartbeat_not_deferrable(self):
        rows = [("a", 10, 20, 10), ("b", 12, 20, 30)]
        blocks = dict(b=dict(mergeSetBluesHashes=["a", "c"], mergeSetRedsHashes=[], selectedParentHash="a",
                             header=dict(parentsByLevel=[["a", "c"]])), c=dict(header=dict(timestamp=14)))
        for heartbeat in (True, False):
            sides = dict(a=dict(heartbeat=True), c=dict(heartbeat=heartbeat, eligible=not heartbeat))
            event, = room.merge_history(rows, blocks, sides)
            self.assertEqual(event["sideBodiesEligible"], not heartbeat)
            self.assertEqual(event["sideBlues"][0]["offsetFromParentMs"], 4)

    def test_recompute_public_preview_and_reject_mutation(self):
        for tag, idx, mode in [(459, 464, PACE), (462, 465, COMPACT), (484, 485, WINDOW)]:
            receipt = read(E/f"tb1-native-preview-{tag}.json")
            report = read(E/f"tb1-rc3-room-{idx}.json")
            self.assertEqual(digest(receipt), report["previewSha256"])
            who = read(E/"tb1-rc3-trace-456.json")["rc3"]
            args = report["observation"], report["first"], None, who, mode
            # The private balances are separately pinned in the operator replay.
            with patch.object(room.rc3, "check_assets") as check:
                plan, terms, _ = room.fixed_preview(receipt, *args)
                check.assert_called_once_with(receipt, None)
                self.assertEqual(plan, report["relativeRounds"])
                self.assertEqual(terms, (report["blueStride"], 368))
                for section, key in (("native", "assignment"), ("native", "committedRoot"),
                                     ("native", "lifecycleSlotClear"), ("initial", "latestPossibleFinalDaa")):
                    bad = deepcopy(receipt)
                    bad["trials"][0][section][key] = False
                    with self.assertRaisesRegex(ValueError, "assignment"):
                        room.fixed_preview(bad, *args)
                for key in ("submitted", "adopted", "signingAuthorized"):
                    with self.assertRaisesRegex(ValueError, "scope"):
                        room.fixed_preview(dict(receipt, **{key: True}), *args)
                with self.assertRaisesRegex(ValueError, "scope"):
                    room.fixed_preview(dict(receipt, point=dict(receipt["point"], block="0"*128)), *args)
