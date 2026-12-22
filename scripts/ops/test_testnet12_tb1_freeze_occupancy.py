"""Offline paired-capture tests. All blocks and pins are synthetic."""
from hashlib import sha256
import json
import unittest

import testnet12_tb1_freeze_occupancy as occupancy


def block(n):
    return f"{n:0128x}"


def capture():
    # Include a Blue jump and repeated DAA without skipping a selected parent.
    rows = [[block(i), i + (i >= 8), i // 2, 1000 + i, block(i - 1), 1, "LEGACY_HEARTBEAT"]
            for i in range(2, 4202)]
    rows[4][5] = 3
    rows[5][6] = "REAL"
    rows[6][5:] = [2, "REAL"]
    tip, blue, daa, _, parent, _, _ = rows[-1]
    point = dict(block=tip, parent=parent, daa=daa, blue=blue, virtualDaa=daa, nowDaa=daa + 1,
                 palwCommitment=block(8000), utxoCommitment=block(9000))
    peers = [dict(occupancy.RC3, peer=name, importEpoch=0) for name in ("a", "b")]
    return dict(at=1000.5, source=occupancy.SOURCE, trace=rows,
                pins=[[who.copy(), point.copy()] for who in peers],
                after=[[who.copy(), dict(point, block=block(5000), parent=tip, blue=blue + 1)] for who in peers])


def raw(data):
    return json.dumps(data).encode()


class FreezeOccupancyTests(unittest.TestCase):
    def test_counts_and_kind_never_grant_or_prove_a_conflict(self):
        data = capture()
        encoded = raw(data)
        report = occupancy.analyze(encoded)
        self.assertEqual(report["traceSha256"], sha256(encoded).hexdigest())
        self.assertEqual((report["rows"], report["coinbaseOnly"], report["unknown"]), (4200, 4198, 2))
        self.assertEqual(report["nonHeartbeatCoinbaseOnlyBlue"], [data["trace"][5][1]])
        self.assertEqual(sum(r["rows"] for r in report["byKindAndCount"]), report["rows"])
        self.assertEqual(report["provenLifecycleConflicts"], 0)
        for field in ("closeAssessed", "shortFreezeAdmissionAssessed", "signed", "accepted"):
            self.assertIs(report[field], False)

    def test_only_transaction_count_establishes_coinbase_only(self):
        row = capture()["trace"][0]
        for kind in ("LEGACY_HEARTBEAT", "REAL", "EXEC", "FALLBACK", "LEGACY_FLOOR", ""):
            self.assertEqual(occupancy.classify(row[:5] + [1, kind]), "coinbaseOnly")
            self.assertEqual(occupancy.classify(row[:5] + [2, kind]), "unknown")

    def test_malformed_row_is_never_counted_as_unknown(self):
        row = capture()["trace"][0]
        for i, bad in ((0, row[4]), (0, "a" * 64), (1, True), (2, -1), (3, 2**64),
                       (4, block(0)), (5, 0), (5, True), (5, 1.0), (6, None), (6, "PALW")):
            with self.subTest(i=i, bad=bad), self.assertRaises(ValueError):
                occupancy.classify(row[:i] + [bad] + row[i + 1:])
        with self.assertRaises(ValueError):
            occupancy.classify(row[:-1])

    def test_invalid_history_or_tip(self):
        for i, field, bad in ((0, 4, block(9)), (9, 0, block(5)), (1, 4, block(8)),
                              (5, 1, 6), (5, 2, 5), (-1, 0, block(9987)), (-1, 5, 0)):
            with self.subTest(i=i, field=field), self.assertRaises(ValueError):
                data = capture()
                data["trace"][i][field] = bad
                occupancy.analyze(raw(data))

    def test_changed_observers_and_disagreement(self):
        for key, part, field, value in (("pins", 0, "peer", "b"), ("pins", 0, "params", "other"),
                                        ("after", 0, "peer", "c"), ("after", 0, "importEpoch", 1),
                                        ("after", 1, "blue", 4400), ("pins", 1, "parent", block(20))):
            with self.subTest(key=key, field=field), self.assertRaises(ValueError):
                data = capture()
                data[key][0][part][field] = value
                occupancy.analyze(raw(data))

    def test_reject_ambiguous_or_incomplete_capture(self):
        data = capture()
        with self.assertRaises(ValueError):
            occupancy.analyze(b'{"at":1000.5,' + raw(data)[1:])
        with self.assertRaises(ValueError):
            occupancy.analyze(raw(dict(data, source="synthetic")))
        data["trace"].pop(0)
        with self.assertRaises(ValueError):
            occupancy.analyze(raw(data))


if __name__ == "__main__":
    unittest.main()
