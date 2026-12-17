"""A Work error label is not a class status. Check parent and live observations separately."""
import gzip
from hashlib import sha256
import json
import os
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "drills"))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from testnet12_audit_fixtures import read_pinned, require
from testnet12_reopen_claims import _parent_rows


class Opening:
    def __init__(self, raw):
        self.raw = raw

    def call(self, method, args):
        require(method == "getPalwStateProof" and args == dict(blockHash=self.raw["blockHash"], collection="classes"),
                "unexpected request")
        return self.raw


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires retained public parent openings")
class ClassStatus(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_EPOCH_ROOT"]) / "fence-1235"
        cls.views = read_pinned(root / "auth01.json", "45d5804bf041d69650a748b669ffecedeca771a69d273310d75520ea3e321aef")
        cls.data = read_pinned(root / "auth90/result.json", "6782c261cfd0d3642cf887de3d88cc79dd934ae7fd5206901b45adc78a612308")
        cls.fleet = read_pinned(root / "auth90/fleet.json", "6aebee81cef1468d9db24ee23cbdff09564386b4b6bb14eeb96d6c0e03d42405")
        encoded = (root / "auth90/classes.gz").read_bytes()
        require(sha256(encoded).hexdigest() == "57c3d46ee5414ac256acb5da1eaf0eae99070db275fc0070b22e0ce80343b75b",
                "wrong classes")
        cls.openings = json.loads(gzip.decompress(encoded))

    def test_selected_parents_do_not_show_frozen(self):
        self.assertEqual(len({v["hash"] for v in self.data}), 41)
        self.assertEqual(len({v["parent"] for v in self.data}), 29)
        digest = sha256(json.dumps(self.openings, separators=(",", ":"), sort_keys=True).encode()).hexdigest()
        self.assertEqual(set(self.fleet), set("abcd"))
        for fleet in self.fleet.values():
            self.assertEqual((fleet["digest"], fleet["n"]), (digest, 41))
        for row, reply in zip(self.data, self.openings, strict=True):
            tip = dict(block=row["hash"], palwCommitment=row["stateRoot"])
            root, rows = _parent_rows(Opening(reply), tip, "classes")
            self.assertEqual(root, row["classesRoot"])
            pre = bytes(reply["statePreimage"])
            self.assertEqual(pre[-88:-24].hex(), row["parent"])
            self.assertEqual(int.from_bytes(pre[-24:-16], "little"), row["parentDaa"])
            key = bytes.fromhex(row["classId"])
            value, = [bytes(r["value"]) for r in reply["rows"] if bytes(r["key"]) == key]
            self.assertEqual(sha256(value).hexdigest(), rows[key])
            self.assertEqual((len(value), value[:64].hex(), value[72]), (92, row["artifact"], 1))
            self.assertEqual((value[81:91], row["tag"], row["status"]), (bytes(10), 0, "Active"))

    def test_later_selected_view_does_not_grant_mining(self):
        # The selected query at 30757 cannot resolve a past merge's actual evaluation parent.
        view = self.views
        sample = view["before"]["before"]
        for frame in ("before", "after"):
            for side in ("before", "after"):
                hit = view[frame][side]
                self.assertEqual(hit["nodes"], sample["nodes"])
                self.assertEqual(hit["checkpoint"], sample["checkpoint"])
        point = sample["checkpoint"]
        self.assertEqual(len({n["peer"] for n in sample["nodes"]}), 4)
        self.assertTrue(all(n["sink"] == point["block"] and n["selectedDaa"] == 30757 for n in sample["nodes"]))
        expected = {v["classId"] for v in self.data}
        self.assertEqual(len(expected), 2)
        self.assertEqual(len(view["data"]), 4)
        for item in view["data"]:
            self.assertEqual(item, view["data"][0])
            self.assertEqual(set(item), expected)
            for key, v in item.items():
                self.assertEqual((v["selectedBlock"], v["selectedDaa"], v["nowDaa"]), (point["block"], 30757, 30758))
                self.assertIs(v["authorityEnrolled"], False)
                self.assertEqual(v["model"]["model"], key)
                for flag in ("authorized", "miningAuthorized", "burnPaused", "stopped"):
                    self.assertIs(v["model"][flag], False)
                self.assertIsNone(v["model"]["effectiveAdmissionYes"])
