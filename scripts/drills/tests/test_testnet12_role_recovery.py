import io
import json
import signal
import subprocess
import tempfile
import sys
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, call, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import testnet12_role_recovery as recovery


class RoleRecovery(unittest.TestCase):
    def test_compare_requires_stable_import_and_unique_events_before_publishing_claims(self):
        check = recovery.Recovery.__new__(recovery.Recovery)
        check.profile = dict(genesis="genesis")
        check.plan = dict(missingEvents=[], availableEvents={"duty": "digest"})
        check.originals, check.final_observations = [], [{}]
        check.c = Mock()
        event = dict(event="duty", referenceSha256="digest")
        tip = dict(block="tip", palwCommitment="root")
        stable = dict(importSessionEpoch=1, importSessionPhase="idle",
                      pruningImportStable=True, importSessionAvailable=True)
        legacy = dict(stable, importSessionEpoch=0, importSessionPhase="legacy-stable")

        def compare(directory, before, after, events, last_tip):
            node = SimpleNamespace(log=Path(directory) / "node.log", rpc=Mock(), ports={"json": 1},
                                   peer="peer", tip=Mock(side_effect=[tip, last_tip]))
            statuses = iter((before, after))
            node.rpc.call.side_effect = lambda method: (next(statuses) if method == "getPalwNodeStatus"
                                                        else dict(isSynced=False))
            check.c.compare.return_value = dict(peer="peer", archival=False, missingEvents=[], observed=events,
                                                status="MATCHED_AVAILABLE_CHECKPOINTS_ONLY")
            with patch.object(recovery, "final_record", return_value=dict(claim="claim")):
                check.compare(node, "restart", False)

        invalid = [dict(stable, **patches) for patches in (
            dict(importSessionAvailable=False), dict(pruningImportStable=False), dict(pruningImportStable=1),
            dict(importSessionPhase="importing"), dict(importSessionPhase="legacy-stable"),
            dict(importSessionEpoch=True), dict(importSessionEpoch=1.0), dict(importSessionEpoch=0),
            dict(importSessionEpoch=-1), dict(importSessionEpoch=2**64))]
        cases = [(stable, stable, [event, event], tip, None),
                 (stable, stable, [dict(event, referenceSha256="wrong"), event], tip, None),
                 (stable, legacy, [event], tip, None),
                 (stable, stable, [event], dict(tip, block="another"), None),
                 (stable, stable, [event], tip, "previous claims")]
        for status in invalid:
            cases.extend([(status, stable, [event], tip, None), (stable, status, [event], tip, None)])
        for i, (before, after, events, last, previous) in enumerate(cases):
            with self.subTest(case=i), tempfile.TemporaryDirectory() as tmp:
                check.expected, check.expected_claims = None, previous
                with self.assertRaises(RuntimeError):
                    compare(tmp, before, after, events, last)
                self.assertEqual(list(Path(tmp).iterdir()), [])
                self.assertIsNone(check.expected)
                self.assertEqual(check.expected_claims, previous)

        check.expected = check.expected_claims = None
        for status in (legacy, stable):
            with self.subTest(status=status), tempfile.TemporaryDirectory() as tmp:
                compare(tmp, status, status, [event], tip)
                self.assertEqual(check.expected, tip)
                saved = json.loads((Path(tmp) / "node.claims.json").read_text())
                self.assertEqual(json.loads(check.expected_claims), saved["claims"])
                summary = json.loads((Path(tmp) / "node.json").read_text())
                self.assertEqual(summary["importEpoch"], status["importSessionEpoch"])
                self.assertIs(summary["isSynced"], False)

    def test_candidate_preview_remains_one_plan_without_starting_a_node(self):
        plan = dict(capacityGate="MEETS_SUPPLIED_BOUND", missingEvents=[])
        control = SimpleNamespace(prepare=Mock(return_value=plan))
        check = Mock(binary="/candidate", review={"tools": {"node": {"path": "/original"}}})
        with tempfile.TemporaryDirectory() as out:
            argv = ["recover", "--control-dir", out, "--destination", out, "--additional-growth-bytes", "1",
                    "--candidate-node", "/candidate", "--candidate-sha256", "b" * 64]
            with (patch.object(sys, "argv", argv), patch.object(recovery.os, "umask"),
                  patch.object(recovery, "load_controls", return_value=(control, None)),
                  patch.object(recovery, "Recovery", return_value=check),
                  patch.object(sys, "stdout", io.StringIO()) as stdout, patch.object(sys, "stderr", io.StringIO()) as stderr):
                self.assertEqual(recovery.main(), 0)
                self.assertEqual(json.loads(stdout.getvalue()), plan)
                self.assertEqual(json.loads(stderr.getvalue())["candidate"]["sha256"], "b" * 64)
                check.run.assert_not_called()

    def test_historical_final_requires_the_original_marker_and_selected_parent(self):
        h = lambda n: bytes([n]) * 64
        observed = dict(sink=h(1).hex(), stateRoot=h(2).hex(), claim=h(3).hex(), approvalBlock=h(4).hex(),
                        originalBlock=h(5).hex(), finalDaa=12, finalMarker=h(6).hex(), actor=h(8).hex(), outcome="public_final", genesis=h(12).hex())
        headers = {h(1).hex(): dict(daa=13, parent=h(7).hex(), palwCommitment=h(2).hex(), blue=17),
                   h(7).hex(): dict(daa=12, blue=16), h(4).hex(): dict(blue=15, daa=11), h(5).hex(): dict(blue=14)}
        receipt = recovery.struct.pack("<64s64s64s64s64sI64sQ", h(3), h(4), h(8), h(9), h(10), 0, h(11), 12)
        rows = {b"FOW1G14F" + h(6): receipt}
        c = SimpleNamespace(selected=lambda rpc, block: headers[block], read_committed_court_rows=lambda rpc, cp: rows)
        self.assertEqual(recovery.final_record(c, None, observed)["actor"], h(8).hex())
        for change in (dict(actor=h(9).hex()), dict(stateRoot=h(9).hex()), dict(claim=h(9).hex()), dict(finalDaa=13),
                       dict(approvalBlock=h(9).hex()), dict(finalMarker=h(8).hex())):
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                recovery.final_record(c, None, dict(observed, **change))
        rows[b"FOW1G14F" + h(6)] += b"x"
        with self.assertRaises(RuntimeError):
            recovery.final_record(c, None, observed)

    def test_original_expiry_requires_matching_window_and_no_award(self):
        claim, block = b"a" * 64, b"b" * 64
        header = dict(blue=9, parent=block.hex(), palwCommitment="c" * 128)
        original = dict(sink="d" * 128, selectedParent=block.hex(), originalBlock=block.hex(),
                        stateRoot=header["palwCommitment"], deadline=21, slot=0, claim=claim.hex())
        source = {b"R" + claim: recovery.struct.pack("<64sQ", block, 21), b"FOW1G14A" + claim: block}
        control = SimpleNamespace(selected=lambda rpc, key: header if key == original["sink"] else dict(blue=8),
                                  read_committed_court_rows=lambda rpc, cp: source)
        receipt = recovery.struct.pack("<64sQQ", b"x" * 64, 36, 500)
        self.assertIsNone(recovery.original_record(control, None, original, {})["expired"])
        rows = {b"G14AXRD5" + claim: receipt}
        with self.assertRaises(RuntimeError):
            recovery.original_record(control, None, original, rows)
        rows[b"G14AWNW5" + claim] = receipt[:72]
        result = recovery.original_record(control, None, original, rows)
        self.assertEqual(result["expired"]["releasedRewardBudgetSompi"], "500")
        rows[b"MOE3r" + claim] = b"award"
        with self.assertRaises(RuntimeError):
            recovery.original_record(control, None, original, rows)

    def test_closed_worker_join_without_award_report(self):
        with tempfile.TemporaryDirectory() as tmp:
            runtime = Path(tmp).resolve()
            workers = runtime / "ordinary-workers"
            workers.mkdir()
            manifest = dict(genesis="g", sourceCommit="rev", workerBinary=dict(path="cli", sha256="pin"),
                            workers=[dict(command="follow-paid-claim")] * 2 + [dict(command="mine-paid-series")])
            (workers / "manifest.json").write_text(json.dumps(manifest))
            for i in range(3):
                launch = dict(index=i, sourceCommit="rev", executable="cli", binarySha256="pin")
                (workers / f"worker-{i}-started.json").write_text(json.dumps(launch))
            common = dict(sink="1"*128, stateRoot="2"*128, claim="3"*128, approvalBlock="4"*128, originalBlock="5"*128)
            replay = dict(common, outcome="g14_approved", actor="6"*128)
            final = dict(common, outcome="public_final", finalMarker="7"*128, finalDaa=12)
            (workers / "worker-0.stdout").write_text(json.dumps(replay))
            out = workers / "worker-1.stdout"
            out.write_text(json.dumps(final))
            first = dict(common, outcome="original_included", selectedParent="5"*128, deadline=11, slot=0)
            second = dict(first, slot=1, claim="8"*128, originalBlock="9"*128)
            (workers / "worker-2.stdout").write_text(json.dumps(first) + "\n" + json.dumps(second))
            originals, rows, pins = recovery.observed_finals(runtime, "g", "rev")
            self.assertEqual(len(pins), 7)
            self.assertEqual(originals, [first, second])
            self.assertEqual(rows, [dict(final, actor=replay["actor"])])
            with self.assertRaises(RuntimeError):
                recovery.observed_finals(runtime, "different", "rev")
            for invalid in (dict(final, approvalBlock="8"*128), dict(final, finalDaa=True), {}):
                out.write_text(json.dumps(invalid))
                with self.assertRaises(RuntimeError):
                    recovery.observed_finals(runtime, "g", "rev")

    def test_mac_stack_before_node_launch(self):
        import resource
        ceiling = 65520 * 1024
        with patch.object(recovery.sys, "platform", "darwin"), patch.object(resource, "getrlimit") as get:
            get.side_effect = [(8176 * 1024, ceiling), (ceiling, ceiling), (8192, 8192)]
            prefix = recovery.node_stack_prefix()
            self.assertEqual(prefix[0], "/bin/bash")
            self.assertEqual(recovery.node_stack_prefix(), [])
            with self.assertRaisesRegex(RuntimeError, "ceiling"):
                recovery.node_stack_prefix()

    def test_early_exit_preserves_startup_error_and_records_status(self):
        with tempfile.TemporaryDirectory() as out, patch.object(recovery, "node_stack_prefix", return_value=[]), \
                patch.object(recovery.os, "kill", side_effect=ProcessLookupError), \
                patch.object(recovery.subprocess, "Popen") as start:
            child = start.return_value
            child.poll.return_value = child.returncode = -6
            child.pid = 11
            probe = SimpleNamespace(capacity=Mock(), check_inputs=Mock(), out=Path(out), binary="fixture",
                                    routes=SimpleNamespace(PORT_FLAGS={}, assemble_argv=lambda *args: []),
                                    review=None, clock="offline", origin_ms=1,
                                    c=SimpleNamespace(digest=lambda _: "hash", no_open=Mock()))
            with self.assertRaisesRegex(RuntimeError, "startup failed"):
                with recovery.Recovery.launch(probe, "fixture", Path(out), 0, False):
                    self.fail("dead process became ready")
            record = json.loads((Path(out) / "fixture-exit.json").read_bytes())
            self.assertTrue(record["exitedBeforeStop"])
            self.assertEqual(record["exitCode"], -6)
            child.send_signal.assert_not_called()

            self.assertTrue(record["waitCompleted"])
            self.assertTrue(record["shutdownFailed"])
            self.assertIsNone(record["requestMonotonicNs"])
            self.assertIsNone(record["waitCompletedMonotonicNs"])
            self.assertIsNotNone(record["pidGoneObservedMonotonicNs"])

    def test_real_child_records_signal_wait_and_later_absence_separately(self):
        program = ("import signal,sys; signal.signal(signal.SIGINT,lambda *_:sys.exit(0));"
                   "signal.alarm(10); print('ready',flush=True); signal.pause()")
        with tempfile.TemporaryDirectory() as out, subprocess.Popen(
                [sys.executable, "-c", program], stdout=subprocess.PIPE, start_new_session=True) as child:
            self.assertEqual(child.stdout.readline(), b"ready\n")
            rpc = Mock()
            rpc.call.side_effect = [{"p2pId": "test"}, {"peerInfo": []}, {"sink": "tip"}]
            probe = SimpleNamespace(capacity=Mock(), check_inputs=Mock(), out=Path(out), binary="fixture",
                                    routes=SimpleNamespace(PORT_FLAGS={"json": "json"}, assemble_argv=lambda *args: []),
                                    base=42500, seen=set(), review=None, clock="offline", origin_ms=1,
                                    c=SimpleNamespace(digest=lambda _: "hash", no_open=Mock(), WsRpc=lambda **kw: rpc))
            with (patch.object(recovery, "node_stack_prefix", return_value=[]),
                  patch.object(recovery.socket, "socket"),
                  patch.object(subprocess, "Popen", return_value=child),
                  patch.object(subprocess, "check_output", return_value="n127.0.0.1:42500\n"),
                  recovery.Recovery.launch(probe, "fixture", Path(out), 0, False)):
                self.assertIsNone(child.poll())
            record = json.loads((Path(out) / "fixture-exit.json").read_bytes())
            self.assertEqual((record["pid"], record["exitCode"]), (child.pid, 0))
            self.assertFalse(record["shutdownFailed"] or record["exitedBeforeStop"])
            self.assertTrue(record["waitCompleted"])
            stamps = [record[key] for key in ("requestMonotonicNs", "signalReturnedMonotonicNs",
                                              "waitStartedMonotonicNs", "waitCompletedMonotonicNs",
                                              "pidGoneObservedMonotonicNs")]
            self.assertTrue(all(type(t) is int for t in stamps))
            self.assertEqual(stamps, sorted(stamps))
            self.assertIsNone(record["timeoutMonotonicNs"])
            self.assertIsNone(record["terminateRequestedMonotonicNs"])
            self.assertIsNone(record["killRequestedMonotonicNs"])

    def test_pid_probe_cannot_infer_absence_from_wait_or_permission_denial(self):
        for error in (None, PermissionError):
            evidence = recovery.shutdown_observation()
            child = Mock(pid=17, returncode=0)
            with patch.object(recovery.os, "kill", side_effect=error) as probe:
                recovery.observe_reaped_pid(child, evidence)
                probe.assert_called_once_with(17, 0)
                self.assertIsNone(evidence["pidGoneObservedMonotonicNs"])
                child.returncode = None
                recovery.observe_reaped_pid(child, evidence)
                probe.assert_called_once_with(17, 0)

    def test_shutdown_timeout_stays_failed_even_if_child_eventually_returns_zero(self):
        with tempfile.TemporaryDirectory() as out, patch.object(recovery, "node_stack_prefix", return_value=[]), \
                patch.object(recovery.socket, "socket"), \
                patch.object(recovery.subprocess, "Popen") as start:
            child = start.return_value
            child.poll.return_value = None
            child.pid = 12
            child.returncode = None

            def timeout_then_exit(*, timeout):
                if timeout == 240:
                    raise subprocess.TimeoutExpired("fixture", timeout)
                child.returncode = 0
                return 0

            child.wait.side_effect = timeout_then_exit
            probe = SimpleNamespace(capacity=Mock(), check_inputs=Mock(), out=Path(out), binary="fixture",
                                    routes=SimpleNamespace(PORT_FLAGS={"json": "json"}, assemble_argv=lambda _, __, tail: tail),
                                    base=42500, review=None, clock="offline", origin_ms=1, shutdown_trace=True,
                                    c=SimpleNamespace(digest=lambda _: "hash", no_open=Mock(),
                                                      WsRpc=Mock(side_effect=ValueError("fixture startup"))))
            with patch.object(recovery.os, "kill", side_effect=ProcessLookupError), self.assertRaises(subprocess.TimeoutExpired):
                with recovery.Recovery.launch(probe, "fixture", Path(out), 0, False):
                    self.fail("fixture became ready")
            self.assertEqual(child.wait.call_args_list, [call(timeout=240), call(timeout=30)])
            child.terminate.assert_called_once_with()
            child.kill.assert_not_called()
            self.assertIn("--loglevel=INFO,kaspa_utils::shutdown_trace=debug", start.call_args.args[0])
            record = json.loads((Path(out) / "fixture-exit.json").read_bytes())
            self.assertTrue(record["waitCompleted"])
            self.assertTrue(record["shutdownFailed"])
            self.assertFalse(record["exitedBeforeStop"])
            self.assertGreaterEqual(record["stopToCheckNs"], 0)
            self.assertEqual(record["exitCode"], 0)
            self.assertIsNone(record["waitCompletedMonotonicNs"])
            self.assertIsNone(record["killRequestedMonotonicNs"])
            stamps = [record[key] for key in ("waitStartedMonotonicNs", "timeoutMonotonicNs",
                                              "terminateRequestedMonotonicNs", "terminateReturnedMonotonicNs",
                                              "terminateWaitStartedMonotonicNs", "terminateWaitCompletedMonotonicNs",
                                              "pidGoneObservedMonotonicNs")]
            self.assertEqual(stamps, sorted(stamps))

    def test_second_timeout_preserves_the_original_failure_and_kill_wait(self):
        proc = Mock(returncode=None)
        proc.poll.return_value = None
        proc.wait.side_effect = [subprocess.TimeoutExpired("fixture", 240), subprocess.TimeoutExpired("fixture", 30), -9]
        evidence = recovery.shutdown_observation()
        with self.assertRaises(subprocess.TimeoutExpired) as error:
            recovery.stop(proc, evidence)
        self.assertEqual(error.exception.timeout, 240)
        self.assertEqual(proc.wait.call_args_list, [call(timeout=240), call(timeout=30), call()])
        proc.kill.assert_called_once_with()
        self.assertIsNone(evidence["waitCompletedMonotonicNs"])
        self.assertIsNone(evidence["terminateWaitCompletedMonotonicNs"])
        stamps = [evidence[key] for key in ("terminateWaitStartedMonotonicNs", "terminateTimeoutMonotonicNs",
                                            "killRequestedMonotonicNs", "killReturnedMonotonicNs",
                                            "killWaitStartedMonotonicNs", "killWaitCompletedMonotonicNs")]
        self.assertEqual(stamps, sorted(stamps))

    def test_last_attempt_requires_matching_complete_lines(self):
        peer = "127.0.0.1:40800"
        start = f"IBD started with peer {peer}\n"
        done = f"IBD with peer {peer} completed successfully\n"
        failed = f"IBD with peer {peer} completed with error: retry\n"
        check = lambda *lines: recovery.check_ibd(lines, peer)
        self.assertIsNone(check(start, done, start, failed))
        self.assertIsNone(check(start, done.rstrip()))
        self.assertEqual(check(start, failed, start, done), [start.strip(), done.strip()])
        observed = recovery.ibd_attempt([start, done], peer)
        recovery.verify_closed_ibd([start, done, "shutdown complete\n"], peer, observed)
        for tail in ([start], [start, failed], [start, done], [start.rstrip()]):
            with self.assertRaises(RuntimeError):
                recovery.verify_closed_ibd([start, done, *tail], peer, observed)
        for lines in [(done,), (start, failed, done), (start, done.replace("40800", "40801"))]:
            with self.assertRaises(RuntimeError):
                check(*lines)

    def test_require_only_original_donor(self):
        receiver = SimpleNamespace(rpc=Mock())
        peer = SimpleNamespace(peer="expected")
        row = dict(id=peer.peer, address=dict(ip="127.0.0.1", port=41800))
        for peers in [[row, row], [dict(row, id="other")], [dict(row, address=dict(ip="::1", port=41800))], None]:
            receiver.rpc.call.return_value = dict(peerInfo=peers)
            with self.assertRaises(RuntimeError):
                recovery.adjacency(receiver, peer, 41800)
        receiver.rpc.call.return_value = dict(peerInfo=[row])
        self.assertEqual(recovery.adjacency(receiver, peer, 41800), row)

    def test_exit_zero_before_signal_is_not_a_verified_shutdown(self):
        process = Mock()
        process.poll.return_value = 0
        with self.assertRaises(RuntimeError):
            recovery.stop(process)
        process.send_signal.assert_not_called()
        process.poll.return_value = None
        process.wait.return_value = 0
        self.assertEqual(recovery.stop(process), 0)
        process.send_signal.assert_called_once_with(signal.SIGINT)
