"""Set T12_EPOCH_ROOT to the evidence parent. No model inference is run."""
from copy import deepcopy
from hashlib import sha256
import os
from pathlib import Path
import unittest

import testnet12_replay49 as replay


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires saved replay49 evidence")
class Replay49(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = replay.load(Path(os.environ["T12_EPOCH_ROOT"]))

    def test_saved_base_only(self):
        result = replay.inspect(self.data)
        summary = result["savedSummary"]
        self.assertEqual((summary["controls"], summary["matched"], summary["total_us"]), (5, 16, 15252100))
        self.assertEqual((result["signedHeaderRootTriples"], result["materialDigests"]), (16, 16))
        self.assertFalse(result["modelExecuted"])
        self.assertFalse(result["rootsEmittedInOut2"])
        self.assertIsNone(result["authorizationAtInference"])

    def test_prompt_or_roots_even_after_changing_job_digest(self):
        for column in (3, 4, 5, 6):
            with self.subTest(column=column):
                lines = self.data["jobs"].decode().splitlines()
                fields = lines[5].split()
                fields[column] = lines[6].split()[column]
                lines[5] = " ".join(fields)
                jobs = ("\n".join(lines) + "\n").encode()
                base = dict(self.data["base.json"], jobs_sha256=sha256(jobs).hexdigest())
                with self.assertRaisesRegex(ValueError, "prompt|header roots"):
                    replay.inspect({**self.data, "jobs": jobs, "base.json": base})

    def test_wrong_material_or_control_in_summary(self):
        base = deepcopy(self.data["base.json"])
        lines = base["out2"].splitlines()
        base["out2"] = base["out2"].replace(lines[5].split()[-2], lines[6].split()[-2])
        with self.assertRaisesRegex(ValueError, "material"):
            replay.inspect({**self.data, "base.json": base})
        summary = dict(self.data["base-summary.json"], matched=21)
        with self.assertRaisesRegex(ValueError, "summary"):
            replay.inspect({**self.data, "base-summary.json": summary})

    def test_swapped_same_daa_headers(self):
        captures = dict(self.data["captures"])
        signatures = captures["signatures.json"] = deepcopy(captures["signatures.json"])
        rows = signatures["items"]
        rows[2], rows[3] = rows[3], rows[2]
        with self.assertRaisesRegex(ValueError, "signed job"):
            replay.inspect({**self.data, "captures": captures})


if __name__ == "__main__":
    unittest.main()
