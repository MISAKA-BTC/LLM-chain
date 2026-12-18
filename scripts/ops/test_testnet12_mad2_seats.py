import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import testnet12_mad2_seats as seats


class SeatTest(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.keys = [bytes([i])*2592 for i in seats.BONDS]
        reviewed = json.loads(seats.OWNERS.read_bytes())
        for row in reviewed["candidates"]:
            slot = seats.BONDS.index(row["bondIndex"])
            row["ownerKeySha256"] = seats.fingerprint(self.keys[slot])
        p = Path(tmp.name)/"owners.json"
        p.write_text(json.dumps(reviewed))
        self.enterContext(patch.object(seats, "OWNERS", p))
        self.views = dict(zip(seats.HOSTS, seats.expected(31000, self.keys)))

    def compare(self):
        return seats.compare(31000, self.keys, self.views)

    def test_separate_owner_for_last_slot(self):
        self.assertEqual(set(self.views["seat7"]["owners"]), {"6", "7"})
        self.assertFalse(self.views["Host95"]["owners"])
        result = self.compare()
        self.assertEqual(result["distinctPublicKeys"], 16)
        for key in ("consentVerified", "votesVerified", "enrollmentVerified"):
            self.assertIs(result[key], False)

    def test_no_implicit_vote_or_extra_data(self):
        self.views["IBM"]["decision"] = "yes"
        self.assertRaises(ValueError, self.compare)

    def test_missing_host(self):
        self.views.pop("Host95")
        self.assertRaises(ValueError, self.compare)

    def test_owner_follows_bond_not_service_host(self):
        self.views["Host95"]["owners"]["6"] = self.views["seat7"]["owners"].pop("6")
        self.assertRaises(ValueError, self.compare)

    def test_chain_owner_mismatch(self):
        self.keys.reverse()
        self.assertRaises(ValueError, self.compare)

    def test_host_order(self):
        self.views["seat7"], self.views["seat5"] = self.views["seat5"], self.views["seat7"]
        self.assertRaises(ValueError, self.compare)

    def test_mixed_key_purposes(self):
        self.views["seat7"]["stop"] = self.views["seat7"]["resume"]
        self.assertRaises(ValueError, self.compare)

    def test_boolean_slot(self):
        self.views["IBM"]["slot"] = False
        self.assertRaises(ValueError, self.compare)
