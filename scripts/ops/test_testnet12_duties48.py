"""Legacy observations, including the distinction between gaps and future evaluations."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

import testnet12_duties48 as duties


class ScheduleTest(unittest.TestCase):
    def test_first_evaluation_at_or_past_target(self):
        self.assertEqual(duties.classify(31612, [30675, 31611]), "unreached")
        self.assertEqual(duties.classify(31612, [31611, 31612, 31614]), "observed")
        self.assertEqual(duties.classify(31612, [31611, 31613, 31612]), "missed")


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires duties48 and parent46")
class LegacyObservations(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = duties.load(Path(os.environ["T12_EPOCH_ROOT"]))

    def test_holds_and_presence_are_not_certification_or_retention_policy(self):
        result = duties.inspect(self.data)
        self.assertEqual((result["legacyAwaiting"], result["finalExcluded"]), (15, 6))
        self.assertEqual(len(result["seat5OnlyInFourDirectories"]), 6)
        self.assertEqual((result["keyFingerprints"], result["bondScripts"]), (3, 1))
        self.assertEqual((result["deadlines"], result["points"], result["unreached"], result["missed"]), (13, 26, 26, 0))
        for key in ("liveRecovery", "independentOperators", "deletionEligibility", "networkWideAvailability"):
            self.assertIsNone(result[key])

    def test_inconsistent_inputs(self):
        def corrupt_copy(data):
            data["material.json"]["d"]["kept"][0]["sha256"] = "0" * 64

        def duplicate_role(data):
            roles = data["report.json"]["claims"][6]["roles"]
            roles[2] = roles[1]

        def missing_evaluation(data):
            data["schedule.json"]["32386"].pop()

        def different_phase(data):
            data["rechecked.gz"][6][0]["licensedState"] = "receipt_licensed"

        def mixed_point(data):
            data["rechecked.json"]["d"]["rows"][6][2] += 1

        def changed_deadline(data):
            data["report.json"]["claims"][6]["clock"]["reserveHardDeadlineDaa"] += 1

        for edit in (corrupt_copy, duplicate_role, missing_evaluation, different_phase, mixed_point, changed_deadline):
            with self.subTest(edit=edit.__name__):
                data = deepcopy(self.data)
                edit(data)
                with self.assertRaises(ValueError):
                    duties.inspect(data)


if __name__ == "__main__":
    unittest.main()
