import hashlib
import json
import subprocess
import sys
import tempfile
import time
import unittest
from contextlib import ExitStack
from pathlib import Path
from unittest.mock import Mock, call, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import palw_isolated_peer_history as history
from palw_isolated_peer_history import KILL_WAIT, RESERVE, archival_samples, db_identity, observe_removal, receiver_epoch, start, stop_owned


class PeerHistoryTest(unittest.TestCase):
    def test_published_profile_requires_all_three_pinned_donor_declarations(self):
        from testnet12_candidate_launcher import PROFILE
        manifest = (Path(__file__).resolve().parents[3] / "docs/evidence/palw/testnet12-candidate-2b67d21"
                    / "source-declarations.sha256")
        entries = [(name.split(".")[0], digest, name)
                   for digest, name in (line.split() for line in manifest.read_text().splitlines())]
        self.assertEqual(len(history.check_source_declarations(PROFILE, entries[::-1])), 3)
        self.assertEqual(history.check_source_declarations(None, []), {})
        cid, _, name = entries[0]
        for bad in ([], entries[1:], entries + entries[:1], [(cid, "0"*64, name), *entries[1:]]):
            with self.subTest(size=len(bad)), self.assertRaises(ValueError):
                history.check_source_declarations(PROFILE, bad)

    def test_donor_adoption_requires_exact_isolated_file_for_every_class(self):
        root = Path("/scratch")
        ids = ["a"*128, "b"*128]
        lines = [f"[INFO ] [palw-class-carriage] adopted the declaration for class {cid} from {root}/{cid}.declaration"
                 for cid in ids]
        good = "\n".join(lines)
        history.check_source_adoption(root, ids, good)
        for bad in (lines[0], good + ".old", good.replace("adopted", "refused"), good + "\n" + lines[0]):
            with self.assertRaisesRegex(ValueError, "authenticate"):
                history.check_source_adoption(root, ids, bad)

    def test_header_interruption_retains_partial_progress_and_clean_exit(self):
        with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
            root = Path(tmp)
            (root / "receiver.log").write_bytes(
                b"IBD started with peer donor\n[INFO] IBD: Processed 512 block headers (24%) last block timestamp: 2026-12-16\n")
            child = Mock(pid=83, returncode=None, poll=Mock(return_value=None), wait=Mock(return_value=0))
            donor = Mock(pid=84, poll=Mock(return_value=None))
            stack.callback(stop_owned, child, root / "receiver-exit.json", timeout=5, progress_log=root / "receiver.log")
            with (patch.object(history.shutil, "disk_usage", return_value=Mock(free=2*RESERVE)),
                  patch.object(history.os, "killpg", side_effect=ProcessLookupError)):
                record = history.interrupt_headers(root, [child, donor], stack, time.monotonic()+5)
            self.assertEqual((record["headers"], record["daaPercent"], record["pid"]), (512, 24, 83))
            self.assertIs(record["headerReuseVerified"], False)
            self.assertEqual(json.loads((root / "interrupt-observed.json").read_text())["pid"], record["pid"])
            child.terminate.assert_called_once()
            donor.terminate.assert_not_called()
            self.assertEqual(json.loads((root / "receiver-exit.json").read_text())["returncode"], 0)

    def test_no_credit_for_body_progress_or_completed_headers_during_shutdown(self):
        prefix = b"IBD started with peer donor\nIBD: Processed 512 block headers (24%) last block timestamp: x\n"
        complete = b"IBD: Processed 900 block headers (100%)\n"
        body = b"IBD: Processed 10 block bodies (1%)\n"
        for before, late, reason in ((body, b"", "reached bodies"), (complete, b"", "no partial"),
                                     (prefix, complete, "completed header"), (prefix, body, "completed header")):
            with self.subTest(reason=reason), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                log = root / "receiver.log"
                log.write_bytes(before)
                def close():
                    with log.open("ab") as f:
                        f.write(late)
                    (root / "receiver-exit.json").write_text(json.dumps(dict(pid=83, requestMonotonicNs=time.monotonic_ns(), preStopLogBytes=len(before))))
                child = Mock(pid=83, poll=Mock(return_value=None))
                with (patch.object(history.shutil, "disk_usage", return_value=Mock(free=2*RESERVE)),
                      self.assertRaisesRegex(ValueError, reason)):
                    history.interrupt_headers(root, [child], Mock(close=close), time.monotonic()+5)

    def test_rejects_an_ended_or_replaced_session_before_the_stop_request(self):
        start = b"IBD started with peer donor\n"
        progress = b"IBD: Processed 90 block headers (2%) last block timestamp: x\n"
        failed = b"IBD with peer donor completed with error: connection closed\n"
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp)/"receiver.log"
            for body in (progress, start + progress + failed, start + progress + start,
                         start + progress + b"IBD with peer donor completed successfully\n"):
                log.write_bytes(body)
                with self.assertRaises(ValueError):
                    history.check_interrupted_log(log, len(body))
            log.write_bytes(start + progress + failed)
            history.check_interrupted_log(log, len(start + progress))

    def test_missing_log_does_not_orphan_child(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            child = Mock(pid=81, returncode=None, poll=Mock(return_value=None), wait=Mock(return_value=0))
            with (patch.object(history.os, "killpg", side_effect=ProcessLookupError),
                  self.assertRaisesRegex(ValueError, "bind receiver log")):
                stop_owned(child, root / "exit.json", progress_log=root / "missing.log")
            child.terminate.assert_called_once()
            child.wait.assert_called_once()
            self.assertIn("preStopLogError", json.loads((root / "exit.json").read_text()))

    def test_owned_process_exits_on_partial_headers(self):
        # Real pipe-free log and SIGTERM handling. The child is a fixture,
        # not a network peer and not evidence of node synchronization.
        program = (
            "import signal, sys, time\n"
            "signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))\n"
            "print('IBD started with peer fixture', flush=True)\n"
            "print('IBD: Processed 100 block headers (2%) last block timestamp: x', flush=True)\n"
            "time.sleep(20)\n"
        )
        with tempfile.TemporaryDirectory() as tmp, ExitStack() as owner:
            root = Path(tmp)
            log = root / "receiver.log"
            output = owner.enter_context(log.open("xb"))
            child = subprocess.Popen([sys.executable, "-I", "-c", program], stdout=output, start_new_session=True)
            owner.callback(stop_owned, child, root / "receiver-exit.json", timeout=5, progress_log=log)
            with patch.object(history.shutil, "disk_usage", return_value=Mock(free=2*RESERVE)):
                observed = history.interrupt_headers(root, [child], owner, time.monotonic()+5)
            self.assertEqual((observed["pid"], observed["headers"], child.returncode), (child.pid, 100, 0))

    def test_no_partial_progress_cannot_be_reported_as_a_restart(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "receiver.log").touch()
            owner = Mock()
            with self.assertRaisesRegex(RuntimeError, "no partial header"):
                history.interrupt_headers(root, [], owner, 0)
            owner.close.assert_not_called()

    def test_archival_source_and_receiver_modes_are_independent(self):
        self.check_peer_modes(False)

    def test_interrupted_receiver_reuses_its_db_then_reopens_without_a_peer(self):
        self.check_peer_modes(True)

    def check_peer_modes(self, interrupt):
        commit, genesis, pin = "a" * 40, "1" * 128, "2" * 128
        interval = dict(addedChainBlockHashes=[pin], removedChainBlockHashes=[],
                        acceptedTransactionIds=[dict(acceptingBlockHash=pin)])
        for donor, receiver in ((False, False), (True, False), (False, True), (True, True)):
            with self.subTest(donor=donor, receiver=receiver), tempfile.TemporaryDirectory() as tmp, ExitStack() as mocks:
                binary, source = Path(tmp) / "node", Path(tmp) / "sealed"
                binary.write_bytes(commit.encode())
                source.mkdir()
                argv = ["history", "--binary", str(binary), "--commit", commit,
                        "--sha256", hashlib.sha256(commit.encode()).hexdigest(),
                        "--source-db", str(source), "--scratch", tmp, "--pin", pin]
                if interrupt:
                    argv.append("--interrupt-headers")
                    def partial(root, processes, owner, deadline):
                        owner.close()
                        return dict(headers=512, daaPercent=24, pid=processes[0].pid)
                    mocks.enter_context(patch.object(history, "interrupt_headers", side_effect=partial))
                if donor:
                    argv.append("--source-archival")
                if receiver:
                    argv.append("--archival")
                mocks.enter_context(patch.object(sys, "argv", argv))
                mocks.enter_context(patch("builtins.print"))
                mocks.enter_context(patch.object(history.socket, "if_nameindex", return_value=[(1, "lo")]))
                mocks.enter_context(patch.object(history.shutil, "disk_usage", return_value=Mock(free=100 * RESERVE)))
                mocks.enter_context(patch.object(subprocess, "check_output", return_value=b"1"))
                copies = mocks.enter_context(patch.object(history, "copy_database"))
                mocks.enter_context(patch.object(history, "db_identity", return_value=[1, 2]))
                mocks.enter_context(patch.object(history, "await_sink", side_effect=[dict(sink=genesis)] + [dict(sink=pin)] * (4 if interrupt else 3)))
                mocks.enter_context(patch.object(history, "pinned", return_value=dict(parent=genesis)))
                mocks.enter_context(patch.object(history, "receiver_epoch", return_value=0))
                mocks.enter_context(patch.object(history, "rpc", side_effect=[dict(genesisHash=genesis)] + [interval] * 3))
                bodies = mocks.enter_context(patch.object(history, "archival_samples", return_value={}))
                spawn = mocks.enter_context(patch.object(subprocess, "Popen"))
                mocks.enter_context(patch.object(history.os, "killpg", side_effect=ProcessLookupError))
                spawn.return_value = Mock(pid=73, returncode=None, poll=Mock(return_value=None), wait=Mock(return_value=0))
                history.main()
                commands = [call.args[0] for call in spawn.call_args_list]
                self.assertEqual([cmd.count("--archival") for cmd in commands],
                                 [receiver, donor, receiver] + ([receiver] if interrupt else []))
                self.assertEqual(copies.call_count, 2)
                if interrupt:
                    self.assertEqual(commands[0], commands[2])
                    self.assertIn("--connect=127.0.0.1:42911", commands[2])
                    self.assertIn("--outpeers=0", commands[-1])
                    self.assertNotIn("--connect=127.0.0.1:42911", commands[-1])
                self.assertFalse(any("--yes" in cmd for cmd in commands))
                self.assertEqual(bodies.call_count, 2 if receiver else 0)
                report = json.loads(next(Path(tmp).glob("palw-peer-history.*/verified.json")).read_text())
                self.assertEqual("resumed" in report["exits"], interrupt)
                self.assertEqual("interruptedHeaders" in report, interrupt)
                self.assertEqual((report["sourceArchival"], report["archival"]), (donor, receiver))

    def test_reopen_rechecks_historical_bodies_even_with_unchanged_tip(self):
        pin = dict(genesis="1"*128, parent="2"*128, block="3"*128)
        auxiliary = dict(blockHash="4"*128, txMerkleRoot="5"*128, transactionIds=["6"*128, "7"*128])
        bodies = {block: dict(header=dict(hash=block, hashMerkleRoot=auxiliary["txMerkleRoot"]),
                              verboseData=dict(isHeaderOnly=False, isChainBlock=True), evmPayload=[],
                              transactions=[dict(verboseData=dict(transactionId=tx, hash=tx)) for tx in auxiliary["transactionIds"]])
                  for block in [*pin.values(), auxiliary["blockHash"]]}

        def get_body(port, method, params):
            self.assertEqual((port, method, params["includeTransactions"]), (42922, "getBlock", True))
            return dict(block=bodies[params["hash"]])

        with patch("palw_isolated_peer_history.rpc", side_effect=get_body):
            expected = archival_samples(42922, pin, auxiliary)
            self.assertEqual(set(expected), set(bodies))
            archival_samples(42922, pin, auxiliary, expected=expected)
            old = bodies[pin["genesis"]]
            old["transactions"].reverse()
            with self.assertRaisesRegex(ValueError, "samples differ"):
                archival_samples(42922, pin, auxiliary, expected=expected)
            old["transactions"].reverse()
            tx = old["transactions"][0]["verboseData"]
            tx["hash"] = "9"*128
            with self.assertRaisesRegex(ValueError, "samples differ"):
                archival_samples(42922, pin, auxiliary, expected=expected)
            tx["hash"] = tx["transactionId"]
            old["evmPayload"] = [42]
            with self.assertRaisesRegex(ValueError, "samples differ"):
                archival_samples(42922, pin, auxiliary, expected=expected)
            old["evmPayload"] = []
            old["header"]["hashMerkleRoot"] = "8"*128
            with self.assertRaisesRegex(ValueError, "samples differ"):
                archival_samples(42922, pin, auxiliary, expected=expected)
            old["header"]["hashMerkleRoot"] = auxiliary["txMerkleRoot"]
            referenced = bodies[auxiliary["blockHash"]]
            referenced["transactions"].reverse()
            with self.assertRaisesRegex(ValueError, "referenced transactions"):
                archival_samples(42922, pin, auxiliary, expected=expected)
            referenced["transactions"].reverse()
            referenced["verboseData"]["isHeaderOnly"] = True
            with self.assertRaisesRegex(ValueError, "lost body"):
                archival_samples(42922, pin, auxiliary, expected=expected)
            old["transactions"] = []
            with self.assertRaisesRegex(ValueError, "lost body"):
                archival_samples(42922, pin, expected={k: expected[k] for k in pin.values()})

    def test_shutdown_checks_real_exit_and_process_group(self):
        with tempfile.TemporaryDirectory() as tmp:
            record = Path(tmp) / "receiver-exit.json"
            child = subprocess.Popen([sys.executable, "-c",
                                      "import signal,sys;signal.signal(signal.SIGTERM,lambda *_:sys.exit(0));"
                                      "print('ready',flush=True);signal.pause()"],
                                     stdout=subprocess.PIPE, start_new_session=True)
            with child:
                self.assertEqual(child.stdout.readline(), b"ready\n")
                stop_owned(child, record)
            result = json.loads(record.read_text())
            self.assertEqual(result["pid"], child.pid)
            self.assertTrue(result["requested"])
            self.assertEqual(result["returncode"], 0)
            self.assertIsNone(result["exitSignal"])
            self.assertFalse(result["groupRemaining"] or result["timedOut"] or result["forced"])
            self.assertLessEqual(result["requestMonotonicNs"], result["waitStartedMonotonicNs"])
            self.assertLessEqual(result["waitStartedMonotonicNs"], result["waitCompletedMonotonicNs"])

    def test_late_crash_surviving_group_or_unrequested_exit_fails(self):
        for first, code, remaining in [(None, -11, False), (None, 1, False), (None, 0, True), (0, 0, False)]:
            with self.subTest(code=code, remaining=remaining), tempfile.TemporaryDirectory() as tmp:
                proc = Mock(pid=73, returncode=None)
                proc.poll.return_value = first
                proc.wait.return_value = code
                record = Path(tmp) / "receiver-exit.json"
                with patch("palw_isolated_peer_history.os.killpg", side_effect=None if remaining else ProcessLookupError):
                    with self.assertRaisesRegex(ValueError, "node shutdown failed"):
                        stop_owned(proc, record)
                result = json.loads(record.read_text())
                self.assertEqual(result["returncode"], code)
                self.assertEqual(result["exitSignal"], -code if code < 0 else None)
                self.assertEqual(result["groupRemaining"], remaining)
                self.assertEqual(result["requested"], first is None)
                if first is not None:
                    proc.terminate.assert_not_called()
                    self.assertIsNone(result["requestMonotonicNs"])

    def test_timeout_fails_even_if_cleanup_wait_returns_zero(self):
        for late, code in [(None, -9), (None, 0), (0, 0)]:
            with self.subTest(late=late, code=code), tempfile.TemporaryDirectory() as tmp:
                proc = Mock(pid=73, returncode=None)
                proc.poll.side_effect = [None, late]
                proc.wait.side_effect = [subprocess.TimeoutExpired("node", 5), code]
                record = Path(tmp) / "receiver-exit.json"
                with patch("palw_isolated_peer_history.os.killpg", side_effect=ProcessLookupError), \
                     patch("palw_isolated_peer_history.time.monotonic_ns", side_effect=[10, 20, 30, 40, 50]):
                    with self.assertRaisesRegex(ValueError, "node shutdown failed"):
                        stop_owned(proc, record, timeout=5)
                self.assertEqual(proc.wait.call_args_list, [call(timeout=5), call(timeout=KILL_WAIT)])
                result = json.loads(record.read_text())
                self.assertTrue(result["timedOut"])
                self.assertEqual(result["timeoutMonotonicNs"], 30)
                self.assertEqual(result["forced"], late is None)
                self.assertEqual(result["exitSignal"], 9 if code == -9 else None)
                if late is None:
                    proc.kill.assert_called_once_with()
                    self.assertEqual(result["killRequestedMonotonicNs"], 40)
                    self.assertEqual(result["waitCompletedMonotonicNs"], 50)
                else:
                    proc.kill.assert_not_called()
                    self.assertIsNone(result["killRequestedMonotonicNs"])
                    self.assertEqual(result["waitCompletedMonotonicNs"], 40)

    def test_unreaped_child_leaves_incomplete_evidence(self):
        with tempfile.TemporaryDirectory() as tmp:
            proc = Mock(pid=73, returncode=None)
            proc.poll.return_value = None
            proc.wait.side_effect = subprocess.TimeoutExpired("node", 5)
            record = Path(tmp) / "receiver-exit.json"
            with self.assertRaises(subprocess.TimeoutExpired):
                stop_owned(proc, record, timeout=5)
            result = json.loads(record.read_text())
            self.assertTrue(result["forced"] and result["killWaitTimedOut"])
            for field in ("waitCompletedMonotonicNs", "returncode", "groupRemaining"):
                self.assertIsNone(result[field])

    def test_same_database_required_at_shutdown_and_before_reopen(self):
        with tempfile.TemporaryDirectory() as tmp:
            app = Path(tmp) / "receiver"
            db = app / "misaka-testnet-12/datadir"
            db.mkdir(parents=True)
            identity = db_identity(app)
            with patch("palw_isolated_peer_history.subprocess.Popen") as spawn, \
                 patch("palw_isolated_peer_history.os.killpg", side_effect=ProcessLookupError):
                proc = spawn.return_value
                proc.pid, proc.returncode = 73, None
                proc.poll.return_value = None
                proc.wait.return_value = 0
                for label in ("receiver", "reopened"):
                    with ExitStack() as stack:
                        start(stack, "node", app, 1, 2, [], False, label=label, expected_db=identity)
                    self.assertEqual(spawn.call_args.kwargs["stdin"], subprocess.DEVNULL)
                    self.assertNotIn("--yes", spawn.call_args.args[0])
                    self.assertNotIn("--reset-db", spawn.call_args.args[0])
                    evidence = json.loads((app.parent / (label + "-exit.json")).read_text())
                    self.assertEqual(evidence["dbBefore"], identity)
                    self.assertEqual(evidence["dbAfter"], identity)
                with self.assertRaisesRegex(ValueError, "identity changed during"), ExitStack() as stack:
                    start(stack, "node", app, 1, 2, [], False, label="replaced", expected_db=identity)
                    db.rename(db.with_name("original"))
                    db.mkdir()
                with self.assertRaisesRegex(ValueError, "identity changed before"), ExitStack() as stack:
                    start(stack, "node", app, 1, 2, [], False, label="wrong", expected_db=identity)
                db.rmdir()
                db.symlink_to(db.with_name("original"), target_is_directory=True)
                with self.assertRaisesRegex(ValueError, "not a real directory"), ExitStack() as stack:
                    start(stack, "node", app, 1, 2, [], False, label="link", expected_db=identity)
                self.assertEqual(spawn.call_count, 3)

    def test_same_directory_cannot_hide_a_changed_or_unstable_import_generation(self):
        status = dict(importSessionAvailable=True, pruningImportStable=True,
                      importSessionPhase="legacy-stable", importSessionEpoch=0)
        with patch("palw_isolated_peer_history.rpc", return_value=status):
            self.assertEqual(receiver_epoch(42922, expected=0), 0)
            status.update(importSessionPhase="idle", importSessionEpoch=1)
            with self.assertRaisesRegex(ValueError, "generation differs"):
                receiver_epoch(42922, expected=0)
            self.assertEqual(receiver_epoch(42922, expected=1), 1)
            for field, value in (("importSessionAvailable", False), ("pruningImportStable", False),
                                 ("importSessionPhase", "utxo-stream"), ("importSessionEpoch", True),
                                 ("importSessionPhase", "legacy-stable"), ("importSessionEpoch", 0),
                                 ("importSessionEpoch", 2**64)):
                with self.subTest(field=field), patch.dict(status, {field: value}):
                    with self.assertRaisesRegex(ValueError, "unstable receiver"):
                        receiver_epoch(42922, expected=1)

    def test_requires_live_removal_of_original_selected_block(self):
        client = Mock(buf=b"frames")
        events = [
            {"removedChainBlockHashes": [], "addedChainBlockHashes": ["x"]},
            {"removedChainBlockHashes": ["x", "original"], "addedChainBlockHashes": ["canonical"]},
        ]
        client._recv_frame.side_effect = [
            (1, json.dumps({"method": "virtualChainChangedNotification", "params": {"VirtualChainChanged": e}}).encode())
            for e in events
        ]
        with tempfile.TemporaryDirectory() as tmp, patch("palw_isolated_peer_history.shutil.disk_usage", return_value=Mock(free=2*RESERVE)):
            root = Path(tmp)
            observe_removal(client, "original", [], root, time.monotonic()+5)
            self.assertEqual(json.loads((root/"observed-removal.json").read_text()), events[1])

    def test_disconnected_subscription_cannot_pass(self):
        client = Mock(buf=b"frame")
        client._recv_frame.return_value = 8, b""
        with tempfile.TemporaryDirectory() as tmp, patch("palw_isolated_peer_history.shutil.disk_usage", return_value=Mock(free=2*RESERVE)):
            root = Path(tmp)
            with self.assertRaisesRegex(ValueError, "subscription closed"):
                observe_removal(client, "original", [], root, time.monotonic()+5)
            self.assertFalse((root/"observed-removal.json").exists())
