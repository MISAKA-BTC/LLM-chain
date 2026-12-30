"""Synthetic D11 comparator tests. No chain, release or certification authority."""
from copy import deepcopy
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_devnet_tb1_handover import fixture
import devnet_network_parity as parity
from devnet_verification import create, evidence_digest


class Compare(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.path = self.root / "result.json"
        self.pin = "9"*40
        self.ledger = create("unit")
        self.ledger["profile"] = "synthetic-only "+self.pin
        self.index = dict(kind="networkParityV1", session="unit", commit=self.pin, traces={})
        self.files = {"index.json":self.index}
        self.index["handover"] = "handover.json"
        handover, rows = fixture()
        rows["handover.json"] = handover
        self.files.update({k:dict(v, session="unit", commit=self.pin, binarySha256="4"*64,
                                  params="1"*64, genesis="1"*128, schedule="5"*64) for k,v in rows.items()})
        self.profiles = []
        positive = dict(ordinal=0, history="6"*64, input="7"*64, accepted=True, reason=None,
                        reservations=dict(slots=1), deadlines=dict(expiry=20), assetDelta=dict(A=-9, B=9))
        negative = dict(ordinal=1, history="8"*64, input="7"*64, accepted=False, reason="spent",
                        reservations={}, deadlines={}, assetDelta={})
        for i, network in enumerate(parity.NETWORKS, 1):
            name = network+".json"
            self.index["traces"][network] = name
            trace = dict(kind="isolatedReplayV1", network=network, session="unit", commit=self.pin,
                         ordinary=True, accelerated=False, manualOverride=False, genesis=str(i)*128,
                         binarySha256="4"*64, platform="one", features=["evm"], params=str(i)*64,
                         schedule="5"*64, events=deepcopy([positive,negative]))
            self.files[name] = trace
            self.profiles.append(trace)
        for row in self.ledger["cases"]:
            row.update(plan="synthetic", status="PASS", result="synthetic")

    def write(self):
        items = []
        for name, doc in self.files.items():
            (self.root/name).write_text(json.dumps(doc))
            items.append(dict(path=name,sha256=evidence_digest(self.root,name)))
        for row in self.ledger["cases"]:
            row["evidence"] = items if row["id"]=="D11" else items[:1]
            if row["id"] in ("C05", "D05"):
                name = row["id"] + "-synthetic-time.json"
                timing = dict(session=self.ledger["session"], profile=self.ledger["profile"], case=row["id"],
                              accelerated=False, clock="monotonic" if row["id"] == "C05" else "RateClock",
                              startMs=100, endMs=604800100, dayOneMs=86400100, continuous=True, unattended=True)
                (self.root/name).write_text(json.dumps(timing))
                row.update(timing=name, evidence=[dict(path=name, sha256=evidence_digest(self.root, name))])
        self.path.write_text(json.dumps(self.ledger))

    def check(self):
        return parity.compare(self.path,"index.json",self.pin)

    def test_distinct_genesis_same_outcome_is_only_a_review_input(self):
        self.write()
        result = self.check()
        self.assertEqual(result["comparedEvents"], 2)
        self.assertTrue(result["requiresEvidenceReview"])
        self.assertFalse(result["activationAuthorized"])

    def test_handover_cannot_be_omitted_or_borrowed(self):
        self.files["oneKey.json"]["session"] = "different"
        self.write()
        with self.assertRaisesRegex(ValueError,"session"):
            self.check()
        del self.index["handover"]
        self.write()
        with self.assertRaisesRegex(ValueError,"successor"):
            self.check()

    def test_one_partial_case_or_changed_original_stops_review(self):
        self.ledger["cases"][0]["status"] = "PARTIAL"
        self.ledger["cases"][0]["next"] = "retry"
        self.write()
        with self.assertRaisesRegex(ValueError,"46"):
            self.check()
        self.ledger["cases"][0]["status"] = "PASS"
        self.write()
        (self.root/"devnet.json").write_text("{}")
        with self.assertRaisesRegex(ValueError,"digest"):
            self.check()

    def test_local_clock_source_and_history_cannot_substitute(self):
        row = self.profiles[-1]
        for name, replace in dict(ordinary=False, accelerated=True, manualOverride=True, genesis="1"*128,
                                  session="other", commit="7"*40, binarySha256="8"*64, network="devnet").items():
            old = row[name]
            row[name] = replace
            self.write()
            with self.subTest(name=name), self.assertRaises(ValueError):
                self.check()
            row[name] = old

    def test_each_admission_difference_is_fatal(self):
        events = self.profiles[1]["events"]
        for i, key, replacement in [(0,"accepted",1), (0,"ordinal",False), (0,"history","a"*64),
                                    (0,"input","5"*64), (1,"reason","nonce"), (0,"reservations",dict(slots=True)),
                                    (0,"deadlines",dict(expiry=21)), (0,"assetDelta",dict(A=-9,B=8))]:
            old = events[i][key]
            events[i][key] = replacement
            self.write()
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.check()
            events[i][key] = old

    def test_no_effect_or_no_rejection_does_not_cover_d11(self):
        for row in self.profiles:
            row["events"][0]["assetDelta"] = {}
        self.write()
        with self.assertRaisesRegex(ValueError,"assetDelta"):
            self.check()
        for row in self.profiles:
            row["events"].pop()
        self.write()
        with self.assertRaisesRegex(ValueError,"rejection"):
            self.check()
