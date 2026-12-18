import hashlib
import json
from pathlib import Path
import struct
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import testnet12_offline_db_migration as migration
from testnet12_migration_copy import prepare


class OfflineMigration(unittest.TestCase):
    def test_virtual_reward_boundary(self):
        a, b = "ab"*64, "cd"*64
        tip = dict(block=a, daa=31562)
        dag = dict(sink=a, virtualDaaScore=31562, virtualParentHashes=[b, a])
        point = migration.evaluation_point(dag, tip)
        self.assertEqual(point, dict(parents=[a, b], virtualDaa=31562, nextDaa=31563))
        self.assertEqual(migration.evaluation_point(dict(dag, virtualParentHashes=[a, b]), tip), point)
        self.assertEqual(migration.evaluation_point(dict(dag, virtualDaaScore=31565), tip)["nextDaa"], 31565)
        self.assertEqual(migration.evaluation_point(dag, dict(tip, daa=2**64-1))["nextDaa"], 2**64-1)
        for change in (dict(virtualDaaScore=True), dict(virtualDaaScore=2**64), dict(sink=b),
                       dict(virtualParentHashes=[a,a]), dict(virtualParentHashes=[b]), dict(virtualParentHashes=[])):
            self.assertRaises(ValueError, migration.evaluation_point, dag | change, tip)

    def test_snapshot_rejects_stale_and_nonconserving_reads_even_without_next_daa(self):
        from unittest.mock import Mock
        native = dict(available=True, tipDaa=42, nextDaa=43, liveRows=1, latchedRows=0, reporterPendingRows=0,
                      reporterAwardedRows=0, createdSompi="11", movedSompi="5", burnedSompi="2",
                      liveSompi="4", latchedSompi="0")
        vesting = dict(available=True, stateRoot="ab"*64, outstandingSompi="4", lockedSources=0,
                       execRowsTotal=0, execSliceSompi="0", execKernelFeeSompi="0",
                       queryOutstandingSompi="4", queryExecPendingSompi="0", queryExecReadySompi="0",
                       reporterPendingSompiOfQuery="0", reporterAwardedSompiOfQuery="0")
        settlement = dict(available=True, sinkDaa=42, daaScore=0, safeFrontierDaa=18, safeFrontierBlueScore=98,
                          settled=True, depth=0, depthIsLowerBound=True, pendingAnchors=2, uncertifiedFinalAnchors=1)

        def read(amounts, frontier, *, pin=None, **extra):
            rpc = Mock()
            rpc.call.side_effect = [dict(vesting, native=native | amounts, **extra), settlement | frontier]
            return migration.economic_snapshot(rpc, {"daa": 42, "block": "cd"*64}, expected_post_root=pin)

        self.assertEqual(read({}, {}, pin="ab"*64), read({}, {}))
        with self.assertRaisesRegex(ValueError, "stopped post-state"):
            read({}, {}, pin="ab"*64, stateRoot="ac"*64)

        self.assertEqual(read({}, {})["amounts"]["liveSompi"], "4")
        # The empty filter queries all rows even though the page limit is one.
        # Both EXEC funds are outside native live; latched is already inside it.
        paid = dict(execRowsTotal=2, execSliceSompi="5", execKernelFeeSompi="3",
                    queryExecPendingSompi="1", queryExecReadySompi="7",
                    outstandingSompi="12", queryOutstandingSompi="12")
        held = dict(latchedSompi="4", latchedRows=1)
        self.assertEqual(read(held, {}, **paid)["amounts"]["outstandingSompi"], "12")
        for change in (dict(outstandingSompi="16"), dict(execKernelFeeSompi="4"),
                       dict(queryOutstandingSompi="11"), dict(queryExecPendingSompi="0"),
                       dict(queryExecReadySompi="8"), dict(queryExecReadySompi=7),
                       dict(reporterAwardedSompiOfQuery=str(2**128)), dict(execRowsTotal=0)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                read(held, {}, **(paid | change))
        for change in (dict(latchedRows=2), dict(latchedSompi="5"), dict(latchedRows=0), dict(liveRows=0)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                read(held | change, {}, **paid)
        for change in (dict(lockedSources=4), dict(reporterPendingSompiOfQuery="1"),
                       dict(reporterAwardedSompiOfQuery="1")):
            with self.subTest(change=change), self.assertRaises(ValueError):
                read(held, {}, **(paid | change))
        for moved in (read(held, {}, **(paid | dict(queryExecPendingSompi="7", queryExecReadySompi="1"))),
                      read(held | dict(nextDaa=44), {}, **paid)):
            with self.subTest(changed=moved["counts"]):
                self.assertNotEqual(read(held, {}, **paid), moved)
        for change in (dict(tipDaa=41), dict(createdSompi="12"), dict(burnedSompi="1"),
                       dict(movedSompi="6"), dict(liveSompi="5"),
                       dict(createdSompi=str(2**128), movedSompi=str(2**128 - 6))):
            with self.subTest(change=change), self.assertRaises(ValueError):
                read(change, {})
        for change in (dict(daaScore=False), dict(sinkDaa=42.0), dict(safeFrontierDaa=43),
                       dict(pendingAnchors=-1), dict(settled=1), dict(depthIsLowerBound=0)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                read({}, change)

        snapshot = dict(generation="cd"*64, retirementDaa=42, rulesetId="12"*32, policyId="34"*64,
                        frontier=None, latest=None, safe=None, finalized=None, uniqueWork="0")
        retired = dict(dnsRetiredAt=42, nativeSettlement=snapshot)
        self.assertEqual(read({}, retired)["settlement"]["native"], snapshot)
        for change in (dict(nativeSettlement=None), dict(dnsRetiredAt=None), dict(dnsRetiredAt=42.0),
                       dict(dnsRetiredAt=True, nativeSettlement=dict(snapshot, retirementDaa=1)),
                       dict(dnsRetiredAt=43, nativeSettlement=dict(snapshot, retirementDaa=43)),
                       dict(dnsRetiredAt=-1, nativeSettlement=dict(snapshot, retirementDaa=-1))):
            with self.subTest(change=change), self.assertRaises(ValueError):
                read({}, retired | change)
        for change in (dict(generation="ef"*64), dict(generation=True), dict(generation=None),
                       dict(retirementDaa=42.0), dict(retirementDaa=41), dict(retirementDaa=True)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                read({}, dict(retired, nativeSettlement=snapshot | change))

    def test_archive_preflight_uses_effective_ancestor_and_available_memory(self):
        with tempfile.TemporaryDirectory() as tmp:
            proc = Path(tmp)
            group = proc / "cgroup"
            (proc / "self").mkdir()
            (proc / "self/cgroup").write_text("0::/parent/job\n")
            (group / "parent/job").mkdir(parents=True)
            (group / "parent/job/memory.max").write_text("max")
            (group / "parent/memory.max").write_text(str(4 << 30))
            (proc / "meminfo").write_text("MemTotal: 24000000 kB\nMemAvailable: 17000000 kB\n")
            required = 1_277_534_996 + 10_185_182_616
            with self.assertRaisesRegex(ValueError, "Native budget"):
                migration.check_archive_memory(required, proc, group)
            (group / "parent/memory.max").write_text(str(16 << 30))
            result = migration.check_archive_memory(required, proc, group)
            self.assertEqual(result["nativeLimitBytes"], (16 << 30) // 10 * 7 - (128 << 20))
            (proc / "meminfo").write_text("MemTotal: 24000000 kB\nMemAvailable: 1000 kB\n")
            with self.assertRaisesRegex(ValueError, "available RAM"):
                migration.check_archive_memory(required, proc, group)

    def test_archive_requires_unchanged_pin_and_complete_scores(self):
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            backup, output = root / "backup", root / "output"
            backup.mkdir()
            output.mkdir()
            cfg = dict(backup=str(backup), backupManifestSha256="a"*64, minimumFreeBytes=migration.MIN_FREE)
            pin = dict.fromkeys(("genesis", "block", "parent", "utxoCommitment", "parentStateRoot", "vestingStateRoot"), "b"*128)
            pin.update(params="c"*64, schedule="d"*64, blue=4, daa=3)
            for key in ("binary", "pin", "profile"):
                path = root / key
                path.write_text(json.dumps(pin if key == "pin" else {}))
                path.chmod(0o700)
                cfg[key], cfg[key+"Sha256"] = str(path), migration.sha(path)
            path = root / "input"
            path.write_text(json.dumps(cfg))
            with patch.object(migration, "backup_manifest_sha", return_value="a"*64):
                self.assertEqual(migration.archive_inputs(path, output)["checkpoint"], pin)
                (root / "pin").write_text(json.dumps(dict(pin, daa=True)))
                with self.assertRaisesRegex(ValueError, "changed archival input"):
                    migration.archive_inputs(path, output)
                cfg["pinSha256"] = migration.sha(root / "pin")
                path.write_text(json.dumps(cfg))
                with self.assertRaisesRegex(ValueError, "invalid pinned scores"):
                    migration.archive_inputs(path, output)

    def test_failed_archive_preserves_source_record_without_receipt(self):
        from unittest.mock import Mock, patch
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            run = root / "run"
            run.mkdir()
            (root / "files.json").write_text("{}")
            cfg = dict(backup=str(root), backupManifestSha256=migration.sha(root / "files.json"))
            for key in ("binary", "pin", "profile"):
                cfg[key], cfg[key+"Sha256"] = str(root / "files.json"), cfg["backupManifestSha256"]
            with (patch.object(migration, "prepare_process_limits"), patch.object(migration, "isolated", return_value={}),
                  patch.object(migration, "overlay_copy", return_value=(run, dict(bytes=100, files=2))),
                  patch.object(migration, "verify_tree", return_value=100) as verify,
                  patch.object(migration.subprocess, "run", return_value=Mock(returncode=1))):
                with self.assertRaisesRegex(ValueError, "audit unavailable"):
                    migration.archive_in_namespace(cfg, run, 10, "d"*64)
                verify.assert_called_once_with(root / "datadir", {})
                self.assertEqual(migration.read(run / "preserved.json")["bytes"], 100)
                self.assertFalse((run / "receipt.json").exists())

    def test_checked_carriage_retries_only_named_startup_wait(self):
        from unittest.mock import Mock, patch
        cp = dict(block="a", parent="b", parentStateRoot="c")
        page = dict(available=True, offset=0, header=dict(hash="a"), parentHeader=dict(hash="b"), stateRoot="c")
        wait = dict(available=False, reason="carriage parent state b is unavailable")
        rpc = Mock()
        def read(replies, offset=0):
            rpc.call.side_effect = replies
            checked = migration.CheckedCarriage(rpc, cp, migration.time.monotonic()+60)
            return checked.call("getPalwStateCarriage", dict(blockHash="a", offset=offset))
        with patch.object(migration.time, "sleep"):
            self.assertEqual(read([wait, dict(sink="a"), page]), page)
            for replies, offset in [([wait], 1), ([wait, dict(sink="x")], 0),
                                    ([dict(wait, reason="carriage changed import generation")], 0),
                                    ([dict(page, stateRoot="x")], 0),
                                    ([wait, dict(sink="a")]*7, 0)]:
                with self.assertRaises(ValueError):
                    read(replies, offset)

    def test_unavailable_page_retains_cause_and_offset(self):
        from unittest.mock import Mock
        from palw_devnet_spent import pinned_carriage
        rpc = Mock()
        block = "ab" * 64
        rpc.call.side_effect = [
            dict(available=True, header=dict(hash=block), parentHeader=dict(hash="cd"*64),
                 offset=0, stateRoot="ef"*64, totalBytes=2, bytes="01"),
            dict(available=False, reason="carriage import is incomplete"),
        ]
        with self.assertRaisesRegex(ValueError, "offset 1: .*carriage import is incomplete"):
            pinned_carriage(rpc, block)

    def test_pinned_profile_is_required_on_every_boot(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            binary, profile = root / "node", root / "profile.json"
            profile.write_bytes(b"{}")
            commit = "a" * 40
            elf = bytearray(64)
            elf[:6] = b"\x7fELF\x02\x01"
            struct.pack_into("<H", elf, 18, 62)
            binary.write_bytes(elf + commit.encode())
            binary.chmod(0o700)
            node = dict(path=str(binary), sha256=migration.sha(binary), sourceCommit=commit,
                        params="b"*64, schedule="c"*64, profile=str(profile), profileSha256=migration.sha(profile))
            args = migration.argv_for(migration.check_binary(node), root, node["profile"])
            self.assertIn(f"--override-params-file={profile}", args)
            profile.write_bytes(b"{}\n")
            with self.assertRaisesRegex(ValueError, "profile SHA-256 differs"):
                migration.check_binary(node)

    def test_db_boot_never_approves_reset_and_rejects_exit_before_rpc(self):
        from unittest.mock import Mock, patch
        cfg = dict(startupTimeoutSeconds=10, shutdownTimeoutSeconds=5)
        with tempfile.TemporaryDirectory() as folder, patch.object(migration, "ports_free"), \
                patch.object(migration, "check_binary", return_value="node"), \
                patch.dict(migration.os.environ, KASPAD_NONINTERACTIVE="true", KASPAD_RESET_DB="true"):
            root = Path(folder)
            for tag in ("legacy-open", "candidate-open", "candidate-restart", "legacy-recovery"):
                with self.subTest(tag=tag), patch.object(migration.subprocess, "Popen") as launch:
                    process = launch.return_value
                    process.pid = 42
                    process.poll.return_value = process.returncode = 1
                    rpc = Mock()
                    with self.assertRaisesRegex(ValueError, "exited before RPC became ready"):
                        migration.trial(root, cfg, tag, {"profile": "p.json"}, root / "copy", rpc, None)
                    launch.assert_called_once()
                    args, options = launch.call_args
                    flags = {arg.partition("=")[0] for arg in args[0]}
                    self.assertFalse(flags & {"--yes", "--reset-db"})
                    self.assertEqual(options["stdin"], migration.subprocess.DEVNULL)
                    self.assertFalse({"KASPAD_NONINTERACTIVE", "KASPAD_RESET_DB"} & options["env"].keys())
                    rpc.assert_not_called()
                    self.assertEqual(migration.read(root / (tag + "-exit.json"))["shutdown"], "exited-before-sigint")

    def test_open_path_matches_daemon_and_copies_are_independent(self):
        with tempfile.TemporaryDirectory() as tmp:
            run = Path(tmp).resolve()
            backup = run / "stopped-database.fixture"
            files = {}
            for store in ("consensus/consensus-001", "meta", "utxoindex"):
                path = backup / "datadir" / store / "LOCK"
                path.parent.mkdir(parents=True)
                path.write_bytes(b"")
                files[store + "/LOCK"] = [0, hashlib.sha256(b"").hexdigest()]
                current = path.with_name("CURRENT")
                current.write_bytes(b"MANIFEST-000001\n")
                files[store + "/CURRENT"] = [current.stat().st_size, migration.sha(current)]
            manifest = backup / "files.json"
            manifest.write_text(json.dumps(files))
            cfg = dict(backup=str(backup), backupManifestSha256=migration.sha(manifest), minimumFreeBytes=0)
            legacy, _ = migration.make_copy(run, cfg, "legacy", prepare)
            candidate, _ = migration.make_copy(run, cfg, "candidate", prepare)
            relative = Path("misaka-testnet-12/datadir/consensus/consensus-001/LOCK")
            self.assertTrue((candidate / relative).is_file())
            (candidate / relative).write_bytes(b"change")
            self.assertEqual((legacy / relative).read_bytes(), b"")
            self.assertEqual((backup / "datadir/consensus/consensus-001/LOCK").read_bytes(), b"")

    def test_recovery_reconstructs_the_stopped_generation_after_candidate_shutdown(self):
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as tmp:
            run = Path(tmp).resolve()
            backup = run / "stopped-database.fixture"
            files = {}
            for store in ("consensus", "meta", "utxoindex"):
                path = backup / "datadir" / store / "CURRENT"
                path.parent.mkdir(parents=True)
                path.write_bytes(b"stopped")
                files[store + "/CURRENT"] = [7, migration.sha(path)]
            manifest = backup / "files.json"
            manifest.write_text(json.dumps(files))
            cfg = dict(backup=str(backup), backupManifestSha256=migration.sha(manifest), minimumFreeBytes=0,
                       copyMode="full", baselineNode="v8", candidateNode="v10", helperCommit="fixture",
                       genesis="fixture", checkpoint={"daa": 42})
            boots = []

            def boot(work, config, tag, node, app, rpc, selected):
                current = app / migration.DATA_DIRECTORY / "meta/CURRENT"
                boots.append((tag, node, current.read_bytes()))
                if tag != "legacy-recovery":
                    self.assertFalse((work / "recovery").exists())
                current.write_bytes(node.encode())
                return dict(evaluationPoint={}, economicSnapshot={}, obligations={}, parentCarriage={}, checkpoint=config["checkpoint"])

            with (patch.object(migration, "prepare_process_limits"), patch.object(migration, "isolated", return_value={}),
                  patch.object(migration, "helpers", return_value=(prepare, None, None)),
                  patch.object(migration, "trial", side_effect=boot)):
                migration.run_in_namespace(cfg, run, None, "input")
            self.assertEqual(boots, [("legacy-open", "v8", b"stopped"), ("candidate-open", "v10", b"stopped"),
                                     ("candidate-restart", "v10", b"v10"), ("legacy-recovery", "v8", b"stopped")])
            receipt = migration.read(run / "receipt.json")
            self.assertEqual(receipt["recoveryScope"], "stopped-datadir-only")
            self.assertEqual(len({row["datadir"] for row in receipt["copies"].values()}), 3)
            self.assertEqual((backup / "datadir/meta/CURRENT").read_bytes(), b"stopped")

    def test_original_role_terms_and_opaque_court_rows_are_compared(self):
        assignment = bytes(range(64))
        key = b"TB1/common-service/v1/" + assignment
        duty = bytes(528) + struct.pack("<3Q", 100, 200, 300)
        rows = {key: duty, b"opaque": b"pending"}
        legacy = migration.obligation_snapshot(rows)
        self.assertEqual(legacy["roleAssignments"][assignment.hex()]["version"], 1)
        rows[b"opaque"] = b"changed"
        self.assertNotEqual(migration.obligation_snapshot(rows), legacy)
        version = struct.pack("<5Q", 41, 1, 2, 3, 4)
        rows[b"TB1/common-service-version/v2/" + assignment] = version + hashlib.sha3_512(
            b"MISAKA/TB1/common-service-release/v2" + assignment + version + duty
        ).digest()
        contract = migration.obligation_snapshot(rows)["roleAssignments"][assignment.hex()]
        self.assertEqual((contract["version"], contract["evidenceUntilExclusive"]), (2, 200))
        rows[key] = bytes(528) + struct.pack("<3Q", 100, 201, 300)
        with self.assertRaisesRegex(ValueError, "commitment mismatch"):
            migration.obligation_snapshot(rows)
