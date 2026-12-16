"""Restart comparators. The optional public snapshot is offline data only."""
import hashlib
import json
import os
from pathlib import Path
import struct
import sys
import unittest
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import testnet12_reopen as check
from testnet12_role_recovery import shutdown_observation


class Snapshot(unittest.TestCase):
    def setUp(self):
        h = hashlib.blake2b(key=b"misaka-palw/kernel-route/aux-root/v1")
        h.update(struct.pack("<QBI", 1, 212, 1) + b"k" + struct.pack("<I", 1) + b"v")
        self.page = dict(available=True, tipDaa=11, ledgerRoot="ab"*64, auxRoot=h.hexdigest(),
                         header="12", totalRows=2, more=True, nextTable=1, nextKey="01",
                         rows=[dict(table=1, key="01", row="aa")])
        self.end = dict(self.page, more=False, nextTable=0, nextKey="", rows=[dict(table=212, key="6b", row="76")])

    def run_pages(self, pages):
        rpc = Mock()
        rpc.call.side_effect = pages
        result = check.kernel_rows(rpc, 11)
        if len(pages) > 1:
            rpc.call.assert_called_with("getPalwKernelRows",
                                        dict(maxBytes=32768, hasCursor=True, afterTable=1, afterKey="01"))
        return result

    def test_page_size_independent_row_identity(self):
        full = dict(self.end, rows=self.page["rows"] + self.end["rows"])
        self.assertEqual(self.run_pages([full]), self.run_pages([self.page, self.end]))

    def test_identity_and_total_must_be_stable(self):
        for patch in (dict(totalRows=3), dict(tipDaa=10), dict(ledgerRoot="cd"*64), dict(auxRoot="ef"*64),
                      dict(header="ff"), dict(available=False), dict(tipDaa=11.0)):
            with self.subTest(patch=patch), self.assertRaises(ValueError):
                self.run_pages([self.page, dict(self.end, **patch)])

    def test_missing_duplicate_or_wrong_aux_value(self):
        for rows in ([], self.page["rows"], [dict(table=212, key="6b", row="77")]):
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                self.run_pages([self.page, dict(self.end, rows=rows)])

    def test_nonadvancing_cursor(self):
        for patch in (dict(nextTable=2), dict(nextKey="02"), dict(rows=[]), dict(more=False)):
            with self.subTest(patch=patch), self.assertRaises(ValueError):
                self.run_pages([dict(self.page, **patch)])

    def test_vesting_cannot_be_read_at_an_adjacent_cut(self):
        for tip, now in ((10, 13), (11, 12), (11, 13.0)):
            rpc = Mock()
            rpc.call.return_value = dict(available=True, native=dict(available=True, tipDaa=tip, nextDaa=now))
            with self.assertRaisesRegex(ValueError, "vesting evaluation"):
                check.economic_snapshot(rpc, {"daa": 11}, expected_next_daa=13)

    def test_no_import_or_unstable_epoch(self):
        dag = dict(virtualDaaScore=11, sink="01"*64, virtualParentHashes=["01"*64])
        status = dict(importSessionEpoch=0, importSessionAvailable=True, importSessionPoint="",
                      importSessionPhase="legacy-stable", pruningImportStable=True)
        for patch in (dict(importSessionEpoch=1), dict(importSessionAvailable=False),
                      dict(pruningImportStable=False), dict(importSessionEpoch=False)):
            rpc = Mock()
            rpc.call.side_effect = [dag, dict(status, **patch)]
            with self.subTest(patch=patch), self.assertRaises(ValueError):
                check.boundary(rpc)

    @unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires resume31")
    def test_public_control_125_rows(self):
        raw = (Path(os.environ["T12_EPOCH_ROOT"]) / "resume31/before.json").read_bytes()
        self.assertEqual(hashlib.sha256(raw).hexdigest(),
                         "1ca918787e68e06453c9085790e9ddaaed2f7b4abb0f730f0310cea47e7334ea")
        rpc = Mock()
        rpc.call.return_value = json.loads(raw)["getPalwKernelRows"]
        result = check.kernel_rows(rpc, 24338)
        self.assertEqual(result["totalRows"], 125)
        self.assertEqual(result["rowsSha256"], "c89a060e58c78340763c3957d7ff491d5b7b7e5ba13420746a5d825d5cb2aa8c")


