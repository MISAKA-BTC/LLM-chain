"""Static 4-peer census replay and counterexamples. No live RPC calls."""
from copy import deepcopy
import json
import os
from pathlib import Path
import subprocess
import unittest

import testnet12_census52 as census


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires census52 and duties48")
class Census(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = census.load(Path(os.environ["T12_EPOCH_ROOT"]))

    def test_observed_counts_and_original_boundaries(self):
        result = census.inspect(self.data)
        self.assertEqual((result["claims"], result["peers"], result["rereadClaims"]), (83, 4, 20))
        self.assertEqual((result["historicalSeats"], result["recordedSeats"], result["differentSeatCounts"]), (115, 78, 37))
        self.assertEqual((result["voided"], result["receipt_licensed"], result["final"]), (62, 15, 6))
        self.assertEqual(result["validPanelReceipts"], 15)
        self.assertEqual((result["reserveChecks"], result["boundaryStatus"]), (153, {"unreached": 52}))
        self.assertIsNone(result["auditorReceipts"])
        self.assertIsNone(result["actualSettlement"])
        self.assertEqual(result["currentProfilePasses"], 0)

    def test_heartbeat_daa_is_not_virtual_daa(self):
        data = deepcopy(self.data)
        for peer in census.PEERS:
            first, batch, last = data[peer]["groups"][-1]
            self.assertEqual(first[2], 30685)
            doc = batch[0][1][census.METHODS[0]][1]["parsed"]
            self.assertEqual(doc["tipDaa"], 30684)
            doc["tipDaa"] = first[2]
        with self.assertRaisesRegex(ValueError, "evaluation cut"):
            census.inspect(data)

    def test_crossing_read_and_single_peer_change_cannot_pass(self):
        data = deepcopy(self.data)
        data["again"]["a"]["groups"][1] = data["a"]["groups"][7]
        with self.assertRaisesRegex(ValueError, "mixed cut"):
            census.inspect(data)
        data = deepcopy(self.data)
        data["a"]["groups"][0][1][0][1]["getPalwCourtState"][1]["parsed"]["claimHeld"] = False
        with self.assertRaisesRegex(ValueError, "peer views"):
            census.inspect(data)

    def test_all_peers_agreeing_on_wrong_status_does_not_certify_a_claim(self):
        data = deepcopy(self.data)
        for peer in census.PEERS:
            for _, rows, _ in data[peer]["groups"] + data["again"][peer]["groups"]:
                for _, row in rows:
                    claim = row["getPalwClaimDetail"][1]["parsed"]["claim"]
                    if claim["phase"] == "final":
                        claim["securityCertification"] = "certified"
        with self.assertRaisesRegex(ValueError, "certification"):
            census.inspect(data)

    def test_court_and_detail_must_agree_even_if_all_peers_report_the_same_views(self):
        for field in ("openCourts", "accusationPending"):
            data = deepcopy(self.data)
            for peer in census.PEERS:
                doc = data[peer]["groups"][0][1][0][1]["getPalwClaimDetail"][1]["parsed"]
                if field == "openCourts":
                    doc["claim"][field] = 1
                else:
                    doc[field] = True
            with self.assertRaisesRegex(ValueError, "Court"):
                census.inspect(data)

    def test_deadline_gap_and_changed_parent_commitment(self):
        data = deepcopy(self.data)
        data["schedule"].pop("30848")
        with self.assertRaisesRegex(ValueError, "reservation boundary"):
            census.inspect(data)
        data = deepcopy(self.data)
        data["middle"]["statePreimage"][census.ROOT_OFFSETS["claims"]] ^= 1
        with self.assertRaisesRegex(ValueError, "heartbeat"):
            census.inspect(data)

    def test_explorer_renders_every_verified_claim_without_a_lifecycle_read(self):
        census.inspect(self.data)
        test = Path(__file__).resolve().parents[2] / "contrib/misakascan-t12/tests/native-settlement.cjs"
        result = subprocess.run(["node", str(test), "--census52"], timeout=30, capture_output=True, text=True,
                                input=json.dumps(list(census.observations(self.data))))
        self.assertEqual(result.returncode, 0, result.stderr[:600])
        self.assertIn("83 historical claims rendered", result.stdout)
