"""Set T12_EPOCH_ROOT to the directory containing the pinned epoch37 observations."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_epoch37 import load, reconcile, tb1, wallet


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires public epoch37 observations")
class Epoch37(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = load(Path(os.environ["T12_EPOCH_ROOT"]))

    def test_public_controls_only(self):
        result = reconcile(self.data)
        self.assertEqual(result["wallet"], dict(registeredDaa=30143, boundaryOutputs=2, directlyQueriedOutputs=1,
                         pendingDeltaSompi=1_343_768, additionalAt501=0, publicRollbackVerified=False))
        self.assertEqual(result["tb1"], dict(stable=38, changed=4, failed=2, subsequentStable=2,
                         priorRejected=4, currentSeats=24, initialCauseKnown=False,
                         fundingRechecked=False, dutySelectionVerified=False))

    def test_origin_daa_is_not_registration(self):
        data = deepcopy(self.data)
        for peer in data["age499.json"].values():
            peer["u"]["outpoints"][0]["blockDaaScore"] = 30142
        with self.assertRaisesRegex(ValueError, "registration"):
            wallet(data)

    def test_boundary_identity_and_no_second_credit(self):
        for field in ("boundary", "amounts", "counts", "sdk", "pending"):
            with self.subTest(field=field):
                data = deepcopy(self.data)
                row = data["at501-verified.json"]["matched"]["501"]
                if field == "boundary":
                    row[field][1][0] = row[field][0][0]
                elif field == "pending":
                    row[field].append(row[field][0])
                else:
                    row[field][1] += 2 if field == "counts" else 1_343_768
                with self.assertRaises(ValueError):
                    wallet(data)

    def test_reject_stale_or_mixed_seats(self):
        for field in ("old", "after", "current", "seat"):
            with self.subTest(field=field):
                data = deepcopy(self.data)
                peer = data["tb1.json"]["d"]
                if field == "old":
                    peer[field] = peer["current"]
                elif field == "after":
                    peer[field] = peer["prior"]
                elif field == "current":
                    for view in data["tb1.json"].values():
                        view[field]["point"] = view["prior"]
                else:
                    for view in data["tb1.json"].values():
                        seats = view["current"]["seats"]
                        seats[-1] = seats[0]
                with self.assertRaises(ValueError):
                    tb1(data)

    def test_failed_probe_needs_fresh_stable_observation(self):
        for label in ("c", "d"):
            for field in ("stable", "point", "err"):
                with self.subTest(label=label, field=field):
                    data = deepcopy(self.data)
                    events = data["end.json"][label]["events"]
                    i, = [n for n, row in enumerate(events) if row["kind"] == "probe_failed"]
                    if field == "err":
                        events[i]["err"] = "unrelated failure"
                    elif field == "point":
                        events[i + 1]["point"] = events[i - 1]["point"]
                    else:
                        events[i + 1]["stable"] = False
                    with self.assertRaises(ValueError):
                        tb1(data)