class Stop(unittest.TestCase):
    def test_reported_zero_exit_is_insufficient(self):
        ok = dict(shutdown_observation(), exitCode=0, shutdownFailed=False, waitCompleted=True, exitedBeforeStop=False)
        for i, k in enumerate(("request", "signalReturned", "waitStarted", "waitCompleted", "pidGoneObserved"), 1):
            ok[k + "MonotonicNs"] = i
        self.assertEqual(check.parent_exit(ok)["pidGoneObservedMonotonicNs"], 5)
        for patch in (dict(pidGoneObservedMonotonicNs=None), dict(pidGoneObservedMonotonicNs=3),
                      dict(exitCode=False), dict(timeoutMonotonicNs=4), dict(exitedBeforeStop=True),
                      dict(terminateRequestedMonotonicNs=4), dict(killRequestedMonotonicNs=4)):
            with self.subTest(patch=patch), self.assertRaises(ValueError):
                check.parent_exit(dict(ok, **patch))

    def test_hooks_and_start_message_do_not_replace_joins(self):
        def event(n, text):
            return f"shutdown mono_ns={n} thread=ThreadId(1) event={text}"
        lines = ["^SIGTERM - shutting down...", event(1, "db_open db=1")]
        for i, role in enumerate(("header", "body", "virtual", "pruning")):
            lines += [event(2, f"worker_assigned db=1 worker={i} role={role}-processor"),
                      event(3, f"join_start owner=manager worker={i}")]
        lines.append(event(4, "exit_requested db=1"))
        for i in range(4):
            lines.append(event(5+i, f"join_end owner=manager worker={i} ok=true"))
        lines.append(event(9, "db_inner_dropped db=1 panicking=false"))
        log = "\n".join(lines)
        result = check.shutdown_trace(log)
        self.assertEqual(result["childLastConsensusJoinNs"], 8)
        self.assertIsNone(result["allProcessWorkersExitedNs"])
        self.assertIsNone(result["completionMessage"])
        for changed in (log.replace(lines[-2], event(8, "block_pool_exit_hook db=1")),
                        log.replace("ok=true", "ok=false"), log.replace("panicking=false", "panicking=true"),
                        log.replace("mono_ns=9", "mono_ns=6"), log.replace("worker=2", "worker=1")):
            with self.assertRaises(ValueError):
                check.shutdown_trace(changed)


class ReopenEvidence(unittest.TestCase):
    def test_three_opens_cannot_be_replaced_with_two_or_a_different_db(self):
        import tempfile
        from unittest.mock import patch

        with tempfile.TemporaryDirectory() as out:
            directory = Path(out)
            labels = ("cold", "restart", "repeat")
            tip = {"block": "a"*128}
            for i, label in enumerate(labels):
                pid = 101 + i
                record = dict(shutdown_observation(), pid=pid, exitCode=0, shutdownFailed=False, waitCompleted=True,
                              exitedBeforeStop=False, logSha256=hashlib.sha256(b"log").hexdigest())
                for step, key in enumerate(("request", "signalReturned", "waitStarted", "waitCompleted", "pidGoneObserved"), 1):
                    record[key + "MonotonicNs"] = 10*i + step
                parent = dict(child=pid, exit=0, importEpoch=0, contextExitStartNs=10*i, contextExitCompleteNs=10*i+6,
                              datadirIdentity=[1, 2])
                state = dict(tip=tip, cut=dict(sink=tip["block"], importState=dict(importSessionEpoch=0)),
                             kernel=dict(totalRows=1, rowsSha256="c"*64, ledgerRoot="d"*128, auxRoot="e"*128),
                             supply=dict(circulatingSompi=123), claims=dict(complete=False), inventoryViews=dict(missing={}),
                             accounting=dict(settlement=dict(safeFrontierDaa=42)))
                for key, value in {"-start": dict(pid=pid), "-ready": dict(pid=pid, sink=tip["block"]), "-exit": record,
                                   "-parent": parent, "-state": state, "-samples": {"sample": 2}, "-exec": [3],
                                   ".claims": dict(tip=tip, claims=dict(originals=[{"claim": "c"}], finals=[]))}.items():
                    (directory / (label + key + ".json")).write_text(json.dumps(value))
                (directory / (label + ".log")).write_bytes(b"log")
            with patch.object(check, "shutdown_trace", return_value={}):
                observed = check.summarize(directory, labels, tip, ["c"])
                self.assertEqual(observed["reopens"], 2)
                self.assertFalse(observed["liveClaimReadsComplete"])
                self.assertFalse(observed["initialSyncVerified"])
                with self.assertRaisesRegex(ValueError, "two reopens"):
                    check.summarize(directory, labels[:2], tip, ["c"])
                target = directory / "repeat-state.json"
                state["supply"]["circulatingSompi"] += 1
                target.write_text(json.dumps(state))
                with self.assertRaisesRegex(ValueError, "state mismatch"):
                    check.summarize(directory, labels, tip, ["c"])
                parent["datadirIdentity"][1] += 1
                (directory / "repeat-parent.json").write_text(json.dumps(parent))
                with self.assertRaisesRegex(ValueError, "different DB"):
                    check.summarize(directory, labels, tip, ["c"])
