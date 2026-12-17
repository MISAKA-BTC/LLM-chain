import copy
from hashlib import sha256
import os
from pathlib import Path
import unittest

from testnet12_fee_follow import inspect, reconcile


def fixture():
    def point(i):
        return f"{i:0128x}:0"

    old, index = [], []
    follow = dict(tip=["follow", 30626], step=["follow", 30626, "root", 0, 0, True],
                  common=[point(i) for i in range(25)], rows={})
    verified = dict(first="follow", root="root", last="stable", stable=["stable", 30630], advance=8, unspent=3, missing=30)
    fleet = {"a": dict(n=25, locked=[])}
    for j, (host, node, prior, added) in enumerate([("b", "seat5", 315, 8), ("c", "node0", 232, 9), ("d", "seat7", 209, 9)], 1):
        n = prior + added
        path = [point(1000 * j + i) for i in range(n + 1)]
        unseen = [point(100 + j)] + ([point(200)] if host == "d" else [])
        events = [[src, dst, f"{j:0128x}", 30571 if i < prior else 30623, 500 - i, 499 - i, 1]
                  for i, (src, dst) in enumerate(zip(path, path[1:]))]
        follow["rows"][host] = dict(n=n, events=events, extra=copy.deepcopy(events[prior:]), amount=500 - n,
                                    fee=n, delta=added, unknown=unseen, last=path[-1])
        old.extend(f"spent {src} {dst}" for src, dst, *_ in events[:prior])
        old.append(f"live {path[prior]} {prior}")
        old.extend(f"unknown {p}" for p in unseen)
        fleet[host] = dict(node="misaka-t12-" + node, n=25 + len(path) + len(unseen), locked=path[prior:] + unseen)
        for p in fleet[host]["locked"]:
            index.append(dict(outpoint=p, present=p == path[-1], amount=500 - n if p == path[-1] else 0,
                              isCoinbase=False, blockDaaScore=30623 if p == path[-1] else 0))
    for report in fleet.values():
        report.update(tip=["fleet", 30629], end=["fleet", 30629],
                      index=dict(available=True, sink="fleet", virtualDaa=30629, outpoints=copy.deepcopy(index)))
    return "\n".join(old), follow, fleet, verified


class FeeFollow(unittest.TestCase):
    def test_equal_daa_and_reordered_index_preserve_distinct_outpoints(self):
        old, follow, fleet, verified = fixture()
        fleet["c"]["index"]["outpoints"].reverse()
        raw, report = reconcile(old, follow, fleet, verified)
        self.assertEqual((report["added"], report["spent"], report["retained"]), (26, 782, 814))
        self.assertEqual((report["addedFeesSompi"], report["indexedPointsPerNode"]), (26, 33))
        self.assertFalse(report["liveReorgVerified"] or report["unknownOriginsResolved"] or report["commonUtxosIndependentlyChecked"])
        chains = [line.split() for line in raw.decode().splitlines() if line.startswith("chain ")]
        for chain, row in zip(chains, follow["rows"].values(), strict=True):
            self.assertEqual(chain[2 + int(chain[1]):], [r[0] for r in row["extra"]] + [row["last"]])

    def test_old_endpoint_or_suffix_cannot_be_substituted(self):
        old, follow, fleet, verified = fixture()
        with self.assertRaisesRegex(ValueError, "previous"):
            reconcile(old.replace(" 315", " 314"), follow, fleet, verified)
        row = follow["rows"]["b"]
        row["extra"][0][0] = row["last"]
        with self.assertRaisesRegex(ValueError, "history suffix"):
            reconcile(old, follow, fleet, verified)
        row["events"][315][0] = row["last"]
        with self.assertRaisesRegex(ValueError, "disconnected"):
            reconcile(old, follow, fleet, verified)

    def test_fee_and_collateral_are_not_inferred_from_the_counts(self):
        old, follow, fleet, verified = fixture()
        row = follow["rows"]["d"]
        row["events"][1][6] += 1
        with self.assertRaisesRegex(ValueError, "fee conservation"):
            reconcile(old, follow, fleet, verified)
        row["events"][1][6] -= 1
        follow["common"][0] = row["unknown"][0]
        with self.assertRaisesRegex(ValueError, "overlap"):
            reconcile(old, follow, fleet, verified)

    def test_missing_duplicate_unavailable_and_moving_index_refuse_projection(self):
        for fault in ("missing", "duplicate", "unavailable", "moved", "wrong_tail", "root"):
            with self.subTest(fault=fault):
                old, follow, fleet, verified = fixture()
                index = fleet["d"]["index"]
                points = index["outpoints"]
                if fault == "missing":
                    points.pop()
                elif fault == "duplicate":
                    points.append(points[0])
                elif fault == "unavailable":
                    index["available"] = False
                elif fault == "moved":
                    fleet["d"]["end"][0] = "other"
                elif fault == "wrong_tail":
                    for node in fleet.values():
                        next(p for p in node["index"]["outpoints"] if p["present"])["amount"] += 1
                else:
                    verified["root"] = "other"
                with self.assertRaises(ValueError):
                    reconcile(old, follow, fleet, verified)


@unittest.skipUnless(os.getenv("T12_AGE_ROOT"), "requires the T12 fee history and successor observations")
class PublicFeeHistory(unittest.TestCase):
    def test_rebuild_follow_fixture_without_writing_the_inputs(self):
        fixture, summary = inspect(Path(os.environ["T12_AGE_ROOT"]))
        self.assertEqual(sha256(fixture).hexdigest(), "ef35977bd6a57a19057e0d1f52fef175700006203ef420b2784175f41d4dd465")
        self.assertEqual((summary["added"], summary["addedFeesSompi"]), (26, 19627556))
        self.assertFalse(summary["liveReorgVerified"])
