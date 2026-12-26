from hashlib import sha256
from unittest import TestCase
from unittest.mock import Mock, patch

import testnet12_tb1_rc3 as rc
import test_testnet12_tb1_native_preview as fixtures
from testnet12_registrant_observation import digest


class RC3(TestCase):
    def test_pins(self):
        for args in ((b"bad", b"", b""), (b"", b"bad", b""), (b"", b"", b"bad")):
            with self.assertRaisesRegex(ValueError, "different T12"):
                rc.pins(*args)

    def test_boundary(self):
        stage = dict(adoption_anchor=dict(block="a", blue_score=10, daa_score=8, palw_state="p"), activation_daa=9)
        rows = [["a", 10, 8], ["b", 11, 9]]
        blocks = dict(b=dict(selectedParentHash="a", header=dict(palwStateRoot="p")))
        self.assertEqual(rc.crossing_index(rows, blocks, stage), 1)
        for bad in (rows[:1], rows*2, [["a", 9, 8], rows[1]], [rows[0], ["b", 12, 10]]):
            with self.assertRaises(ValueError):
                rc.crossing_index(bad, blocks, stage)
        for change in (dict(selectedParentHash="x"), dict(header=dict(palwStateRoot="q"))):
            with self.assertRaises(ValueError):
                rc.crossing_index(rows, dict(b=blocks["b"] | change), stage)

    def fleet(self, *, duplicate=False, moved=False, busy=False, restart=False):
        identity = dict(genesis="g", params="p", schedule="s")
        expected = [dict(identity, peer=str(i), importEpoch=2) for i in range(4)]
        peers = [Mock() for _ in expected]
        for rpc, who in zip(peers, expected):
            rpc.who = who
            reply = fixtures.Native().rpc().call("getBlockTemplate")
            if busy:
                reply["block"]["transactions"].append(dict(subnetworkId="4b"+"00"*19))
            rpc.call.return_value = reply
        row = dict(point=dict(fixtures.POINT, **identity), candidate=fixtures.CANDIDATE)
        parents = [fixtures.TIP] if moved else fixtures.CANDIDATE["parents"]
        if duplicate:
            expected[1] = expected[0]
        if restart:
            peers[0].who = dict(expected[0], importEpoch=3)
        with (patch.object(rc, "pins", return_value=(identity, {})),
              patch.object(rc, "crossing", return_value=dict(blue=1, daa=1)),
              patch.object(rc.preview, "inputs", return_value=(b"", [])),
              patch.object(rc.preview, "_pin", side_effect=lambda r, i: (r.who, fixtures.POINT, parents)),
              patch.object(rc.preview, "_sample", side_effect=lambda r, x, i: (r.who, row))):
            return rc.collect(peers, expected, b"", b"", b"")

    def test_read_only(self):
        report = self.fleet()
        self.assertEqual(report["matchingPeers"], 4)
        self.assertFalse(report["signingAuthorized"] or report["submitted"] or report["adopted"])

    def test_reject_drift(self):
        for key, message in zip(("duplicate", "moved", "busy", "restart"),
                                ("four RC3", "tip moved", "competing lifecycle", "different RC3 peer")):
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, message):
                self.fleet(**{key: True})

    def test_compare_native(self):
        file = Mock()
        file.read_bytes.return_value = b"profile"
        ref = dict(distinctInputs=1, answersSha256=digest([[1, 2]]))
        with patch("subprocess.check_output") as run:
            with self.assertRaisesRegex(ValueError, "parameters"):
                rc.compare_clock("bin", file, [(2, 1)], ref)
            run.assert_not_called()
            with patch.object(rc, "PROFILE", sha256(b"profile").hexdigest()):
                run.return_value = b"[1,2]\n"
                rc.compare_clock("bin", file, [(2, 1)], ref)
                for bad in (b"", b"[1,3]", b"[1,2]\n[1,2]"):
                    run.return_value = bad
                    with self.assertRaisesRegex(ValueError, "disagreement"):
                        rc.compare_clock("bin", file, [(2, 1)], ref)

    def test_all_phases_include_flat_daa(self):
        rounds = rc.preview.inputs()[3]["dense"]["rounds"]
        rows = [[None, 0, 0], [None, 1, 0], [None, 2, 1]]
        result = rc.sensitivity(rows, dict(dense=rounds), 16)
        self.assertEqual(result["phases"], 2)
        self.assertEqual(result["scenarios"]["dense"]["insideBoth"], 0)
        self.assertEqual(result["scenarios"]["dense"]["observedRanges"]["EXEC"], [381, 395])
        for invalid in (rows[:2], rows[::-1]):
            with self.assertRaises(ValueError):
                rc.sensitivity(invalid, dict(dense=rounds), 16)

    def test_reject_unpinned_baseline(self):
        with self.assertRaisesRegex(ValueError, "asset baseline"):
            rc.check_assets({}, {})
