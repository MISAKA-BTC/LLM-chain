"""Scratch-only transfer exercises. Never contact a service or start a binary."""
from hashlib import sha256
from io import BytesIO
import os
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch

import testnet12_mad2_artifacts as a
import testnet12_mad2_balances as balances
import testnet12_mad2_delivery as d


class Artifacts(TestCase):
    def setUp(self):
        self.base = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.dest = self.base / "candidate"
        self.enterContext(patch.object(a.unit, "ROOT", self.dest))
        self.enterContext(patch.object(a, "BUILD", self.base))
        self.enterContext(patch.object(a.shutil, "disk_usage", return_value=SimpleNamespace(free=80 << 30)))
        self.blobs = {n: n.encode()+a.unit.SOURCE.encode() for n in a.NAMES}
        self.data = b"".join(self.blobs.values())
        self.pins = {k: sha256(v).hexdigest() for k, v in self.blobs.items()}
        self.sizes = {k: len(v) for k, v in self.blobs.items()}
        self.service = d.t.UNITS["seat5"]

    def receive(self, data=None):
        a.receive(self.pins, self.sizes, BytesIO(self.data if data is None else data), self.service)

    def test_complete_set_idempotent_inspection_no_overwrite(self):
        with patch.object(a, "abi"), patch.object(a, "publish", side_effect=os.rename):
            self.receive()
            self.assertEqual(a.inspect(self.dest, self.pins, a.unit.SOURCE), self.sizes)
            self.assertRaisesRegex(ValueError, "existing", self.receive)
            self.assertRaisesRegex(ValueError, "embedded", a.inspect, self.dest, self.pins, a.launch.CANDIDATE)
            path = self.dest / "kaspad"
            path.chmod(0o777)
            self.assertRaisesRegex(ValueError, "unsafe", a.inspect, self.dest, self.pins, a.unit.SOURCE)
            path.unlink()
            path.symlink_to(self.dest / "misaka")
            self.assertRaisesRegex(ValueError, "unsafe", a.inspect, self.dest, self.pins, a.unit.SOURCE)

    def test_existing_path_including_dangling_symlink(self):
        self.dest.symlink_to(self.base / "absent")
        self.assertRaisesRegex(ValueError, "existing", self.receive)
        self.assertTrue(self.dest.is_symlink())

    def test_short_trailing_or_corrupt(self):
        with patch.object(a, "abi"):
            for data, error in [(self.data[:-1], "short"), (self.data+b"x", "trailing"),
                                (b"x"+self.data[1:], "digest")]:
                self.assertRaisesRegex(ValueError, error, self.receive, data)
                self.assertEqual(list(self.base.iterdir()), [])

    def test_incompatible_binary_never_published(self):
        with patch.object(a.os, "uname", return_value=SimpleNamespace(machine="x86_64")):
            self.assertRaisesRegex(ValueError, "ELF", self.receive)
        self.assertFalse(self.dest.exists())

    def test_disk_and_length(self):
        with patch.object(a.shutil, "disk_usage", return_value=SimpleNamespace(free=64 << 30)):
            self.assertRaisesRegex(ValueError, "space", self.receive)
        for size in [False, -1, 0, 1 << 32]:
            self.sizes["kaspad"] = size
            self.assertRaisesRegex(ValueError, "size", self.receive)
        self.assertEqual(list(self.base.iterdir()), [])

    def _inventory(self):
        root = Path(a.__file__).resolve().parents[2]/"docs/evidence/palw/testnet12-fence-30835-rc1"
        fixed = json.loads((root/"linux-inputs-365.json").read_bytes())
        report = json.loads((root/"linux-regression-335.json").read_bytes())
        self.assertEqual(fixed["source"], a.unit.SOURCE)
        self.assertEqual(fixed["source"], report["releaseProbeSource"])
        self.assertEqual(fixed["distinctCases"], report["count"])
        self.assertEqual(report["count"], 327)
        for group, row in report["reports"].items():
            self.assertEqual(fixed["fixed"][group+"322.log"], row.get("logSha256", row.get("sha256")))
        self.assertEqual(fixed["fixed"]["release.probe.log"], report["releaseProbeSha256"])
        self.assertEqual(fixed["sha256"], a.FIXED_SHA256)
        return fixed["fixed"]

    def _receipt(self, fixed, sums):
        hashes = {"output/SHA256SUMS": sha256(sums).hexdigest(), **fixed}
        for name in ("release322.log", "release322.metrics"):
            hashes[name] = sha256((self.base/name).read_bytes()).hexdigest()
        return "".join(f"{v}  {k}\n" for k,v in hashes.items()).encode()

    def _finished(self):
        (self.base/"result322").write_bytes(b"success\n")
        (self.base/"release322.log").write_bytes(b"    Finished `release` profile [optimized] target(s) in 345m 29s\n")
        metrics = self.base/"release322.metrics"
        stats = {"memory.events": "oom 0\noom_kill 0\noom_group_kill 0"}
        metrics.write_text("".join(json.dumps(dict(at=a.RELEASE_START_NS+i, stats=stats))+"\n" for i in range(3)))
        return metrics

    def test_pinned_inventory_rejects_omissions_swaps_and_extras(self):
        fixed = self._inventory()
        self._finished()
        sums = "".join(f"{self.pins[k]}  {k}\n" for k in a.NAMES).encode()
        raw = self._receipt(fixed, sums)
        lines = raw.splitlines(keepends=True)
        self.assertEqual(len(a.build_receipt(raw, self.pins)), 23)
        for bad in [lines[:1], lines[:-1], lines+[lines[0]], lines[:-1]+[lines[0]],
                    lines[:2]+lines[1:2]+lines[3:]]:
            with self.assertRaises(ValueError):
                a.build_receipt(b"".join(bad), self.pins)
        for name in fixed:
            with self.assertRaisesRegex(ValueError, "regression"):
                a.build_receipt(self._receipt(fixed | {name: "f"*64}, sums), self.pins)
        with self.assertRaisesRegex(ValueError, "checksum"):
            a.build_receipt(self._receipt(fixed, sums[::-1]), self.pins)

    def test_unfinished_wrong_invocation_and_memory_events(self):
        metrics = self._finished()
        raw = metrics.read_bytes()
        a.finished()
        for bad in (b"", raw.splitlines()[0], raw+raw, raw.replace(str(a.RELEASE_START_NS).encode(), b"1"),
                    raw.replace(b"oom_kill 0", b"oom_kill 1", 1)):
            metrics.write_bytes(bad)
            with self.assertRaises(ValueError):
                a.finished()
        metrics.write_bytes(raw)
        (self.base/"result322").write_bytes(b"exit-code\n")
        self.assertRaisesRegex(ValueError, "restoration", a.finished)
        (self.base/"result322").write_bytes(b"success\n")
        (self.base/"release322.log").write_bytes(b"    Compiling kaspad\n")
        self.assertRaisesRegex(ValueError, "completion", a.finished)

    def test_builder_receipt_covers_checksums_and_logs(self):
        folder = self.base / "output"
        folder.mkdir(mode=0o700)
        for k, v in self.blobs.items():
            (folder / k).write_bytes(v)
            (folder / k).chmod(0o700)
        sums = folder / "SHA256SUMS"
        sums.write_text("".join(f"{self.pins[k]}  {k}\n" for k in a.NAMES))
        receipt = self.base / "candidate.sha256"
        self._finished()
        fixed = {}
        for name in self._inventory():
            (self.base/name).write_bytes(name.encode())
            fixed[name] = sha256(name.encode()).hexdigest()
        receipt.write_bytes(self._receipt(fixed, sums.read_bytes()))
        pin = sha256(receipt.read_bytes()).hexdigest()
        digest = sha256("".join(f"{fixed[k]}  {k}\n" for k in sorted(fixed)).encode()).hexdigest()
        with patch.object(a, "abi"), patch.object(a, "FIXED_SHA256", digest):
            self.assertEqual(a.manifest(self.pins, pin), self.sizes)
            self.assertRaisesRegex(ValueError, "digest", a.manifest, self.pins, "0"*64)
            for name in ("combined-consensus322.log", "release322.log", "output/SHA256SUMS"):
                path = self.base/name
                old = path.read_bytes()
                path.write_bytes(b"")
                self.assertRaisesRegex(ValueError, "digest", a.manifest, self.pins, pin)
                path.write_bytes(old)

    def controller(self):
        with patch.object(d.t, "sources", return_value={}):
            delivery = d.Delivery("1"*40, {h: ["ssh", h] for h in d.t.HOSTS})
        self.ordinary = {u: dict(unit=u, signingAllowed=False, reader=dict(
            peerSha256=sha256(u.encode()).hexdigest(), importEpoch=0), result=dict(
            tracked=dict(balancesSha256=balances.BALANCES, parentsSha256="f"*64),
            unit=u, daa=123, signingAuthorized=False, activationAllowed=False, successorCompared=False))
                         for u in d.t.UNITS.values()}
        return delivery

    def test_partial_fleet_resume_requires_identical_checks(self):
        delivery = self.controller()
        def call(host, action, pins, **kw):
            if action == "export":
                return self.data
            if action == "receive":
                self.assertNotEqual(host, "IBM")
                self.assertEqual(kw["payload"], self.data)
            return dict(sizes=self.sizes)
        with patch.object(delivery, "_call", side_effect=call) as send:
            out = delivery.deliver(self.pins, "a"*64, self.ordinary, existing=["IBM"])
            self.assertEqual(set(out), set(d.t.HOSTS))
            self.assertEqual([c.args[1] for c in send.call_args_list],
                             ["manifest", "verify", "export"]+["receive"]*3+["verify"]*4)

    def test_corrupt_export_stops_before_any_recipient(self):
        delivery = self.controller()
        with patch.object(delivery, "_call", side_effect=[dict(sizes=self.sizes), b"x"+self.data[1:]]) as send:
            self.assertRaisesRegex(ValueError, "digest", delivery.deliver, self.pins, "a"*64, self.ordinary)
            self.assertEqual(send.call_count, 2)

    def test_stopped_node_or_mixed_ordinary_tips(self):
        delivery = self.controller()
        with patch.object(delivery, "_call") as send:
            for result in [None, dict(self.ordinary[self.service]["result"], daa=124)]:
                self.ordinary[self.service]["result"] = result
                self.assertRaises(ValueError, delivery.deliver, self.pins, "a"*64, self.ordinary)
            send.assert_not_called()
