"""Replay journal observations only. Neither submission nor class telemetry
establishes inference start, acceptance, or unattended completion.
"""
from datetime import datetime, timedelta, timezone
from hashlib import sha256
import json
import os
from pathlib import Path
import unittest


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires public cadence76 snapshots")
class Cadence76(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_EPOCH_ROOT"])
        files = {}
        for name, digest in (
            ("raw", "8531f71bf01e9258563c9455c4d6d7fcd0a415b6bea0a5cc341422d6ee311450"),
            ("more", "26574913bd1a6367d354ade4f606a1558c18e44bedbadaf2ffb5652c4d33dfd5"),
        ):
            manifest = (root / "cadence76" / (name + ".sha256")).read_bytes()
            if sha256(manifest).hexdigest() != digest:
                raise ValueError(name)
            for line in manifest.decode().splitlines():
                expected, path = line.split()
                if path.startswith("cadence76/"):
                    raw = (root / path).read_bytes()
                    if sha256(raw).hexdigest() != expected:
                        raise ValueError(path)
                    files[Path(path).stem] = json.loads(raw)
        cls.files = files

    def test_journal_submission_intervals_belong_to_one_service(self):
        for key, unit in (("b", "misaka-t12-seat5"), ("c", "misaka-t12-node0")):
            events, paired = self.files["events-" + key], self.files["paired-" + key]
            checked = self.files["checked"][key]
            self.assertEqual(events["unit"], unit)
            for field in ("unit", "pid", "hashes"):
                self.assertEqual(events[field], paired[field])
            self.assertEqual(events["canonical"], checked["journalCanonical"])
            stamps = [mono for mono, _, kind in events["intervals"] if kind == "submit"]
            self.assertEqual(len(stamps), len(events["numbers"]))
            gaps = [b - a for a, b in zip(stamps, stamps[1:])]
            self.assertGreater(min(gaps), 0)
            self.assertEqual(len(gaps), checked["submit"][0])
            self.assertEqual(max(gaps), round(checked["submit"][4] * 1_000_000))

    def test_failed_retention_between_submissions_is_not_a_new_submission(self):
        events = self.files["events-c"]
        rows = events["intervals"]
        numbers = events["numbers"]
        self.assertEqual(numbers, list(range(550, 744)))
        indices = [i for i, row in enumerate(rows) if row[2] == "submit"]
        left, right = (indices[numbers.index(i)] for i in (686, 687))
        window = rows[left:right + 1]
        self.assertEqual([kind for _, _, kind in window],
                         ["submit", "cache", "decode", "failed", "cache", "decode", "submit"])
        self.assertTrue(all(a[0] < b[0] for a, b in zip(window, window[1:])))
        self.assertEqual(window[-1][0] - window[0][0], 1_051_067_130)
        epoch = datetime(1970, 1, 1, tzinfo=timezone.utc)
        utc = [(epoch + timedelta(microseconds=wall)).isoformat() for _, wall, _ in window]
        self.assertEqual(self.files["paired-c"]["failed"], [utc[3]])
        summary, = self.files["checked"]["c"]["over"]["submit"]
        self.assertEqual(summary[:2], [utc[0], utc[-1]])
        self.assertIn("failed", summary[3])
        # A class counter changed while the previous submission number persisted.
        observed = {tuple(row[:3]) for row in events["series"] if row[0] in (686, 687)}
        self.assertEqual(observed, {(686, 1, 0), (686, 2, 1), (687, 2, 1)})
