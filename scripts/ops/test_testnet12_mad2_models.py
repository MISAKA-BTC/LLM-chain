"""Regression tests for four-observer RC3 model capture, without a live RPC."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

import testnet12_mad2_models as models
import testnet12_mad2_follow as follow
import testnet12_tb1_rc3 as rc3


class Observer:
    def __init__(self, i):
        self.who = dict(params="rc3", peer=str(i), importEpoch=7)
        self.reads = 0
        self.crossings = 0
        self.change = None

    def call(self, method, params):
        assert method == "getBlock" and params["includeTransactions"] is False
        return {"block": {"header": params["hash"]}}

    def admission(self, model, binding=False):
        self.reads += 1
        row = dict(selectedBlock="child", selectedDaa=32140)
        if model:
            assert binding
            row["model"] = dict(model=model, containerBinding=self.change == "different")
        if self.change == "view" and self.reads == 5:
            row["selectedDaa"] += 1
        if self.change == "generation" and self.reads == 9:
            self.who = dict(self.who, importEpoch=8)
        return row

    def crossing(self, stage):
        assert stage == "first"
        self.crossings += 1
        return dict(daa=32101, blue=130990, block=self.crossings if self.change == "boundary" else 1)

    def selected(self, block):
        if block == "child":
            return dict(block=block, parent="parent", palwCommitment="root")
        assert block == "parent"
        return dict(block=block, daa=32100 if self.change == "early" else 32139, blue=131056)

    def carriage(self, block, stream):
        assert block == "child"
        stream.write(b"state")
        return dict(parent="other" if self.change == "parent" else "parent", root="root")


class TestRegistryCapture(TestCase):
    def setUp(self):
        self.peers = [Observer(i) for i in range(4)]
        self.expected = [dict(rpc.who) for rpc in self.peers]
        self.out = Path(self.enterContext(TemporaryDirectory())) / "snapshot"
        self.enterContext(patch.object(rc3, "pins", return_value=({"params": "rc3"}, "first")))
        self.enterContext(patch.object(follow, "crossing", Observer.crossing))
        self.enterContext(patch.multiple(models, identity=lambda rpc: rpc.who, admission_read=Observer.admission,
                                         selected=Observer.selected, pinned_carriage=Observer.carriage))

    def capture(self):
        models.capture_rc3(self.peers, self.out, self.expected, None, None, None)

    def reject(self, change, reason):
        self.peers[3].change = change
        with self.assertRaisesRegex(ValueError, reason):
            self.capture()
        self.assertFalse((self.out / "data.json").exists())

    def test_complete(self):
        self.capture()
        data = json.loads((self.out / "data.json").read_bytes())
        self.assertEqual(data["identities"], self.expected)
        self.assertEqual(len({r["model"] for r in data["models"]}), 7)
        self.assertEqual(len(list(self.out.glob("car*.bin"))), 4)
        self.assertEqual([(p.reads, p.crossings) for p in self.peers], [(9, 2)] * 4)
        with self.assertRaises(FileExistsError):
            self.capture()

    def test_duplicate_expected(self):
        self.expected[3] = self.expected[0]
        self.reject(None, "four RC3")

    def test_wrong_service(self):
        self.expected[0]["importEpoch"] += 1
        self.reject(None, "changed RC3 service")

    def test_moved_generation(self):
        self.reject("generation", "changed identity")

    def test_moved_crossing(self):
        self.reject("boundary", "changed RC3 crossing")

    def test_early_parent(self):
        self.reject("early", "pre-crossing parent")

    def test_carriage_mismatch(self):
        self.reject("parent", "carriage")

    def test_moved_view(self):
        self.reject("view", "moved model view")

    def test_different_binding(self):
        self.reject("different", "inconsistent observers")


class TestPaidMaterialReview(TestCase):
    def test_missing_sections_cannot_fall_back_to_the_legacy_audit(self):
        out = Path(self.enterContext(TemporaryDirectory()))
        for index in range(4):
            (out / f"car{index}.bin").touch()
        declarations = out / "declarations"
        legacy = {"peers": 4}
        with patch.object(models.subprocess, "check_output", return_value=json.dumps(legacy)) as run:
            self.assertEqual(models.verify("audit", "profile", out), legacy)
            self.assertEqual(run.call_args.args[0][:3], ["audit", "profile", out / "data.json"])
            for entries, old, tir in [(0, 3, 3), (7, 2, 3), (7, 3, 2), (7, 3, 3)]:
                result = dict(legacy, paidReviews=[{}]*entries, materials=dict(legacy=[{}]*old, tir=[{}]*tir))
                run.return_value = json.dumps(result)
                with self.assertRaisesRegex(ValueError, "incomplete paid materials review"):
                    models.verify("audit", "profile", out, declarations=declarations)
                self.assertEqual(run.call_args.args[0][:5], ["audit", "--paid-materials", declarations, "profile", out / "data.json"])


    def test_materials_preserve_integer_counts_and_registration_history(self):
        path = models.REFERENCE.parents[1] / "testnet12-fence-30835-rc1/paid-model-review-560.json"
        result = json.loads(path.read_bytes())["result"]
        materials = result["materials"]
        reviews = result["paidReviews"]
        at = result["child"]["daa"]
        genesis = next(row for row in reviews if row["registeredDaa"] == 0)
        legacy = next(row for row in materials["legacy"] if row["registeredDaa"] == 0)
        bound = next(row for row in reviews if row["containerBoundDaa"] is not None)
        for row, key, value in [
            (result, "peers", 4.0), (materials, "wrongClassDeclarationsRejected", 6.0),
            (result["child"], "daa", float(at)), (reviews[0], "atDaa", float(at)),
            (genesis, "registeredDaa", False), (legacy, "registeredDaa", False),
            (bound, "containerBoundDaa", float(bound["containerBoundDaa"])),
            (result["parent"], "daa", at + 1), (result["parent"], "daa", 1),
        ]:
            with self.subTest(key=key, value=value), patch.dict(row, {key: value}), self.assertRaises(ValueError):
                models.check_paid_materials(result)
        with patch.dict(result["parent"], daa=at):
            models.check_paid_materials(result)

    def test_recorded_materials_and_substitution(self):
        path = models.REFERENCE.parents[1] / "testnet12-fence-30835-rc1/paid-model-review-560.json"
        data = path.read_bytes()
        models.check_paid_materials(json.loads(data)["result"])
        for section, key in [("paidReviews", "model"), ("legacy", "model"), ("legacy", "declarationSha256"),
                             ("tir", "layout"), ("tir", "inventory"), ("tir", "tokenizer"), ("tir", "graph")]:
            with self.subTest(section=section, key=key):
                result = json.loads(data)["result"]
                rows = (result if section == "paidReviews" else result["materials"])[section]
                rows[0][key] = rows[1][key] if key == "model" else "00" * (len(rows[0][key]) // 2)
                with self.assertRaises(ValueError):
                    models.check_paid_materials(result)


class PaidReviewAgreement(TestCase):
    def setUp(self):
        h = lambda i: f"{i:0128x}"
        self.ids = [h(i) for i in range(7, 0, -1)]
        self.snapshot = dict(time="t", identities=[dict(peer=str(i)) for i in range(4)],
                             child=dict(block=h(8), parent=h(9), daa=7, palwCommitment=h(10)),
                             parent=dict(block=h(9), daa=7), carriage=dict(parent=h(9), root=h(10)),
                             models=[dict(model=m) for m in self.ids])
        rows = [dict(model=m, miningAuthorized=False, atDaa=7) for m in self.ids]
        self.audit = dict(self.snapshot, peers=4, paidReviews=rows[::-1], reviewStateRoot=h(11))
        self.point = dict(pinnedBlock=h(8), selectedParent=h(9), parentDaa=7, stateRoot=h(11), committedRoot=h(10))
        self.reports = {str(i): dict(self.point, models=rows) for i in range(4)}

    def check(self):
        return models.check_paid_cli(self.snapshot, self.audit, self.ids, self.reports)

    def test_both_shapes_and_distinct_roots_at_same_daa(self):
        self.assertEqual(self.check(), dict(matched=28, batches=4, daa=7))
        self.reports["3"] = [dict(self.point, inputs=row) for row in self.reports["3"]["models"]]
        self.assertEqual(self.check()["batches"], 3)
        self.reports["3"][2]["selectedParent"] = self.point["pinnedBlock"]
        self.assertRaises(ValueError, self.check)

    def test_native_peer_count_must_be_an_integer(self):
        with patch.dict(self.audit, peers=4.0), self.assertRaises(ValueError):
            self.check()

    def test_no_partial_batch_mixed_pin_or_type_coercion(self):
        batch = self.reports["1"]
        rows = batch["models"]
        for change in [dict(stateRoot=self.point["committedRoot"]), dict(parentDaa=True),
                       dict(models=rows[:-1]), dict(models=rows[::-1]), dict(models=[rows[0]]*7),
                       dict(inputs=rows[0]), dict(models=[dict(rows[0], miningAuthorized=0), *rows[1:]])]:
            with patch.dict(batch, change), self.assertRaises(ValueError):
                self.check()
        with patch.dict(self.audit, time="changed"), self.assertRaises(ValueError):
            self.check()
        with patch.dict(self.reports, extra=batch), self.assertRaises(ValueError):
            self.check()
        self.ids[-1] = self.ids[0]
        self.assertRaises(ValueError, self.check)
