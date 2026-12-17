"""Replay three original T12 records. No node, signing or write access."""
from copy import deepcopy
import json
import os
from pathlib import Path
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import testnet12_pruned_reopen as check


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires DAA 24338 records")
class ReceiverTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_EPOCH_ROOT"])
        pin = root / "fence-1235/reopen95"
        cls.source, cls.trial = check.references(root / "resume31/before.json", pin / "migration01.json",
                                                pin / "donor01.json")

    def setUp(self):
        # Simulate an imported DB, distinct from the donor with legacy epoch zero.
        self.state = deepcopy(self.source)
        for key in ("start", "end"):
            self.state[key]["importState"].update(importSessionEpoch=3, importSessionPhase="idle")
        self.state.update(importEpoch=3, **{k:self.trial[k] for k in ("checkpoint", "genesis", "params", "schedule", "peers")})

    def compare(self):
        return check.compare(self.state, self.source, self.trial, 3)

    def test_control_and_migrated_donor(self):
        result = self.compare()
        self.assertEqual((result["kernelRows"], result["courtRows"], result["historicalClaims"], result["bonds"]),
                         (125, 91, 6, 2))
        self.assertEqual(result["settlement"]["safeFrontierDaa"], 18348)
        self.assertFalse(result["publicJoinVerified"])

    def test_import_epoch_is_local_and_must_stay_fixed(self):
        for key, bad in (("virtualDaa", 24339), ("parents", []), ("sink", "1"*128)):
            with patch.dict(self.state["end"], {key:bad}), self.assertRaises(ValueError):
                self.compare()
        with patch.dict(self.state, importEpoch=0), self.assertRaises(ValueError):
            self.compare()
        with patch.dict(self.state, peers=False), self.assertRaises(ValueError):
            self.compare()
        with self.assertRaises(ValueError):
            check.compare(self.state, self.source, self.trial, 4)

    def test_matching_boundaries_do_not_prove_a_completed_import(self):
        for epoch, phase, point in ((0, "legacy-stable", ""), (0, "idle", ""), (True, "idle", ""),
                                    (3, "idle", "a"*128), (3, "idle", None), (3, "awaiting-completion", "")):
            with self.subTest(epoch=epoch, phase=phase, point=point):
                bad = deepcopy(self.state)
                bad["importEpoch"] = epoch
                for cut in ("start", "end"):
                    bad[cut]["importState"].update(importSessionEpoch=epoch, importSessionPhase=phase,
                                                  importSessionPoint=point)
                with self.assertRaisesRegex(ValueError, "receiver import"):
                    check.compare(bad, self.source, self.trial, epoch)

    def test_donor_cannot_be_captured_as_the_imported_receiver(self):
        cfg = dict(candidateNode=self.trial["binary"], checkpoint=self.trial["checkpoint"])
        with patch.object(check, "boundary", return_value=self.source["start"]), patch.object(check, "observe") as read:
            with self.assertRaisesRegex(ValueError, "receiver import"):
                check.capture(Mock(), cfg, self.source, 0)
            read.assert_not_called()

    def test_peer_sync_flag_is_diagnostic_but_index_and_clock_are_required(self):
        with patch.dict(self.state["info"], isSynced=True):
            self.assertTrue(self.compare()["reportedSynced"])
        for key, bad in (("hasUtxoIndex", 1), ("virtualDaaScore", 24339), ("networkId", "devnet")):
            with patch.dict(self.state["info"], {key:bad}), self.assertRaises(ValueError):
                self.compare()

    def test_does_not_drop_rc1_fields(self):
        view = next(iter(self.state["claims"].values()))["viewJson"]
        for key in (*check.EXTRA, "phase", "bond"):
            with self.subTest(key=key), patch.dict(view, {key:None}), self.assertRaisesRegex(ValueError, "claims"):
                self.compare()

    def test_no_partial_or_same_height_matches(self):
        for key in ("kernel", "header", *check.READS, *check.MIGRATED):
            with self.subTest(key=key), patch.dict(self.state, {key:{}}), self.assertRaisesRegex(ValueError, key):
                self.compare()

    def test_receiver_read_uses_named_claims_and_bonds(self):
        source = self.source
        def reply(method, args=None):
            if method == "getConnectedPeerInfo":
                return dict(peerInfo=[])
            if method == "getServerInfo":
                return source["info"]
            if method == "getBlock":
                return {"block": {"header": source["header"]}}
            if method == "getPalwFenceSchedule":
                self.assertEqual(args["view"], "claim-lifecycle")
                row = source["claims"][args["key"]]
                return dict(row, viewJson=json.dumps(row["viewJson"]))
            if method == "getPalwAcceptanceReads":
                self.assertEqual(args["outpoints"], [r["outpoint"] for r in source[method]["outpoints"]])
            if method == "getPalwSettlement":
                self.assertEqual(args["daaScore"], 24338)
            return source[method]
        cfg = dict(candidateNode=self.trial["binary"], checkpoint=self.trial["checkpoint"])
        rpc = Mock()
        rpc.call.side_effect = reply
        observed = {k:self.state[k] for k in ("checkpoint", "genesis", "params", "schedule", "peers", "importEpoch",
                                               *check.MIGRATED)}
        with patch.object(check, "boundary", return_value=self.state["start"]), \
             patch.object(check, "kernel_rows", return_value=source["kernel"]), \
             patch.object(check, "observe", return_value=observed):
            state = check.capture(rpc, cfg, source, 3)
        self.assertEqual(check.compare(state, source, self.trial, 3), self.compare())


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires DAA 24338 records")
class ResumedCandidate(unittest.TestCase):
    def setUp(self):
        root = Path(os.environ["T12_EPOCH_ROOT"])
        folder = root / "fence-1235/reopen95"
        self.src, self.trial = check.references(root / "resume31/before.json", folder / "migration01.json",
                                                folder / "donor01.json")
        cp = dict(self.trial["checkpoint"])
        cp["parentState"] = cp.pop("parentStateRoot")
        self.pin = dict(cp, **{k: self.trial[k] for k in ("genesis", "params", "schedule")})
        self.state = deepcopy(self.src)
        self.state["info"]["isSynced"] = False
        for key in ("start", "end"):
            self.state[key]["importState"].update(importSessionEpoch=1, importSessionPhase="idle")
        self.state.update(importEpoch=1, **{k:self.trial[k] for k in ("checkpoint","genesis","params","schedule","peers")})
        block = cp["block"]
        self.accepted = dict(removedChainBlockHashes=[], addedChainBlockHashes=[block],
                             acceptedTransactionIds=[dict(acceptingBlockHash=block, acceptedTransactionIds=[])])
        self.received = dict(epoch=1, actual=deepcopy(self.pin), accepted=self.accepted)
        self.batch = dict(missing=23540, processed=23540, percent=100, last=block, lastDaa=cp["daa"])
        self.body = dict(scope="resumed", ibdSuccess=True, target=block, requests=[self.batch])

    def bind(self):
        return check.resumed_interval(self.body, self.received, self.pin, 1, [15, 20])

    def test_only_full_retry_at_original_child_and_import(self):
        self.bind()
        for item, change in ((self.body, dict(ibdSuccess=1)), (self.body, dict(requests=[])),
                             (self.batch, dict(processed=23539)), (self.batch, dict(lastDaa=24339)),
                             (self.received, dict(epoch=True)), (self.received["actual"], dict(blue=0)),
                             (self.accepted, dict(removedChainBlockHashes=["a"*128])),
                             (self.accepted, dict(acceptedTransactionIds=[]))):
            with patch.dict(item, change), self.assertRaises(ValueError):
                self.bind()
        self.body["requests"].append(dict(self.batch, last="b"*128))
        self.bind()
        self.body["requests"][1]["percent"] = 99
        with self.assertRaises(ValueError):
            self.bind()

    def test_acceptance_ids_are_required_unique_and_frozen(self):
        group = self.accepted["acceptedTransactionIds"][0]
        txid = "d" * 128
        for ids in (None, [txid, txid], ["bad"]):
            with patch.dict(group, acceptedTransactionIds=ids), self.assertRaises(ValueError):
                self.bind()
        binding = self.bind()
        group["acceptedTransactionIds"].append(txid)
        with self.assertRaises(ValueError):
            check.compare_quarantined(self.state, self.src, self.trial, binding, self.bind())

    def test_standalone_reopen_keeps_interval_and_unsynced_status(self):
        binding = self.bind()
        observed = deepcopy(binding)
        def review():
            return check.compare_quarantined(self.state, self.src, self.trial, binding, observed)
        self.assertEqual(review()["kernelRows"], 125)
        for key, value in (("accepted", {}), ("pin", {}), ("epoch", True), ("db", [15,21])):
            with patch.dict(observed, {key:value}), self.assertRaises(ValueError):
                review()
        with patch.dict(self.state["info"], isSynced=True), self.assertRaises(ValueError):
            review()
