from copy import deepcopy
from unittest import TestCase
from unittest.mock import patch

import testnet12_tb1_rc3_room as room
from testnet12_tb1_native_preview import COMPACT, E, PACE, compact_rounds, inputs, pace_rounds, read
from testnet12_registrant_observation import digest


class Room(TestCase):
    @classmethod
    def setUpClass(cls):
        cls.resources = inputs()
        cls.rates = {k: room.stage_rates(v) for k, v in cls.resources[2]["phases"].items()}
        cls.flat = [(None, i, i//2, i) for i in range(5)]

    def test_fixed_deadlines_and_disjoint_preparation(self):
        dense = self.resources[3]["dense"]["rounds"]
        for plan in (compact_rounds(), pace_rounds(self.resources[3])):
            for key, row in plan.items():
                for clock in ("releaseFromDaa", "deadlineExclusiveDaa"):
                    self.assertEqual(row[clock], dense[key][clock])
            self.assertLess(plan["PANEL"]["vssAndFreezeBlue"][4], plan["EXEC"]["vssAndFreezeBlue"][0])
        changed = deepcopy(self.resources[3])
        changed["dense"]["rounds"]["EXEC"]["vssAndFreezeBlue"][1] += 1
        with self.assertRaisesRegex(ValueError, "widths"):
            pace_rounds(changed)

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
        for tag, idx, mode in [(459, 464, PACE), (462, 465, COMPACT)]:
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
