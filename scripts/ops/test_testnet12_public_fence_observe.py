"""Exercise the four-peer diagnostic without opening a real socket."""
import json
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import testnet12_public_fence_observe as probe
from test_testnet12_public_fence_preflight import snapshot


OLD, NEW, AMOUNT = "a" * 128, "e" * 128, 20_165_333_013


class Peer:
    def __init__(self, cohort, index):
        self.cohort = cohort
        self.index = index
        self.keys = []

    def call(self, method, args=None):
        if method == "getBlockDagInfo":
            self.cohort.reads += 1
            self.cohort.tip = OLD if self.cohort.reads == 1 else NEW
            return {"sink": self.cohort.tip}
        assert method == "getPalwFenceSchedule"
        tip = self.cohort.tip
        if args["view"] == "tb1-committee":
            value = dict(network="testnet-12", commonRolesActivationDaa=24618, nowDaa=30639,
                         selectedTip=tip, selectedTipBlueScore=30739, initialRecovery={"state": "absent"},
                         timingInput="verified_plan", bootstrapPreparation=None)
        elif args["view"] == "mad2-admission":
            value = dict(kind="palwMad2Admission", selectedBlock=tip, selectedDaa=30639, nowDaa=30640,
                         authorityEnrolled=False, authority=None)
        else:
            assert args["view"] == "tb1-common-candidates"
            self.keys.append(args["key"])
            point, exposure, limit = args["key"].split("/")
            if self.index == 3 and int(exposure) == AMOUNT and (point == OLD or self.cohort.always):
                raise RuntimeError(self.cohort.error)
            seats = [] if point == OLD else [dict(operator="f"*128, transactionId="d"*128, index=0)]
            value = dict(point=point, exposureSompi=int(exposure), maxCandidates=int(limit),
                         commonRolesActive=True, seats=seats)
            if point == NEW and int(exposure) == AMOUNT:
                value.update(self.cohort.overrides)
        return dict(available=True, found=True, viewJson=json.dumps(value))


class CandidateObservations(unittest.TestCase):
    def setUp(self):
        self.cohort = SimpleNamespace(reads=0, error=probe.TB1_UNAVAILABLE, always=False, overrides={})
        self.peers = [Peer(self.cohort, i) for i in range(4)]

    def collect(self, amount=AMOUNT):
        def selected(peers, tip, **kwargs):
            return snapshot(30639, 30639, tip)
        with patch.object(probe, "observe", selected), patch.object(probe, "read_committed_court_rows", return_value={b"unrelated": b"record"}):
            return probe.collect(self.peers, exposure_sompi=amount)

    def test_same_daa_replacement_rechecks_every_amount_on_every_peer(self):
        result = self.collect()
        self.assertEqual(result["candidateReadAttempts"], 2)
        self.assertEqual(result["additionalExposureSompi"], AMOUNT)
        self.assertEqual(result["before"]["checkpoint"]["block"], NEW)
        for peer, view in zip(self.peers, result["views"]):
            self.assertEqual(peer.keys, [f"{block}/{n}/4096" for block in (OLD, NEW) for n in (1, 100000000, AMOUNT)])
            self.assertEqual(view[str(AMOUNT)]["seats"], 1)

    def test_unknown_failure_does_not_retry(self):
        self.cohort.error += " unrelated"
        with self.assertRaises(RuntimeError):
            self.collect()
        self.assertEqual(self.cohort.reads, 1)

    def test_second_would_block_does_not_publish_partial_observation(self):
        self.cohort.always = True
        with self.assertRaises(RuntimeError):
            self.collect()
        self.assertEqual(self.cohort.reads, 2)

    def test_reject_wrong_tip_or_terms_after_retry(self):
        for replacement in (dict(point=OLD), dict(exposureSompi=1), dict(maxCandidates=4)):
            with self.subTest(fields=list(replacement)):
                self.cohort.reads = 0
                self.cohort.overrides = replacement
                with self.assertRaisesRegex(ValueError, "candidate_probe_mismatch"):
                    self.collect()

    def test_original_diagnostic_and_invalid_terms(self):
        for bad in (True, 0, -1, 2**64):
            with self.assertRaises(ValueError):
                self.collect(bad)
        self.assertEqual(self.cohort.reads, 0)
        self.assertNotIn("additionalExposureSompi", self.collect(None))
        self.assertEqual(self.cohort.reads, 1)
