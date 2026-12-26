"""Synthetic cold copies only. No service, mount or network."""
from copy import deepcopy
from hashlib import sha256
import json
from unittest import TestCase
from unittest.mock import Mock, patch

import test_testnet12_mad2_cutover as fixture
import testnet12_mad2_stopped as worker
import testnet12_mad2_stopped_match as check
import testnet12_mad2_transport as transport
from testnet12_mad2_stopped import launch


def sha(s):
    return sha256(s.encode()).hexdigest()


class Stopped(TestCase):
    def setUp(self):
        f = fixture.Cutover()
        self.addCleanup(f.doCleanups)
        f.setUp()
        inputs = f.run_capture()
        self.enterContext(patch.object(check, "NODE", inputs["pins"]["node"]))
        self.root, self.expected = f.archive.path, f.archive.receipt
        self.pairs, self.openings, self.pins = {}, {}, {}
        self.opts = dict(**f.options, pairs=self.pairs, openings=self.openings, pins=self.pins)
        report = json.loads(inputs["tip"])
        for unit in check.PORTS:
            pair = dict(unit=unit, bootSha256=sha(unit), stoppedSince="123",
                        manifestSha256=sha("m"+unit), receiptSha256=sha("r"+unit),
                        overlaySha256=sha("o"+unit), ledger="present", sourceCommit=launch.CANDIDATE,
                        deploymentAuthorized=False, restored=False)
            self.pins[unit] = sha(json.dumps(pair, sort_keys=True))
            self.pairs[unit] = dict(pair, pairSha256=self.pins[unit], files=11, bytes=22,
                                    stoppedRestoredFilesMatched=False)
            svc = inputs["ordinary_after"][unit]["service"]
            state = dict(checkpoint=report["before"]["checkpoint"], virtual=31002,
                         parents=report["candidate"]["parents"], importEpoch=svc["importEpoch"], connectedPeers=0,
                         tracked=dict(balancesSha256=check.balances.BALANCES,
                                      parentsSha256=check.balances.digest(report["candidate"]["parents"])),
                         **{k: report[k] for k in ("nativePostStateRoot", "history", "courtRows", "kernel")})
            self.openings[unit] = dict(unit=unit, backupSource=launch.CANDIDATE, reopenedWith=launch.CANDIDATE,
                                       binarySha256=check.NODE, archival=svc["archivalFlag"], files=11, bytes=22,
                                       manifestSha256=pair["manifestSha256"], receiptSha256=pair["receiptSha256"],
                                       privateLoopback=True, readOnlyLower=True, cleanShutdown=True, state=deepcopy(state),
                                       activationAllowed=False, deploymentAuthorized=False, signingAuthorized=False)

    def compare(self):
        return check.match(self.root, self.expected, **self.opts)

    def test_same_frozen_state_is_only_diagnostic(self):
        r = self.compare()
        self.assertEqual((r["matched"], r["daa"]), (4, 31000))
        self.assertFalse(r["signingAuthorized"] or r["activationAllowed"] or r["deploymentAuthorized"])

    def test_moved_sink_or_changed_contents(self):
        row = self.openings[launch.IBM]
        for path, value in [(("checkpoint","block"), "d"*128), (("checkpoint","utxoCommitment"), "c"*128),
                            (("virtual",), 31003), (("parents",), ["b"*128]), (("importEpoch",), False),
                            (("connectedPeers",), 1), (("nativePostStateRoot",), "8"*128),
                            (("history",), None), (("courtRows",), False), (("kernel",), None),
                            (("tracked","balancesSha256"), "0"*64)]:
            with self.subTest(path=path), self.assertRaises(ValueError):
                state = self.openings[launch.IBM] = deepcopy(row)
                obj = state["state"]
                for field in path[:-1]:
                    obj = obj[field]
                obj[path[-1]] = value
                self.compare()

    def test_old_or_mixed_generation(self):
        row = self.openings[launch.IBM]
        for key, value in dict(backupSource=launch.ORIGINAL, unit=launch.RELAY, binarySha256="7"*64,
                               archival=not row["archival"], privateLoopback=1, cleanShutdown=False,
                               signingAuthorized=True, receiptSha256="3"*64, files=True).items():
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.openings[launch.IBM] = dict(row, **{key: value})
                self.compare()

    def test_independent_pin_and_stop(self):
        with patch.dict(self.pins, {launch.IBM: "4"*64}), self.assertRaises(ValueError):
            self.compare()
        with patch.dict(self.pairs[launch.IBM], stoppedSince="333"), self.assertRaises(ValueError):
            self.compare()
        self.openings.pop(launch.RELAY)
        with self.assertRaises(ValueError):
            self.compare()


class Isolated(TestCase):
    def test_reject_other_paths_or_ambiguous_package(self):
        for name in ("../datadir", "stopped-database.aaaaaaaa/", "stopped-database.1234567"):
            with self.assertRaises(ValueError):
                worker.location(launch.IBM, launch.CANDIDATE, name)
        for other in ("window", "native", "artifacts"):
            with self.assertRaises(ValueError):
                transport.pack({}, {}, stopped=True, **{other: True})

    def test_connected_peer_rejected_before_header(self):
        rpc = Mock()
        rpc.call.return_value = dict(peerInfo=[{}])
        with self.assertRaises(ValueError):
            worker.frozen_checkpoint(rpc, "a"*128)
        rpc.call.assert_called_once_with("getConnectedPeerInfo")

    def test_isolation_command_has_no_public_service_edit(self):
        import subprocess
        import testnet12_mad2_isolation as iso
        pair = dict(unit=launch.IBM, bootSha256="a"*64, stoppedSince="123", sourceCommit=launch.CANDIDATE)
        command = iso.command(b"payload", launch.IBM, pair)
        for part in ("--net --mount", "MemoryMax=7G", "ProtectSystem=strict", "IPAddressDeny=any",
                     "InactiveEnterTimestampMonotonic --value", "boot_id", "sha256sum --status",
                     "head -c 7", "systemctl show t12-regression322.service", "exit \"$rc\""):
            self.assertIn(part, command)
        self.assertNotIn("systemctl start", command)
        self.assertNotIn("systemctl stop", command)
        subprocess.run(["/bin/sh", "-n"], input=command.encode(), check=True)
        for field in ("bootSha256", "stoppedSince"):
            with self.assertRaises(ValueError):
                iso.command(b"x", launch.IBM, dict(pair, **{field: "123\nexit 0"}))

    def test_frozen_balances_refuse_clock_or_value_changes(self):
        rpc = Mock()
        clock = dict(sink="a"*128, virtualDaa=70, parents=["a"*128])
        sample = dict(outpoints=[1], reserveBalances=[2])
        query = {"sample": 1}
        reply = dict(sample, available=True, sink=clock["sink"], virtualDaa=70)
        with patch.multiple(worker.balances, QUERY=worker.balances.digest(query),
                            BALANCES=worker.balances.digest(sample)):
            rpc.call.return_value = reply
            self.assertEqual(worker.frozen_balances(rpc, query, clock)["balancesSha256"],
                             worker.balances.digest(sample))
            for change in (dict(virtualDaa=71), dict(sink="c"*128), dict(reserveBalances=[])):
                rpc.call.return_value = dict(reply, **change)
                with self.assertRaises(ValueError):
                    worker.frozen_balances(rpc, query, clock)
