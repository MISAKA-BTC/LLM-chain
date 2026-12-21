"""The selected child authenticates the parent, never its own post-state."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

import testnet12_authority_capture as subject


class Capture(TestCase):
    def setUp(self):
        d = TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.out = Path(d.name) / "capture"
        self.prior = dict(params="p", genesis="g", schedule="s")
        self.point = dict(block="child", parent="parent", daa=100, blue=401, palwCommitment="root", utxoCommitment="utxo")
        self.parent = dict(block="parent", daa=99, blue=397, palwCommitment="earlier")
        self.nodes = [dict(self.prior, peer=str(i), importEpoch=1) for i in range(4)]
        roster = [r["classId"] for r in subject.document(subject.REFERENCE.read_bytes())["classes"]]
        self.models = {k: dict(miningAuthorized=i < 3, marketExists=i < 3, stopped=False,
                               burnPaused=False, marketMigrationPending=False) for i, k in enumerate(roster)}
        self.reads = [(n, dict(point=self.point, parents=["child"], models=self.models)) for n in self.nodes]
        self.report = dict(nodes=self.nodes, checkpoint=dict(self.prior, **self.point, parentStateRoot="root", parentDaa=99))
        self.data = [b"same"] * 4

        def stream(i, child, f):
            self.assertEqual(child, "child")
            data = self.data[i]
            f.write(data)
            return dict(root="root", parent="parent", sha256=subject.sha256(data).hexdigest(), bytes=len(data))

        self.recheck = list(self.nodes)
        for name, value in dict(pins=lambda *a: (self.prior, None), _read_fleet=lambda *a: self.reads,
                                observe=lambda *a, **kw: self.report, selected=lambda *a: self.parent,
                                pinned_carriage=stream, _pin=lambda i, _: (self.recheck[i], self.point, ["child"])).items():
            p = patch.object(subject, name, value)
            p.start()
            self.addCleanup(p.stop)

    def run_capture(self):
        return subject.capture(self.out, range(4), self.nodes, b"", b"{}", b"")

    def reject(self):
        with self.assertRaises(ValueError):
            self.run_capture()
        self.assertFalse((self.out / "anchor.json").exists())

    def test_four_parents_and_authorized_models(self):
        anchor, models = self.run_capture()
        self.assertEqual(anchor, dict(block="parent", daa_score=99, blue_score=397, palw_state="root"))
        self.assertEqual(models, sorted(list(self.models)[:3]))
        self.assertEqual([p.read_bytes() for p in sorted(self.out.glob("car*.bin"))], self.data)
        self.assertFalse(json.loads((self.out / "receipt.json").read_bytes())["deploymentAuthorized"])
        with self.assertRaises(FileExistsError):
            self.run_capture()

    def test_bytes_disagree(self):
        self.data[3] = b"other"
        self.reject()

    def test_commitment_disagrees(self):
        self.report["checkpoint"]["parentStateRoot"] = "earlier"
        self.reject()

    def test_peer_changed_after_read(self):
        self.recheck[0] = dict(self.nodes[0], importEpoch=2)
        self.reject()

    def test_duplicate_peer(self):
        self.nodes[1]["peer"] = "0"
        self.reject()

    def test_paused_market(self):
        next(iter(self.models.values()))["burnPaused"] = True
        self.reject()

    def test_verify_saved_fleet_and_detect_replaced_inputs(self):
        anchor, models = self.run_capture()
        def check():
            return subject.verify_saved(self.out, self.nodes, b"", b"{}", b"")
        self.assertEqual(check(), (anchor, models))
        for name, raw in (("car3.bin", b"else"), ("models.json", json.dumps(models[:1]).encode()),
                          ("anchor.json", b"{}"), ("prior.json", b"{ }")):
            path = self.out / name
            original = path.read_bytes()
            path.write_bytes(raw)
            with self.subTest(name=name), self.assertRaises(ValueError):
                check()
            path.write_bytes(original)
        self.nodes[1]["importEpoch"] += 1
        with self.assertRaisesRegex(ValueError, "observation"):
            check()
