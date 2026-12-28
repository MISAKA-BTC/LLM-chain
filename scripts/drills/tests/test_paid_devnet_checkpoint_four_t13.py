"""Offline archival startup and restart checks with synthetic node responses."""
from contextlib import ExitStack, redirect_stderr, redirect_stdout
from io import StringIO
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import MagicMock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_devnet_checkpoint_four as probe


def storage(**changes):
    doc = dict(version=1, kind="palwPrunedStorage", isArchival=True, utxoIndex=True, pruningPoint="genesis")
    doc.update(changes)
    return dict(available=True, found=True, viewJson=json.dumps(doc))


class ArchivalCheckpoint(unittest.TestCase):
    def test_economics_digest(self):
        release = Path(probe.__file__).resolve().parents[2] / "misaka/apps/dnsseeder/tests/t12-24618.json"
        self.assertEqual(probe.digest(release), probe.RELEASE_PROFILE_SHA256)

    def test_requires_native_archival_report(self):
        peer = MagicMock()
        for response in (dict(storage(), found=False), dict(storage(), available=False),
                         storage(isArchival=False), storage(isArchival=1), storage(version=True),
                         storage(utxoIndex=False), storage(kind="other"), storage(pruningPoint="advanced")):
            peer.call.return_value = response
            with self.subTest(response=response), self.assertRaises(ValueError):
                probe.archival_observation(peer, "genesis")

    def test_mixed_storage_rechecks_actual_pruned_mode(self):
        peer = MagicMock()
        peer.call.return_value = storage(isArchival=False)
        self.assertFalse(probe.storage_observation(peer, "genesis", False)["isArchival"])
        for bad in (storage(), storage(isArchival=0), storage(isArchival=False, utxoIndex=False)):
            peer.call.return_value = bad
            with self.assertRaises(ValueError):
                probe.storage_observation(peer, "genesis", False)

    def test_all_archival_never_copies_previous_db(self):
        argv = ["probe", "--node", "node", "--cli", "cli", "--commit", "a"*40, "--directory", "trial",
                "--all-archival", "--reopen-falcon", "old"]
        with patch.object(sys, "argv", argv), redirect_stderr(StringIO()), self.assertRaises(SystemExit) as error:
            probe.main()
        self.assertEqual(error.exception.code, 2)

    def test_four_physical_databases_are_required(self):
        with TemporaryDirectory() as base:
            stores = [Path(base) / f"node-{i}" for i in range(1, 5)]
            files = []
            for i, store in enumerate(stores):
                path = store / "db/misaka-devnet-1/datadir/consensus/consensus-001/IDENTITY"
                path.parent.mkdir(parents=True)
                path.write_bytes(bytes([i]))
                files.append(path)
            rows = probe.archival_stores(stores)
            self.assertEqual(len(set(r["identitySha256"] for r in rows)), 4)
            for invalid in (b"", b"x"*257, files[0].read_bytes()):
                files[-1].write_bytes(invalid)
                with self.assertRaises(ValueError):
                    probe.archival_stores(stores)
            files[-1].unlink()
            files[-1].symlink_to(files[0])
            with self.assertRaises(ValueError):
                probe.archival_stores(stores)

    def test_fresh_output_has_no_clock_alias(self):
        with TemporaryDirectory() as temp:
            parent = Path(temp)
            (parent / "next").mkdir()
            self.assertEqual(probe.new_output(parent / "next/../fresh"), parent.resolve() / "fresh")
            (parent / "fresh").symlink_to(parent / "absent")
            with self.assertRaises(ValueError):
                probe.new_output(parent / "fresh")

    def test_candidate_and_empty_ledger_are_required(self):
        from devnet_verification import create
        with TemporaryDirectory() as temp:
            plan = Path(temp) / "plan.json"
            data = create("local-eight")
            data["profile"] = "LLMarket " + "a"*40
            for row in data["cases"]:
                row["plan"] = row["criterion"]
            plan.write_text(json.dumps(data))
            self.assertEqual(probe.fresh_eight_plan(plan, "a"*40)["nodes"], 8)
            with self.assertRaises(ValueError):
                probe.fresh_eight_plan(plan, "b"*40)
            data["cases"][0].update(status="BLOCKED", result="missing", next="retry")
            plan.write_text(json.dumps(data))
            with self.assertRaises(ValueError):
                probe.fresh_eight_plan(plan, "a"*40)

    def test_fresh_starts_and_reopens(self):
        for archival, count in ((False, 4), (True, 4), (False, 8)):
            with self.subTest(archival=archival), ExitStack() as stack:
                home = Path(stack.enter_context(TemporaryDirectory())) / "trial"
                commit = "a"*40
                argv = ["probe", "--node", __file__, "--cli", __file__, "--commit", commit,
                        "--directory", str(home)] + (["--all-archival"] if archival else [])
                if count == 8:
                    argv += ["--eight-plan", "plan.json"]
                    stack.enter_context(patch.object(probe, "fresh_eight_plan", return_value=dict(nodes=8)))
                stack.enter_context(patch.object(sys, "argv", argv))
                for module, name in ((probe, "space"), (probe.socket, "socket"), (probe.signal, "signal"),
                                     (probe.os, "umask"), (probe.secrets, "token_hex")):
                    stack.enter_context(patch.object(module, name, return_value=MagicMock() if name == "socket" else ""))
                stack.enter_context(patch.object(probe, "digest", return_value=probe.RELEASE_PROFILE_SHA256))
                stack.enter_context(patch.object(probe, "prepare", return_value="pin"))
                stack.enter_context(patch.object(Path, "read_bytes", return_value=b""))
                manifest = dict(network="devnet-1", manifestSha256="pin", genesis="genesis",
                                build=dict(privateIntegrationConfig=True, sourceCommit=commit),
                                consensusParamsId="params", consensusScheduleId="schedule")
                stack.enter_context(patch.object(probe.subprocess, "check_output", side_effect=[
                    commit, json.dumps(manifest), '{"address":"misakadev:synthetic"}']))
                launches = stack.enter_context(patch.object(probe.subprocess, "Popen"))
                launches.return_value.poll.return_value = None
                launches.return_value.returncode = 0

                def rpc(host, port, timeout):
                    i = (port - 41251) // 10
                    replies = dict(getInfo=dict(p2pId=str(i), isUtxoIndexed=True, isSynced=True),
                                   getPalwNodeStatus=dict(manifest, genesisHash="genesis"), addPeer=None,
                                   getConnectedPeerInfo=dict(peerInfo=[dict(id=str(j)) for j in ([0] if i else range(1, count))]),
                                   getBlockDagInfo=dict(sink="tip"))
                    if archival or count == 8:
                        replies["getPalwFenceSchedule"] = storage(isArchival=archival or i % 2 == 0)
                    peer = MagicMock()
                    peer.call.side_effect = lambda method, *_: replies[method]
                    return peer

                stack.enter_context(patch.object(probe, "WsRpc", side_effect=rpc))
                stack.enter_context(patch.object(probe, "checkpoint", side_effect=lambda *_:
                    dict(checkpoint={}, money={}, carriage={}, nodes=[dict(peer=str(i)) for i in range(count)])))
                stack.enter_context(patch.object(probe, "node_stack_prefix", return_value=["stack-launcher"]))
                stack.enter_context(patch.object(probe, "archival_stores", return_value=[{} for _ in range(4)]))
                stack.enter_context(patch.object(probe, "independent_stores",
                                                  return_value=[dict(identitySha256=str(i)) for i in range(count)]))
                output = stack.enter_context(redirect_stdout(StringIO()))
                probe.main()
                commands = [call.args[0] for call in launches.call_args_list]
                self.assertTrue(all(a[0] == "stack-launcher" for a in commands))
                self.assertEqual([a.count("--archival") for a in commands],
                                 [1]*8 if archival else ([1, 0]*8 if count == 8 else [1, 0, 1, 0, 1, 1, 0]))
                self.assertEqual(sum(s.startswith("--palw-heartbeat-miner-address=")
                                     for a in commands for s in a), 1)
                report = json.loads(output.getvalue())
                self.assertEqual("reopenedStorage" in report, archival)
                if count == 8:
                    self.assertEqual(report["isolatedStartup"]["nodes"], 8)
                    self.assertEqual([r["storage"]["isArchival"] for r in report["mixedStorage"]], [True,False]*4)
                    self.assertEqual([r["identitySha256"] for r in report["mixedStorage"]], list(map(str, range(8))))
                    for i in range(count):
                        self.assertEqual(sum(f"--appdir={home.resolve()}/node-{i+1}/db" in a for a in commands), 2)
                if archival:
                    for i in range(4):
                        self.assertEqual(sum(f"--appdir={home.resolve()}/node-{i+1}/db" in a for a in commands), 2)
                    self.assertEqual([r["node"] for r in report["reopenedStorage"]], [1, 2, 3, 4])
                    for name in ("heartbeat", "stopped-mining", "reopened"):
                        rows = json.loads((home / f"{name}.json").read_text())
                        self.assertEqual([r["storage"]["isArchival"] for r in rows], [True]*4)


if __name__ == "__main__":
    unittest.main()
