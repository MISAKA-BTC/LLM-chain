import json
import unittest
from copy import deepcopy

import testnet12_tb1_common_search as search
import testnet12_tb1_service_time as timing
from testnet12_tb1_cut_bodies import activation_window
from testnet12_tb1_generation import preview
from testnet12_tb1_generation_candidate import plan, unsigned_trial


class UnsignedSearch(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = json.loads((preview.E/"tb1-calendar-1220.json").read_bytes())

    def test_one_opening_all_histories_and_both_s2_phases(self):
        original = deepcopy(self.data)
        common = search.search(self.data, (316,), timing=timing.retained())
        split = search.search(self.data, (316,), split=True)
        self.assertEqual(original, self.data)
        for result in (common, split):
            self.assertEqual(result["stop"], "witness")
            self.assertFalse(result["accepted"] or result["nativeAdmissionConfirmed"]
                             or result["publicTimingConfirmed"] or result["signingAuthorized"])
            self.assertEqual(result["origins"], dict(registration=[8], allocation=[4], joined=[307], s2=[0, 1]))
            self.assertEqual(result["budget"]["replays"], 256)
            self.assertEqual(result["verification"]["patternsPerTrace"], 64)
            trial = result["candidate"]
            self.assertEqual(trial["successor_windows"], [[136, 143], [144, 152], [284, 316]])
            self.assertEqual([cuts[-1] for cuts in trial["successor"]], [331, 347, 625])
            self.assertEqual(trial["service"], 316)
            # The existing Holder entry cannot install experimental clocks.
            with self.assertRaises(TypeError):
                plan(self.data["identity"], **trial, indexed=self.data["indexed"])
        self.assertEqual(common["candidate"]["windows"], common["candidate"]["successor_windows"])
        self.assertEqual(split["candidate"]["windows"], [[135, 142], [143, 151], [284, 316]])
        self.assertEqual(common["verification"]["ruleId"], split["verification"]["ruleId"])
        self.assertNotEqual(common["candidate"]["initial"], split["candidate"]["initial"])
        self.assertNotEqual(common["verification"]["dutyAssignment"], split["verification"]["dutyAssignment"])
        self.assertNotEqual(common["verification"]["reviewPacketSha256"], split["verification"]["reviewPacketSha256"])
        self.assertEqual(common["verification"]["minIntakeMs"], dict(registration=21944, allocation=183340, joined=151839))

        measured = common["verification"]["timeBudget"]
        self.assertEqual((measured["costsMs"]["producer"], measured["costsMs"]["inventory_and_replay"]), (11157, 13500))
        self.assertEqual(measured["traces"]["registration"]["minima"]["original"]["slackMs"], 10787)
        self.assertEqual(measured["traces"]["joined"]["minima"]["approval"]["slackMs"], 126505)
        self.assertTrue(measured["fitsHistoricalLowerBound"])
        self.assertIsNone(measured["fitsSuppliedBudget"])
        self.assertEqual(len(measured["unmeasured"]), 3)
        self.assertFalse(measured["publicTimingConfirmed"] or measured["signingAuthorized"])

    def test_unsigned_first_vss_spare_on_fixed_histories(self):
        from testnet12_tb1_first_window import spare_plan
        origins = dict(registration=[8], allocation=[4], joined=[307], s2=[0, 1])
        frames = []
        for key, history in search.histories(self.data).items():
            clock = search.Clock(history)
            frames.extend(clock.frames(i, 316, 284)[0] for i in origins[key])
        initial = search.arrange(frames, 269, 286, paid_spare=3)
        self.assertEqual(initial[:2], [spare_plan()[k]["vssAndFreezeBlue"] for k in ("EXEC", "PANEL")])
        self.assertEqual(initial[2], [287, 341, 358, 375, 391, 564])
        for clock, anchor, _, _ in frames:
            for lane in initial[:2]:
                for a, b, width in zip(lane[:4], lane[1:5], search.STEPS[1:], strict=True):
                    self.assertGreaterEqual(clock.index[anchor+b]-clock.index[anchor+a], width+3)
        with self.assertRaises(ValueError):
            search.arrange(frames, 269, 286, paid_spare=True)
        windows = [[136,143],[144,152],[284,316]]
        candidate = dict(self.data["trials"]["early"], initial=initial, service=316,
                         windows=windows, successor_windows=deepcopy(windows),
                         successor=[[172,224,244,262,278,331],[71,120,139,155,172,347],[350,404,422,438,454,625]])
        budget = dict(replays=0)
        result = search.verify(self.data, candidate, origins, budget, timing.retained())
        self.assertEqual(budget["replays"], 256)
        self.assertEqual(result["minIntakeMs"], dict(registration=21944, allocation=183340, joined=151839))
        self.assertFalse(result["timeBudget"]["signingAuthorized"] or result["timeBudget"]["publicTimingConfirmed"])

    def test_slower_worker_cannot_reselect_a_calendar(self):
        costs = timing.Costs(267188, 267188, 0, 0, 0)
        result = search.search(self.data, (316,), timing=(costs, dict(run="sensitivity")))
        self.assertEqual(result["origins"]["registration"], [8])
        report = result["verification"]["timeBudget"]
        self.assertEqual(report["traces"]["registration"]["misses"]["original"], 384)
        self.assertEqual(report["traces"]["allocation"]["misses"]["approval"], 160)
        self.assertFalse(report["fitsHistoricalLowerBound"] or report["fitsSuppliedBudget"])

    def test_approval_and_final_cannot_spend_the_same_interval(self):
        rows = [(None, i, i, i*100) for i in range(10)]
        costs = timing.Costs(100, 300, 0, 0, 200)
        self.assertEqual(timing.panel_slots(rows, 1, 8, set(), 0, costs), (300, 200))
        self.assertEqual(timing.panel_slots(rows, 1, 8, {8}, 0, costs), (200, 100))
        self.assertEqual(timing.panel_slots(rows, 1, 8, {5}, 0, costs), (200, 100))
        self.assertEqual(timing.panel_slots(rows, 1, 8, {3, 4, 5, 6}, 0, costs), (None, None))
        with self.assertRaisesRegex(ValueError, "incomplete"):
            timing.Review(costs, {}).report()
        for invalid in (True, -1, 1.5):
            with self.assertRaises(ValueError):
                timing.Costs(100, 100, invalid, 0, 0)

    def test_incoming_release_controls_activation_ceiling(self):
        current = dict(EXEC=dict(releaseFromDaa=135, deadlineExclusiveDaa=142),
                       ROLE=dict(releaseFromDaa=284, deadlineExclusiveDaa=316))
        self.assertEqual(activation_window(current, 316, 0), (316, 451))
        self.assertEqual(activation_window(current, 316, 0, 452), (316, 452))
        self.assertEqual(activation_window(current, 316, 0, 449), (316, 449))

    def test_finite_search_and_signed_window_guards(self):
        for services in ([], [316]*9, [True], [369]):
            with self.assertRaises(ValueError):
                search.search(self.data, services)
        with self.assertRaises(ValueError):
            search.search(self.data, max_groups=search.MAX_GROUPS+1)
        trial = deepcopy(self.data["trials"]["early"])
        for role in ([312, 345], [313, 345], [312, 343]):
            windows = trial["windows"][:2] + [role]
            with self.assertRaisesRegex(ValueError, "changed trial window"):
                unsigned_trial(self.data["identity"], **trial, service=368, successor_windows=windows,
                               indexed=self.data["indexed"])
        result = search.search(self.data, (368,), split=True)
        self.assertEqual(result["stop"], "subset_exhausted")
        self.assertIsNone(result["candidate"])

    def test_cli_only_accepts_independently_pinned_worker_timing(self):
        from dataclasses import asdict
        from hashlib import sha256
        from pathlib import Path
        from subprocess import run
        import sys
        from tempfile import TemporaryDirectory

        claim = "a"*128
        target = timing.Workload("SmolLM2-1.7B", "b"*64, "c"*64, "d"*64, 98, 2)
        def stage(block, *events):
            return dict(claim=claim, selectedBlock=block*128,
                        monotonicNs={event: i*1_000_001 for i, event in enumerate(events)})
        record = dict(schema="paid-job-worker-events-v1", workload=asdict(target), claim=claim, stages=dict(
            original=stage("1", "exec_observed", "producer_finished", "original_submitted"),
            approval=stage("2", "panel_observed", "inventory_replay_finished", "approval_submitted"),
            final=stage("3", "approval_observed", "final_submitted"),
        ))

        def pin(directory, name, doc):
            raw = json.dumps(doc).encode()
            path = directory/name
            path.write_bytes(raw)
            return str(path), sha256(raw).hexdigest()

        cmd = [sys.executable, search.__file__, str(preview.E/"tb1-calendar-1220.json"),
               "--services", "316", "--require-budget"]
        with TemporaryDirectory() as temp:
            directory = Path(temp)
            target_pin = pin(directory, "target.json", asdict(target))
            capture_pin = pin(directory, "capture.json", record)
            result = run(cmd + ["--timing-target", *target_pin, "--timing-capture", *capture_pin],
                         capture_output=True, check=True)
            report = json.loads(result.stdout)["verification"]["timeBudget"]
            self.assertTrue(report["fitsSuppliedBudget"])
            self.assertFalse(report["publicTimingConfirmed"] or report["signingAuthorized"])
            self.assertEqual(set(report["costsMs"].values()), {2})

            bad_pin = capture_pin[0], "0"*64
            result = run(cmd + ["--timing-target", *target_pin, "--timing-capture", *bad_pin],
                         capture_output=True)
            self.assertEqual(result.returncode, 2)
            self.assertIn(b"digest mismatch", result.stderr)
            result = run(cmd + ["--budget-ms", "2", "2", "2", "2", "2"], capture_output=True)
            self.assertEqual(result.returncode, 2)
            report = json.loads(result.stdout)["verification"]["timeBudget"]
            self.assertTrue(report["fitsNumericProjection"])
            self.assertIsNone(report["fitsSuppliedBudget"])

            record["workload"]["generated_tokens"] = 3
            with self.assertRaisesRegex(ValueError, "workload mismatch"):
                capture_pin = pin(directory, "capture.json", record)
                timing.pinned_timing(Path(target_pin[0]), target_pin[1], Path(capture_pin[0]), capture_pin[1])

            saved = preview.E/"paid-cli-557.json"
            with self.assertRaisesRegex(ValueError, "invalid worker timing capture"):
                timing.pinned_timing(Path(target_pin[0]), target_pin[1], saved, sha256(saved.read_bytes()).hexdigest())
