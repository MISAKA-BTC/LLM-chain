"""Regression cases for the saved archival checkpoint reader."""
from copy import deepcopy
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_devnet_archival_readback as reader


class CheckpointReadback(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.home = Path(folder.name)
        genesis, sink = "a" * 128, "b" * 128
        native = self.home / "paid-genesis-short-court.borsh"
        native.write_bytes(b"synthetic")
        identity = dict(genesis=genesis, params="1" * 64, schedule="2" * 64)
        point = dict(identity, block=sink, daa=7, parent="c"*128, parentStateRoot="d"*128, utxoCommitment="e"*128)
        manifest = dict(network="devnet-1", genesis=genesis, consensusParamsId=identity["params"],
                        consensusScheduleId=identity["schedule"], utxoCommitment=point["utxoCommitment"],
                        manifestSha256=reader.digest(native), build=dict(sourceCommit="f"*40))
        self.write("inspection", dict(manifest=manifest))
        storage = dict(version=1, kind="palwPrunedStorage", isArchival=True, utxoIndex=True, pruningPoint=genesis)
        self.rows = [dict(sink=sink, peer=str(i), links=["1"] if i != 1 else ["2", "3", "4"],
                          synced=True, storage=deepcopy(storage)) for i in range(1, 5)]
        nodes = [dict(identity, node=i, peer=str(i), sink=sink, selectedDaa=7, storage=deepcopy(storage)) for i in range(1, 5)]
        self.record = dict(nodes=nodes, checkpoint=point, money=dict(count=9, sompi=12, entriesSha256="7"*64),
                           carriage=dict(root=point["parentStateRoot"], parent=point["parent"], bytes=42, sha256="8"*64))
        for name in reader.PHASES:
            self.write(name, self.rows)
            if name != "heartbeat":
                self.write(name + "-checkpoint", self.record)
        self.stores = [self.home / f"node-{i}" for i in range(1, 5)]
        for i, store in enumerate(self.stores):
            self.file = store / "db/misaka-devnet-1/datadir/consensus/consensus-001/IDENTITY"
            self.file.parent.mkdir(parents=True)
            self.file.write_bytes(bytes([i]))
        self.pins = [dict(db, node=i, peer=str(i), storage=storage)
                     for i, db in enumerate(reader.archival_stores(self.stores), 1)]

    def write(self, name, data):
        (self.home / (name+".json")).write_text(json.dumps(data))

    def test_stable_peer_ids_and_shutdown_pin(self):
        self.assertFalse(reader.readback(self.home)["comparedShutdownIdentities"])
        self.write("archival-stores", self.pins)
        result = reader.readback(self.home)
        self.assertTrue(result["comparedShutdownIdentities"])
        self.assertFalse(result["gc2BootstrapVerified"])
        self.file.write_bytes(b"replacement")
        with self.assertRaisesRegex(ValueError, "shutdown"):
            reader.readback(self.home)

    def test_reject_duplicate_peer_links_storage_and_stale_selected_parent(self):
        for index, changes in [(1, dict(peer="1")), (0, dict(links=["2","3","4","4"])),
                               (3, dict(storage=dict(self.rows[3]["storage"], isArchival=False))),
                               (2, dict(sink="a"*128)), (1, dict(synced=False))]:
            rows = deepcopy(self.rows)
            rows[index].update(changes)
            self.write("heartbeat", rows)
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                reader.readback(self.home)

    def test_reject_snapshot_mismatch(self):
        for key, changes in [("money", dict(count=8)), ("money", dict(sompi=13)),
                             ("carriage", dict(sha256="3"*64)), ("checkpoint", dict(params="9"*64)),
                             ("checkpoint", dict(daa=8)), ("checkpoint", dict(block="2"*128))]:
            record = deepcopy(self.record)
            record[key].update(changes)
            self.write("reopened-checkpoint", record)
            with self.subTest(key=key, changes=changes), self.assertRaises(ValueError):
                reader.readback(self.home)

    def test_native_trial_needs_shutdown_pin_and_all_virtual_scores(self):
        manifest = json.loads((self.home / "inspection.json").read_text())["manifest"]
        manifest.update(premineTxid="7"*128, recoveryDaa=40)
        base = dict(manifest, consensusParamsId="3"*64, consensusScheduleId="4"*64)
        self.write("base-manifest", base)
        settings = reader.native_pq.settings_for(base, 64, [str(i)*128 for i in range(1, 5)])
        self.write("paid-native-pq", settings)
        trial = dict(genesis=manifest["genesis"], priorParamsId="3"*64, priorScheduleId="4"*64,
                     paramsId="1"*64, scheduleId="2"*64, activationDaa=64, recoverySeats=4,
                     recoveryGeneration=1, nativePqVersion=1, evmPq=False, publicDeployment=False,
                     inputSha256=reader.digest(self.home / "paid-native-pq.json"))
        self.write("inspection", dict(manifest=dict(manifest, nativePqTrial=trial)))
        self.record["checkpoint"]["parentDaa"] = 6
        for node in self.record["nodes"]:
            node["virtualDaa"] = 8
        for name in reader.PHASES[1:]:
            self.write(name + "-checkpoint", self.record)
        with self.assertRaisesRegex(ValueError, "shutdown"):
            reader.readback(self.home)
        self.write("archival-stores", self.pins)
        self.assertEqual(reader.readback(self.home)["nativePqPreActivation"], trial)
        for name in reader.PHASES[1:]:
            changed = deepcopy(self.record)
            changed["nodes"][2]["virtualDaa"] = 64
            self.write(name + "-checkpoint", changed)
            with self.assertRaisesRegex(ValueError, "pre-activation"):
                reader.readback(self.home)
            self.write(name + "-checkpoint", self.record)
        settings["recovery_roster"].reverse()
        self.write("paid-native-pq", settings)
        with self.assertRaisesRegex(ValueError, "pin"):
            reader.readback(self.home)
