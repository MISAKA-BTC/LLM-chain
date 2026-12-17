"""Check the archived restart evidence, including the unsuccessful current reads."""
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from testnet12_reopen import summarize


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires restore-mac-03")
class IsolatedArchivalRestarts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_EPOCH_ROOT"])
        manifest = (root / "restore-mac-03.sha256").read_bytes()
        if hashlib.sha256(manifest).hexdigest() != "d4800975c84139fe92c7d4e78f541f67cba1487422c91a51f4f718411f9584f1":
            raise ValueError("changed restore-mac-03 inventory")
        cls.directory = root / "restore-candidate-wa50em1x.noindex"
        for line in manifest.decode().splitlines():
            digest, path = line.split()
            if (root / path).parent != cls.directory or hashlib.sha256((root / path).read_bytes()).hexdigest() != digest:
                raise ValueError(path)
        cls.result = json.loads((cls.directory / "result.json").read_text())
        cls.state = json.loads((cls.directory / "cold-state.json").read_text())
        cls.history = json.loads((cls.directory / "cold.claims.json").read_text())["claims"]

    def test_same_database_two_reopens_still_not_qualified(self):
        pin = dict(self.result["pin"])
        del pin["genesis"]
        comparison = summarize(self.directory, ("cold", "restart", "repeat"), pin,
                               [row["claim"] for row in self.history["originals"]])
        self.assertEqual(comparison, self.result["comparison"])
        self.assertEqual((pin["daa"], comparison["kernelRows"], comparison["historicalFinals"]), (2120, 367, 1))
        self.assertTrue(self.result["originalPreserved"])
        self.assertTrue(self.result["timingsComplete"])
        self.assertFalse(comparison["liveClaimReadsComplete"])
        self.assertFalse(self.result["qualification"])

    def test_all_current_rows_include_terminal_claims(self):
        views = self.state["inventoryViews"]
        ids = set(self.state["claims"]["parentCollections"]["claims"]["rowSha256"])
        self.assertEqual(ids, set(views["executors"]))
        self.assertEqual(ids, set(views["details"]))
        self.assertEqual(Counter(row["phase"] for row in views["executors"].values()),
                         {"panel_bound": 6, "provisional": 1, "voided": 10})
        for key in ("entered", "left", "vestingOnly", "missing", "originalInCurrent"):
            self.assertFalse(views[key], key)

    def test_original_contract_is_retained_without_current_claim(self):
        observed = self.state["claims"]
        originals = self.history["originals"]
        self.assertEqual(len(originals), 2)
        self.assertEqual(observed["missing"], {row["claim"] + "/" + kind: "not-found-at-current-tip"
                                              for row in originals for kind in ("detail", "lifecycle")})
        for row in originals:
            cid = row["claim"]
            self.assertIsNone(observed["parentCollections"]["claims"]["originalRowSha256"][cid])
            contract = observed["claims"][cid]["court"]["winnerCourtContract"]
            self.assertEqual(contract["originalBlock"], row["original"]["block"])
            self.assertEqual(contract["originalDeadlineExclusive"], row["deadline"])
            self.assertIs(contract["publicationReadiness"]["ready"], False)
