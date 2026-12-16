"""Public observations to compare against the controlled memory-budget drill."""
from collections import Counter
from datetime import datetime
from decimal import Decimal
import hashlib
import json
import os
from pathlib import Path
import unittest


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires window58")
class Overlap(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_EPOCH_ROOT"])
        manifest = (root / "window58/sha256").read_bytes()
        if hashlib.sha256(manifest).hexdigest() != "72ae3fd1072b58aad032d90e4ed6a10eee91e3d8eb5b2891aa7311a63e3193e7":
            raise ValueError("different overlap observations")
        cls.data = {}
        for line in manifest.decode().splitlines():
            sha, name = line.split()
            raw = (root / name).read_bytes()
            if hashlib.sha256(raw).hexdigest() != sha:
                raise ValueError(name)
            cls.data[Path(name).stem] = json.loads(raw)

    def test_bracketed_samples_do_not_identify_the_intervening_owner(self):
        clock, meter = self.data["clock"], self.data["memory"]["a"]
        self.assertEqual((clock["unit"], int(clock["pid"])), (meter["unit"], meter["pid"]))
        trace = clock["trace"]
        self.assertEqual([t["event"] for t in trace[-2:]], ["Pruning deferred at", "RequestPruningPointProofFlow flow error"])
        self.assertEqual(trace[-1]["monoMicros"] - trace[-2]["monoMicros"], 10319)
        self.assertEqual(clock["gapUs"], 10319)
        closest = self.data["overlap"]["closest"]
        self.assertEqual((closest["lab"], closest["native"][0], closest["proof"][0]),
                         ("window58", trace[-2]["utc"], trace[-1]["utc"]))
        found, = [r for r in meter["delays"] if Decimal(r[0])*1000000 == trace[-2]["journalMicros"]]
        self.assertEqual(Decimal(found[1])*1000000, trace[-3]["journalMicros"])
        self.assertEqual(found[2:], ["P", 7491124906, 4922848351])
        i = closest["i"]
        a, b = meter["memory"][i-1:i+1]
        self.assertLess(Decimal(a[0])*1000000, trace[-2]["journalMicros"])
        self.assertLess(trace[-1]["journalMicros"], Decimal(b[0])*1000000)
        self.assertEqual(a[1:], b[1:])
        self.assertEqual(b[1:], closest["base"])
        limit, reserved, retained, pending, transport, native, snapshot, cache = b[1:]
        self.assertEqual(reserved, retained + pending)
        self.assertEqual(reserved, transport + native + snapshot + cache)
        # Periodic balances are not the balances at either denial.
        self.assertNotEqual(limit - reserved, closest["native"][3])

    def test_reconstruct_comparison_group_and_residual_deficit(self):
        report = self.data["overlap"]
        rows = report["all"]
        self.assertEqual(len(rows), 196)
        self.assertEqual(len({r["native"][0] for r in rows}), len(rows))
        for row in rows:
            parse = datetime.fromisoformat
            delta = parse(row["proof"][0]) - parse(row["native"][0])
            self.assertEqual(round(delta.total_seconds()*1e6), row["gapUS"])
            for name in ("native", "proof"):
                _, _, requested, available, gap = row[name]
                self.assertEqual(requested - available, gap)
        nearest = min(rows, key=lambda x: abs(x["gapUS"]))
        self.assertEqual(nearest, report["closest"])
        self.assertEqual(nearest["gapUS"], 10000)
        controls = [r for r in rows if r["base"] == nearest["base"] and r["point"] == nearest["point"]
                    and r["native"][1:3] == nearest["native"][1:3] and r["proof"][1:] == nearest["proof"][1:]
                    and abs(r["gapUS"]) <= 250000]
        self.assertEqual(controls, report["controls"])
        self.assertEqual(len(controls), 20)
        counts = Counter(r["native"][3] for r in controls)
        self.assertEqual(counts, {5223740745: 17, 5210297031: 2, 4922848351: 1})
        mode, _ = counts.most_common(1)[0]
        additional = (3072 << 20) - nearest["proof"][3] - nearest["base"][4]
        self.assertEqual(additional, 300892394)
        self.assertEqual(mode - nearest["native"][3], additional)
        self.assertEqual(nearest["native"][2] - mode, 2267384161)
        self.assertEqual(nearest["proof"][2:4], [862356552, 576853071])

    def test_predeployment_observations_have_gaps_and_cannot_cover_a_day(self):
        observations = self.data["precise-19h"]
        self.assertEqual(set(observations), set("abcd"))
        self.assertEqual(sum(peer["watch"]["gaps"] for peer in observations.values()), 9)
        # One gap can span multiple samples. Missing intervals and unsuccessful
        # recorded polls are distinct counters.
        self.assertEqual({n: p["watch"]["rows"] - p["watch"]["successful"] for n, p in observations.items()},
                         dict(a=0, b=4, c=3, d=1))
        for name, peer in observations.items():
            self.assertLess(peer["watch"]["UTCspan"], 24 * 3600)
            self.assertEqual(self.data["summary"]["hosts"][name]["watch"][:3],
                             [peer["watch"][k] for k in ("successful", "rows", "gaps")])
