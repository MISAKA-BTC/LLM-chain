from copy import deepcopy
import tempfile
from pathlib import Path
import unittest

import testnet12_ordinary_launcher as launch
import testnet12_ordinary_service as service
from test_testnet12_public_fence_preflight import snapshot


class TestServices(unittest.TestCase):
    def setUp(self):
        sample = snapshot(31200, 31201, "f"*128)
        self.rows = {}
        for i, unit in enumerate(service.PORTS):
            sample["nodes"][i]["selectedDaa"] = 31200
            local = dict(peer=str(i), importEpoch=0, generationSha256="a"*64, appdirSha256="b"*64,
                         archivalFlag=False, jsonAndBorshOwned=True, externalWalOverride=False)
            self.rows[unit] = dict(unit=unit, sourceCommit=launch.CANDIDATE, binarySha256="e"*64,
                                   service=local, argumentsMatched=True, diagnosticOnly=True,
                                   inheritedCheckpointMismatch=False, profileSha256=launch.previous.PROFILE,
                                   declarationsSha256=launch.MANIFEST)
        self.report = dict(before=sample, after=deepcopy(sample))

    def run_check(self, after):
        return service.match_services(self.rows, after, self.report, source=launch.CANDIDATE, binary="e"*64)

    def test_unit_peer_and_import_binding(self):
        self.assertEqual(self.run_check(self.rows)["matchedUnits"], 4)
        self.report["after"]["nodes"][0]["importEpoch"] = 1
        with self.assertRaisesRegex(ValueError, "different selected fleet"):
            self.run_check(self.rows)

    def test_generation_change_and_mixed_release(self):
        other = deepcopy(self.rows)
        other[launch.IBM]["service"]["generationSha256"] = "b"*64
        with self.assertRaisesRegex(ValueError, "service set changed"):
            self.run_check(other)
        self.rows[launch.RELAY]["sourceCommit"] = launch.ORIGINAL
        with self.assertRaisesRegex(ValueError, "mixed service identity"):
            self.run_check(self.rows)

    def test_missing_or_repeated_service(self):
        self.rows[launch.RELAY]["service"]["peer"] = self.rows[launch.IBM]["service"]["peer"]
        with self.assertRaises(ValueError):
            self.run_check(self.rows)
        del self.rows[launch.IBM]
        with self.assertRaises(ValueError):
            self.run_check(self.rows)

    def test_recovery_requires_separate_pins_on_all_four_units(self):
        pins = {unit: str(i + 1)*64 for i, unit in enumerate(service.PORTS)}
        for unit, row in self.rows.items():
            row.update(sourceCommit=launch.ORIGINAL, binarySha256=launch.previous.NODE,
                       recoveredLauncher=True, snapshotVerified=False, launcherSha256=pins[unit])

        def check(launchers):
            return service.match_services(self.rows, deepcopy(self.rows), self.report, source=launch.ORIGINAL,
                                          binary=launch.previous.NODE, recovery_launchers=launchers)

        observed = check(pins)
        self.assertEqual(observed["checkpointMismatches"], [])
        self.assertFalse(observed["snapshotVerified"])
        self.assertFalse(observed["deploymentAuthorized"])
        for bad in (None, {}, launch.TEMPLATES, dict(pins, extra="a"*64),
                    pins | {launch.RELAY: pins[launch.IBM]}, pins | {launch.IBM: "f"*64}):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                check(bad)
        for field, value in (("recoveredLauncher", False), ("inheritedCheckpointMismatch", True),
                             ("snapshotVerified", True)):
            with self.subTest(field=field), self.assertRaises(ValueError):
                before = self.rows[launch.RELAY][field]
                self.rows[launch.RELAY][field] = value
                try:
                    check(pins)
                finally:
                    self.rows[launch.RELAY][field] = before

    def test_socket_must_belong_to_process_and_be_unique(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            (root/"fd").mkdir()
            (root/"net").mkdir()
            row = "1: 0100007F:1001 00000000:0000 0A 00 00 00 0 0 123\n"
            table = root/"net/tcp"
            table.write_text("header\n"+row)
            with self.assertRaisesRegex(ValueError, "not owned"):
                service.listener(root, 4097)
            (root/"fd/1").symlink_to("socket:[123]")
            self.assertEqual(service.listener(root, 4097), "123")
            table.write_text("header\n"+row+row)
            with self.assertRaisesRegex(ValueError, "ambiguous"):
                service.listener(root, 4097)

    def test_wallet_reconnect_fleet_binding(self):
        from hashlib import sha256
        from testnet12_wallet_fleet import verify, nanos
        from datetime import datetime

        sdk = dict(revision="1"*40, js="2"*64, wasm="3"*64)
        start = nanos(datetime.fromisoformat(self.report["before"]["observedAt"]))
        self.report["after"]["observedAt"] = "2026-12-13T07:42:10+00:00"
        probes = {}
        for unit, row in self.rows.items():
            peer = sha256(row["service"]["peer"].encode()).hexdigest()
            probes[unit] = dict(sdk, peer=peer, started=start+1, finished=start+2,
                                networkId="testnet-12", diagnosticOnly=True,
                                reads=[dict(encoding=mode, transitions=["connect", "disconnect"]*2,
                                            samples=[dict(sink="f"*128, virtualDaa="31201") for _ in range(2)])
                                       for mode in ("SerdeJson", "Borsh")])

        def check(data):
            return verify(self.rows, deepcopy(self.rows), self.report, data,
                          source=launch.CANDIDATE, binary="e"*64, sdk=sdk)

        result = check(probes)
        self.assertEqual(result["verifiedConnections"], 16)
        self.assertFalse(result["activationAllowed"])
        self.assertFalse(result["deploymentAuthorized"])
        for key, value in (("started", start), ("finished", start+10**9), ("finished", start+1),
                           ("peer", probes[launch.RELAY]["peer"]), ("revision", launch.ORIGINAL),
                           ("js", "5"*64), ("wasm", "6"*64), ("networkId", "mainnet"),
                           ("diagnosticOnly", 1), ("reads", [])):
            with self.subTest(field=key), self.assertRaises(ValueError):
                check(probes | {launch.IBM: probes[launch.IBM] | {key: value}})
        with self.assertRaises(ValueError):
            check({})
        for key, value in (("encoding", "SerdeJson"), ("samples", []), ("transitions", ["connect"])):
            bad = deepcopy(probes)
            bad[launch.RELAY]["reads"][1][key] = value
            with self.subTest(field=key), self.assertRaises(ValueError):
                check(bad)
        for key, value in (("sink", "c"*128), ("virtualDaa", "31199"), ("virtualDaa", str(2**64)),
                           ("virtualDaa", "031201"), ("virtualDaa", True)):
            bad = deepcopy(probes)
            bad[launch.IBM]["reads"][0]["samples"][1][key] = value
            with self.subTest(field=key), self.assertRaises(ValueError):
                check(bad)
