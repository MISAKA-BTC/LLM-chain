"""Set T12_EPOCH_ROOT to the audit root containing market47 and dag12."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_market47 import check_evm, check_position, inspect, load


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires market47 and dag12")
class Market47(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = load(Path(os.environ["T12_EPOCH_ROOT"]))

    def test_two_diagnostics_and_two_index_conditions(self):
        out = inspect(self.data)
        self.assertEqual((out["peers"], out["sameParentMissingMarket"], out["staleParent"]), (4, 28, 4))
        self.assertNotEqual(out["sameParentAction"], out["staleParentAction"])
        self.assertEqual(sorted(out["legacyUnitsByLine"].values()), [198, 10000])
        self.assertIsNone(out["moe3PositionAtoms"])
        self.assertIsNone(out["settlementPending"])
        self.assertEqual(out["heldMixedSamples"], 3)
        self.assertEqual((out["indexedForkHeight"], out["priorUnindexedOldBranches"]), (112513, 2))
        self.assertFalse(out["unindexedStateEstablished"])
        self.assertFalse(out["evmFixVerified"])

    def test_reject_wrong_diagnostic_even_with_same_retry(self):
        for field in ("stale", "rows"):
            data = dict(self.data)
            data["probe.json"] = deepcopy(data["probe.json"])
            for peer in data["probe.json"].values():
                if field == "stale":
                    peer["stale"]["code"] = "NotFinalized"
                else:
                    peer["rows"][0]["code"] = "NativeUnavailable"
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "diagnostic"):
                check_position(data, data["report.json"])

    def test_mixed_tips_remain_held_even_at_equal_daa(self):
        report = deepcopy(self.data["report.json"])
        held = report["held"][-1]
        self.assertEqual(report["points"][held[1]][1], report["points"][held[2]][1])
        held[2] = held[1]
        with self.assertRaisesRegex(ValueError, "mixed sample"):
            check_position(self.data, report)

    def test_indexed_canonical_refusal_and_unindexed_defaults_are_distinct(self):
        evm, prior = deepcopy(self.data["evm.json"]), deepcopy(self.data["evm2-check.json"])
        row = next(r for r in evm["balance"] if "error" in r["response"])
        row["response"] = {"result": "0x0"}
        with self.assertRaisesRegex(ValueError, "canonical refusal"):
            check_evm(evm, prior, evm["tip"])
        next(r for r in prior["rows"] if not r["evmResolved"])["evmResolved"] = True
        with self.assertRaisesRegex(ValueError, "old EVM observation"):
            check_evm(self.data["evm.json"], prior, evm["tip"])
