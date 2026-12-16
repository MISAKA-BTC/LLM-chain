"""Replay 1,257 archived selected-parent openings, including three exact receipt transitions."""
from copy import deepcopy
import gzip
from hashlib import sha256
import json
import os
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from testnet12_original_history import check_current, check_inventory, diagnose, receipt_bindings, selected_path, verify_transition
from testnet12_reopen import parent_exit
from testnet12_reopen_claims import _parent_rows


class Replies:
    def __init__(self, stream):
        self.stream = stream

    def call(self, method, params):
        reply = json.loads(next(self.stream))
        if method == "getBlock":
            if reply["block"]["header"]["hash"] != params["hash"]:
                raise ValueError("wrong block")
        elif (method != "getPalwStateProof" or reply["blockHash"] != params["blockHash"]
              or reply["collection"] != params["collection"]):
            raise ValueError("unexpected opening")
        return reply


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires restore-mac-04")
class OriginalHistory(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_EPOCH_ROOT"])
        cls.d = root / "original-path-ggs76eo7.noindex"
        manifest = (root / "restore-mac-04.sha256").read_bytes()
        if sha256(manifest).hexdigest() != "bfb24ca60fe1597bfd7c08f84b82eb676efeaef0073a962274c5a21ca1a507db":
            raise ValueError("changed trace manifest")
        for line in manifest.decode().splitlines():
            digest, name = line.split()
            if (root / name).parent != cls.d or sha256((root / name).read_bytes()).hexdigest() != digest:
                raise ValueError(name)
        cls.state = json.loads((cls.d / "trace-state.json").read_bytes())
        cls.history = json.loads((cls.d / "trace.claims.json").read_bytes())["claims"]
        cls.expected = receipt_bindings(cls.history["originals"], cls.history["finals"])
        cls.closing = {k: v for group in cls.expected.values() for k, v in group.items()}

    def test_originals_on_selected_path(self):
        run = json.loads((self.d / "result.json").read_bytes())
        self.assertIs(run["originalPreserved"], True)
        parent_exit(json.loads((self.d / "trace-exit.json").read_bytes()))
        old = self.d.parent / "restore-candidate-wa50em1x.noindex"
        self.assertEqual(self.state, json.loads((old / "cold-state.json").read_bytes()))
        self.assertEqual(self.history, json.loads((old / "cold.claims.json").read_bytes())["claims"])
        self.assertEqual(self.state["tip"]["daa"], 2120)
        with gzip.open(self.d / "path.jsonl.gz") as path, gzip.open(self.d / "events.jsonl.gz") as events:
            result = diagnose(Replies(path), Replies(events), self.state, self.history)
            self.assertEqual((path.read(1), events.read(1)), (b"", b""))
        self.assertEqual((result["selectedHeaders"], result["firstBlue"], result["lastBlue"]), (1257, 2995, 4251))
        self.assertEqual(result["selectedHeaders"], run["checkedParents"])
        self.assertEqual((result["originalReceipts"], result["finalReceipts"]), (2, 1))
        self.assertEqual(len(result["currentViewsMissing"]), 4)
        self.assertFalse(result["liveQualification"])

    def test_interrupted_selected_path_rejected(self):
        with gzip.open(self.d / "path.jsonl.gz") as path:
            stream = iter([next(path) for _ in range(4)])
            first, proof, _, second_proof = stream
            with self.assertRaisesRegex(ValueError, "wrong block|hash"):
                selected_path(Replies(iter([first, proof, first, second_proof])), self.state["tip"],
                              self.history["originals"][0]["original"], self.expected)

    def test_common_omission_and_kernel_corruption_rejected(self):
        with gzip.open(self.d / "path.jsonl.gz") as path:
            next(path)
            root, rows = _parent_rows(Replies(path), self.state["tip"], "claims")
        state = deepcopy(self.state)
        key = next(iter(rows)).hex()
        for field in ("executors", "details"):
            del state["inventoryViews"][field][key]
        del state["claims"]["parentCollections"]["claims"]["rowSha256"][key]
        with self.assertRaisesRegex(ValueError, "parent inventory"):
            check_inventory(state, root, rows)
        state = deepcopy(self.state)
        state["kernel"]["rows"].pop()
        with self.assertRaisesRegex((RuntimeError, ValueError), "missing Kernel rows"):
            check_inventory(state, root, rows)

    def test_receipt_must_be_new_and_bound_to_the_original(self):
        with self.assertRaisesRegex(ValueError, "not created"):
            verify_transition(self.closing, self.closing, self.closing)
        finals = deepcopy(self.history["finals"])
        finals[0]["finalDaa"] += 1
        with self.assertRaisesRegex(ValueError, "receipt fields"):
            receipt_bindings(self.history["originals"], finals)

    def test_missing_view_must_be_an_available_negative_at_the_same_cut(self):
        for field, wrong in (("selectedBlock", self.state["tip"]["parent"]), ("nowDaa", 2120)):
            state = deepcopy(self.state)
            next(iter(state["claims"]["claims"].values()))["court"][field] = wrong
            with self.assertRaisesRegex(ValueError, "Court cut"):
                check_current(state, self.expected, self.closing)
        state = deepcopy(self.state)
        missing = state["claims"]["missing"]
        missing[next(iter(missing))] = "view-unavailable"
        with self.assertRaisesRegex(ValueError, "unavailable view"):
            check_current(state, self.expected, self.closing)
