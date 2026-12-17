import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from testnet12_ibd_transfer import audit_transfer, check_shutdown, stopped_prefix


class Transfer(unittest.TestCase):
    def test_candidate_cannot_silently_reuse_old_page_receipt(self):
        from testnet12_ibd_transfer import RC1, TRACED, verify_candidate, verify_page_evidence

        node = dict(sourceCommit=TRACED, profileSha256="pinned")
        cfg = dict(copyMode="overlay", candidateNode=node, helperCommit=TRACED)
        verify_candidate(cfg, "pinned")
        verify_candidate(dict(cfg, candidateNode=dict(node, sourceCommit=RC1), helperCommit=RC1), "pinned")
        for bad in (dict(cfg, helperCommit=RC1), dict(cfg, copyMode="copy"),
                    dict(cfg, candidateNode=dict(node, profileSha256="other")),
                    dict(cfg, helperCommit="0"*40, candidateNode=dict(node, sourceCommit="0"*40))):
            with self.assertRaises(ValueError):
                verify_candidate(bad, "pinned")
        verify_page_evidence(RC1, dict(transfer={}))
        verify_page_evidence(TRACED, dict(transfer=dict(decodedPagesMatched=True)))
        for receipt in ({}, dict(decodedPagesMatched=1), dict(decodedPagesMatched=False)):
            with self.assertRaises(ValueError):
                verify_page_evidence(TRACED, dict(transfer=receipt))

    def test_integrated_candidate_requires_receiver_pages(self):
        from testnet12_ibd_transfer import verify_candidate, verify_page_evidence

        commit = "72c77186e8f480af0c6e9c7693d5e3830a9fc9e5"
        node = dict(sourceCommit=commit, profileSha256="pinned")
        cfg = dict(copyMode="overlay", candidateNode=node, helperCommit=commit)
        verify_candidate(cfg, "pinned")
        verify_page_evidence(commit, dict(transfer=dict(decodedPagesMatched=True)))
        for receipt in ({}, dict(decodedPagesMatched=1), dict(decodedPagesMatched=False)):
            with self.assertRaises(ValueError):
                verify_page_evidence(commit, dict(transfer=receipt))
        with self.assertRaises(ValueError):
            verify_page_evidence("0" * 40, dict(transfer=dict(decodedPagesMatched=True)))

    def test_release_candidate_requires_its_own_helper_and_decoded_pages(self):
        from testnet12_ibd_transfer import PREVIOUS, verify_candidate, verify_page_evidence

        commit = "846fca09e88e2e9de623207d595047a1b255fb17"
        node = dict(sourceCommit=commit, profileSha256="pinned")
        cfg = dict(copyMode="overlay", candidateNode=node, helperCommit=commit)
        verify_candidate(cfg, "pinned")
        for change in (dict(helperCommit=PREVIOUS), dict(copyMode="copy"),
                       dict(candidateNode=dict(node, profileSha256="other"))):
            with self.assertRaises(ValueError):
                verify_candidate(dict(cfg, **change), "pinned")
        verify_page_evidence(commit, dict(transfer=dict(decodedPagesMatched=True)))
        for receipt in ({}, dict(decodedPagesMatched=1), dict(decodedPagesMatched=False)):
            with self.assertRaises(ValueError):
                verify_page_evidence(commit, dict(transfer=receipt))

    def test_current_transfer_requires_matching_helper_and_receiver_pages(self):
        import testnet12_ibd_transfer as transfer

        commit = "7ad4e4638f3aba175d4fbdded8594f1297669093"
        self.assertEqual(transfer.INTEGRATED, commit)
        node = dict(sourceCommit=commit, profileSha256="profile")
        cfg = dict(candidateNode=node, helperCommit=commit, copyMode="overlay")
        transfer.verify_candidate(cfg, "profile")
        for helper in (transfer.BASELINE, transfer.PREVIOUS, transfer.RC1):
            with self.assertRaises(ValueError):
                transfer.verify_candidate(dict(cfg, helperCommit=helper), "profile")
        for value in (None, 1, False):
            with self.assertRaises(ValueError):
                transfer.verify_page_evidence(commit, dict(transfer=dict(decodedPagesMatched=value)))
        transfer.verify_page_evidence(commit, dict(transfer=dict(decodedPagesMatched=True)))

    def test_local_shutdown_only_after_stop(self):
        peer = b"IBD with peer 127.0.0.1:42911 completed with error: peer connection is closed\n"
        warning = b"IBD with headers proof from 127.0.0.1:42911 was unsuccessful (peer connection is closed)\n"
        check_shutdown(warning + peer, True)
        check_shutdown(b"", False)
        for event in (peer*2, peer + warning, peer.replace(b"42911", b"42912"), warning*2,
                      peer.replace(b"peer connection is closed", b"bad block"),
                      warning.replace(b"peer connection is closed", b"timeout")):
            with self.assertRaises(ValueError):
                check_shutdown(event, True)
        with self.assertRaises(ValueError):
            check_shutdown(peer, False)

    def test_stopped_prefix_bound_to_receipt_and_clean_exit(self):
        import test_testnet12_ibd_leases
        fixture = test_testnet12_ibd_leases.IbdLeases()
        fixture.setUp()
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "receiver.log"
            prefix = b"".join(fixture.lines[:-1])
            stop = dict(pid=11, dbBefore=[1, 2], dbAfter=[1, 2], returncode=0, requested=True, exitSignal=None,
                        forced=False, timedOut=False, groupRemaining=False, killWaitTimedOut=False,
                        preStopLogBytes=len(prefix), requestMonotonicNs=1, waitStartedMonotonicNs=2,
                        waitCompletedMonotonicNs=3)

            def read(tail=b"", **changes):
                path.write_bytes(prefix + tail + fixture.lines[-1])
                (path.parent / "receiver-exit.json").write_text(json.dumps(dict(stop, **changes)))
                return stopped_prefix(path)

            self.assertEqual(read()[0], prefix.decode())
            for change in (dict(preStopLogBytes=len(prefix)-1), dict(dbAfter=[1, 3]), dict(pid=True),
                           dict(forced=True), dict(waitCompletedMonotonicNs=1)):
                with self.assertRaises(ValueError):
                    read(**change)
            for message in (b"transport capacity unavailable", b"local transport byte capacity unavailable: refused"):
                failure = b"flow error: " + message + b"\n"
                for boundary in (len(prefix), len(prefix) + len(failure)):
                    with self.subTest(message=message, boundary=boundary), self.assertRaisesRegex(ValueError, "node failure"):
                        read(failure, preStopLogBytes=boundary)
            for late in (b"Committed staging consensus\n", b"IBD started with peer localhost\n",
                         b"event=proof_page_decoded stream=9\n", b"panicked at node\n"):
                with self.assertRaises(ValueError):
                    read(late)

    def test_pre_stop_peer_and_strict_legacy_limit(self):
        import test_testnet12_ibd_trace
        fixture = test_testnet12_ibd_trace.IbdTrace()
        fixture.setUp()
        source = ("Registering p2p flows for peer 127.0.0.1:39996 for protocol version 108\n"
                  "P2P Connected to incoming peer 127.0.0.1:39996 (inbound: 1)\n" + fixture.paged + "\n")
        receiver = ("Registering p2p flows for peer 127.0.0.1:42911 for protocol version 108\n"
                    "P2P Connected to outgoing peer 127.0.0.1:42911 (outbound: 1)\n"
                    "IBD started with peer 127.0.0.1:42911\n" + fixture.receiver.replace("localhost", "127.0.0.1:42911")
                    + "IBD: Processed 1015 block headers (1%)\n")
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / "receiver.log"

            def check(rx=receiver, tail=b"", sid=1, wait=3):
                log.write_bytes(rx.encode() + tail)
                stops = [(source, b"", dict(pid=sid, dbBefore=[1, 1], requestMonotonicNs=4), {}),
                         (rx, tail, dict(pid=2, dbBefore=[1, 2], waitCompletedMonotonicNs=wait),
                          dict(preStopLogBytes=len(rx)))]
                with patch("testnet12_ibd_transfer.stopped_prefix", side_effect=stops):
                    return audit_transfer(log.parent / "source.log", log)

            result = check()
            self.assertFalse(result["exceedsLegacyLimit"] or result["fullSyncVerified"] or result["publicJoinVerified"])
            self.assertEqual(result["transfer"]["pages"], 2)
            for size in ((320 << 20)-1, 320 << 20, (320 << 20)+1):
                with patch("testnet12_ibd_transfer.inspect", return_value=dict(legacyOrdinaryMinBytes=size)):
                    self.assertEqual(check()["exceedsLegacyLimit"], size > 320 << 20)
            for bad in (dict(rx=receiver.replace("42911", "42912")), dict(tail=b"IBD: Processed 1 block bodies (1%)\n"),
                        dict(rx=receiver + "IBD with peer 127.0.0.1:42911 completed with error: peer connection is closed\n"),
                        dict(sid=2), dict(wait=5)):
                with self.assertRaises(ValueError):
                    check(**bad)

    def test_two_owned_nodes_no_retry_or_database_copy(self):
        from contextlib import ExitStack
        from unittest.mock import Mock
        import palw_isolated_peer_history as peer
        import testnet12_offline_db_migration as migration
        import testnet12_ibd_transfer as transfer

        with tempfile.TemporaryDirectory() as tmp, ExitStack() as mocks:
            root = Path(tmp)
            (root / "source.log").touch()
            cfg = dict(backup="/sealed", backupManifestSha256="abc", genesis="g", startupTimeoutSeconds=30,
                       shutdownTimeoutSeconds=60, checkpoint=dict(block="b", parentStateRoot="r"),
                       candidateNode=dict(path="/node", profile="/profile", sourceCommit=transfer.INTEGRATED, sha256="n",
                                          profileSha256="p", params="params", schedule="s"))
            pin = dict(block="b", parentState="r", params="params", schedule="s", genesis="g")
            for name, result in dict(prepare_process_limits=None, isolated={}, overlay_copy=(root/"app", dict(bytes=42)),
                                     verify_tree=42, read={}, sha="abc", check_space=None, active_db_used=None).items():
                mocks.enter_context(patch.object(migration, name, return_value=result))
            for name in ("await_sink", "check_source_adoption", "db_identity"):
                mocks.enter_context(patch.object(peer, name))
            copy = mocks.enter_context(patch.object(peer, "copy_database"))
            mocks.enter_context(patch.object(peer, "pinned", return_value=pin))
            budget = mocks.enter_context(patch.object(transfer, "check_budget"))
            mocks.enter_context(patch.object(transfer.os, "statvfs", return_value=Mock(f_flag=1)))
            mocks.enter_context(patch.object(Path, "is_mount", return_value=True))
            closed = []

            def start(owner, *args, label, **kwargs):
                owner.callback(closed.append, label)
                return Mock(pid=dict(source=9, receiver=10)[label], poll=Mock(return_value=None))

            def interrupt(root, procs, owner, deadline, *, guard):
                guard()
                self.assertEqual([p.pid for p in procs], [10, 9])
                owner.close()
                self.assertEqual(closed, ["receiver"])
                return dict(headers=100, daaPercent=1)

            def audit(*args):
                self.assertEqual(closed, ["receiver", "source"])
                return dict(sender=dict(pid=9), receiver=dict(pid=10), headers=100, daaPercent=1,
                            transfer=dict(decodedPagesMatched=True))

            mocks.enter_context(patch.object(transfer, "audit_transfer", side_effect=audit))
            spawn = mocks.enter_context(patch.object(peer, "start", side_effect=start))
            mocks.enter_context(patch.object(peer, "interrupt_headers", side_effect=interrupt))
            report = transfer.exercise(root, cfg, [], 7)
            self.assertEqual(report["pin"], pin)
            self.assertEqual(spawn.call_count, 2)
            self.assertEqual(budget.call_count, 5)
            self.assertEqual(budget.call_args_list[0].kwargs, dict(starting=True))
            copy.assert_called_once_with(None, root / "receiver")
            self.assertEqual([(x.args[6], "--yes" in x.args[5]) for x in spawn.call_args_list],
                             [(True, False), (False, False)])
            self.assertFalse((root / "verified.json").exists())

    def test_preserve_host_reserve_at_start_and_during_transfer(self):
        import testnet12_offline_db_migration as migration
        from testnet12_ibd_transfer import check_budget

        with patch.object(migration, "check_space", return_value=64 << 30) as space, patch.object(Path, "read_text") as mem:
            for start, gib in ((True, 16), (False, 6)):
                mem.return_value = f"MemAvailable: {gib << 20} kB"
                check_budget(Path("."), {}, starting=start)
                mem.return_value = f"MemAvailable: {(gib << 20)-1} kB"
                with self.assertRaisesRegex(ValueError, "reserve"):
                    check_budget(Path("."), {}, starting=start)
            mem.return_value = "MemAvailable: 33554432 kB"
            space.return_value -= 1
            with self.assertRaisesRegex(ValueError, "reserve"):
                check_budget(Path("."), {})

    def test_waits_stop_at_resource_threshold(self):
        from time import monotonic
        import palw_isolated_peer_history as peers

        def stop():
            raise ValueError("insufficient reserve")

        with tempfile.TemporaryDirectory() as tmp, patch.object(peers, "rpc") as rpc:
            root = Path(tmp)
            (root / "receiver.log").touch()
            with self.assertRaisesRegex(ValueError, "insufficient reserve"):
                peers.await_sink([], 42912, root, monotonic()+3, guard=stop)
            with self.assertRaisesRegex(ValueError, "insufficient reserve"):
                peers.interrupt_headers(root, [], None, monotonic()+3, guard=stop)
            rpc.assert_not_called()
