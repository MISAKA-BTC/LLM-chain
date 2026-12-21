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
                self.assertEqual(migration.archive_inputs(path, output, first_daa=3)["leadHistoryFirstDaa"], 3)
                path.write_text(json.dumps(dict(cfg, leadHistoryThroughBlock=pin["block"])))
                with self.assertRaisesRegex(ValueError, "requires Lead history"):
                    migration.archive_inputs(path, output)
                self.assertEqual(migration.archive_inputs(path, output, first_daa=3)["leadHistoryThroughBlock"], pin["block"])
                path.write_text(json.dumps(cfg))
                for first in (True, 0, -1, 4):
                    with self.assertRaisesRegex(ValueError, "Lead history start"):
                        migration.archive_inputs(path, output, first_daa=first)
                (root / "pin").write_text(json.dumps(dict(pin, daa=True)))
                with self.assertRaisesRegex(ValueError, "changed archival input"):
                    migration.archive_inputs(path, output)
                cfg["pinSha256"] = migration.sha(root / "pin")
                path.write_text(json.dumps(cfg))
                with self.assertRaisesRegex(ValueError, "invalid pinned scores"):
                    migration.archive_inputs(path, output)

    @staticmethod
    def lead_report():
        pin = dict(genesis="a"*128, params="b"*64, schedule="c"*64, block="d"*128, parent="e"*128, blue=100,
                   daa=120, utxoCommitment="f"*128, vestingStateRoot="1"*128, parentStateRoot="2"*128)
        earliest = dict(claim="3"*128, **{"class": "4"*128}, acceptedBlock="5"*128, carryingBlock="6"*128,
                        daa=112, blue=95, epoch=4, dedicatedDebit=False, reservedBlockUnits=1, reservedRewardSompi=320084650080)
        rows = [dict(model="7"*128, counts=dict(attempts=1, mergedAttempts=1, riders=0, earliestAttempt=earliest)),
                dict(model="8"*128, counts=dict(attempts=0, mergedAttempts=0, riders=1, earliestAttempt=None))]
        report = dict(pin, scope="selected_lead_history_only", activationAllowed=False, ledgerWrites=False,
                      historyDigest="9"*128, firstDaa=110, priorBlock="a1"*64, priorDaa=108, checkedBlocks=8,
                      models=rows, unattributedAttempts=2, unattributed=dict(missingBudget=1, attempts=0, riders=1))
        del report["parent"]
        del report["parentStateRoot"]
        return pin, report

    def test_lead_history_needs_pinned_interval_and_consistent_attempts(self):
        pin, report = self.lead_report()
        migration.check_lead_history(report, pin, 110)
        migration.check_lead_history(dict(report, firstDaa=120, checkedBlocks=1, priorBlock=pin["parent"],
                                          models=[]), pin, 120)
        row = report["models"][0]
        for change in (dict(scope="recorded_market_liabilities_only"), dict(activationAllowed=True), dict(ledgerWrites=0),
                       dict(firstDaa=109), dict(priorDaa=110), dict(priorBlock=pin["block"]), dict(checkedBlocks=0),
                       dict(checkedBlocks=1), dict(checkedBlocks=True), dict(historyDigest="f"*64), dict(daa=120.0),
                       dict(utxoCommitment="b"*128), dict(vestingStateRoot="9"*128), dict(unattributedAttempts=False),
                       dict(unattributedAttempts=-1), dict(unattributedAttempts=0), dict(unattributed={}), dict(models={}), dict(models=[row, row])):
            with self.subTest(change=change), self.assertRaises(ValueError):
                migration.check_lead_history(report | change, pin, 110)
        for change in (dict(attempts=True), dict(riders=-1), dict(mergedAttempts=2), dict(earliestAttempt=None),
                       dict(earliestAttempt=dict(row["counts"]["earliestAttempt"], daa=109))):
            invalid = dict(row, counts=row["counts"] | change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                migration.check_lead_history(dict(report, models=[invalid]), pin, 110)

    def test_history_keeps_dedicated_debits_out_of_ordinary_epochs(self):
        pin, report = self.lead_report()
        counts = report["models"][0]["counts"]
        first = counts["earliestAttempt"]
        first.update(epoch=None, dedicatedDebit=True)
        migration.check_lead_history(report, pin, 110)
        for change in (dict(epoch=2**64-1), dict(epoch=0), dict(dedicatedDebit=False), dict(dedicatedDebit=1),
                       dict(carryingBlock=first["acceptedBlock"]), dict(acceptedBlock=report["priorBlock"]),
                       dict(acceptedBlock=pin["block"]), dict(blue=pin["blue"]),
                       dict(acceptedBlock=pin["block"], blue=pin["blue"])):
            counts["earliestAttempt"] = first | change
            with self.subTest(change=change), self.assertRaises(ValueError):
                migration.check_lead_history(report, pin, 110)

    def test_prefix_refuses_different_branch_missing_writes_or_mixed_anchor(self):
        pin, history = self.lead_report()
        history["execBudget"] = dict(checkedBlocks=8, writes=0, owners=[])
        shared = dict(history, commonPrefix=dict(pin=pin, history=history))
        migration.check_common_history(shared, pin, 110, pin["block"])
        for through, value in ((None, shared), (pin["parent"], shared), (pin["block"], history),
                               (pin["block"], dict(shared, historyDigest="f"*128)),
                               (pin["block"], dict(shared, commonPrefix=dict(pin=dict(pin, daa=True), history=history)))):
            with self.subTest(through=through), self.assertRaises(ValueError):
                migration.check_common_history(value, pin, 110, through)

    def test_shared_cut_keeps_owner_and_event_identity_across_same_daa_child(self):
        from copy import deepcopy
        anchor, part = self.lead_report()
        tip = dict(anchor, block="12"*64, parent=anchor["block"], blue=101,
                   parentStateRoot=anchor["vestingStateRoot"], vestingStateRoot="ab"*64)
        event = dict(block=anchor["block"], daa=120, blue=100, reservation="31"*64, fundingTransaction="32"*64,
                     fundingIndex=1, origin="moe2Exec", acceptedDaa=120, expiresAt=130, oldRewardSompi=None, newRewardSompi=7)
        counts = dict(reservations=1, offers=0, handoffs=0, updates=0, deletions=0, rewardReductions=0,
                      windowReleases=0, closes=0, consumptions=0, earliestWrite=event)
        part["execBudget"] = dict(checkedBlocks=8, writes=1, owners=[dict(model="7"*128, counts=counts)])
        part["models"][0]["counts"]["classMismatches"] = 1
        full = dict(deepcopy(part), block=tip["block"], blue=101, checkedBlocks=9,
                    vestingStateRoot=tip["vestingStateRoot"], commonPrefix=dict(pin=anchor, history=part))
        full["execBudget"].update(checkedBlocks=9, writes=2)
        full["execBudget"]["owners"][0]["counts"]["deletions"] = 1
        migration.check_common_history(full, tip, 110, anchor["block"])
        with self.assertRaisesRegex(ValueError, "direct child"):
            migration.check_common_history(full, dict(tip, parentStateRoot="13"*64), 110, anchor["block"])
        for edit in (
            lambda r: r["models"].pop(),
            lambda r: r["models"][0]["counts"].update(classMismatches=0),
            lambda r: r["models"][0]["counts"]["earliestAttempt"].update(claim="a"*128),
            lambda r: r["execBudget"]["owners"][0].update(model="8"*128),
            lambda r: r["execBudget"]["owners"][0]["counts"]["earliestWrite"].update(fundingIndex=2),
            lambda r: r["unattributed"].update(attempts=1, riders=0),
        ):
            changed = deepcopy(full)
            edit(changed)
            migration.check_lead_history(changed, tip, 110)
            with self.assertRaises(ValueError):
                migration.check_common_history(changed, tip, 110, anchor["block"])

    def test_archive_overlay_dispatch_preserves_source_and_separates_receipts(self):
        from unittest.mock import Mock, patch
        pin, history = self.lead_report()
        market = dict(pin, scope="recorded_market_liabilities_only", activationAllowed=False, reconciliation="c"*128,
                      openOrders=0, unpaidRefunds=0, unpaidSales=0, unsettledLegs=0)
        history["execBudget"] = dict(checkedBlocks=history["checkedBlocks"], writes=0, owners=[])
        shared = dict(history, commonPrefix=dict(pin=pin, history=history))
        for first, report, valid in ((110, history, True), (110, shared, True), (110, market, False),
                                     (None, market, True), (None, history, False)):
            with self.subTest(first=first, scope=report["scope"]), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp).resolve()
                run, backup = root / "run", root / "backup"
                run.mkdir()
                backup.mkdir()
                (backup / "files.json").write_text("{}")
                cfg = dict(backup=str(backup), backupManifestSha256=migration.sha(backup / "files.json"),
                           checkpoint=pin, minimumFreeBytes=0)
                for key in ("binary", "pin", "profile"):
                    path = root / key
                    path.write_text(json.dumps(pin if key == "pin" else {}))
                    cfg[key], cfg[key+"Sha256"] = str(path), migration.sha(path)
                if first is not None:
                    cfg["leadHistoryFirstDaa"] = first
                if "commonPrefix" in report:
                    cfg["leadHistoryThroughBlock"] = pin["block"]
                app = run / "archive/app"

                def fake_tool(args, **kwargs):
                    flags = ["--lead-history", "110"] if first is not None else []
                    if "commonPrefix" in report:
                        flags += ["--through", pin["block"]]
                    self.assertEqual(args, [cfg["binary"], *flags, app / migration.DATA_DIRECTORY, cfg["profile"], cfg["pin"]])
                    self.assertEqual(kwargs["cwd"], run / "archive")
                    kwargs["stdout"].write(json.dumps(report).encode())
                    return Mock(returncode=0)

                with (patch.object(migration, "prepare_process_limits"),
                      patch.object(migration, "isolated", return_value={"backupReadOnly": True}) as isolate,
                      patch.object(migration, "overlay_copy", return_value=(app, dict(bytes=100, files=2))) as overlay,
                      patch.object(migration, "verify_tree", return_value=100) as verify,
                      patch.object(migration.subprocess, "run", side_effect=fake_tool)):
                    if valid:
                        migration.archive_in_namespace(cfg, run, 10, "a"*64)
                    else:
                        with self.assertRaisesRegex(ValueError, "scope or anchor"):
                            migration.archive_in_namespace(cfg, run, 10, "a"*64)
                isolate.assert_called_once_with(10, backup)
                overlay.assert_called_once_with(run / "archive", cfg)
                verify.assert_called_once_with(backup / "datadir", {})
                self.assertTrue(migration.read(run / "preserved.json")["namespace"]["backupReadOnly"])
                self.assertEqual((run / "receipt.json").exists(), valid)
                if valid:
                    receipt = migration.read(run / "receipt.json")
                    name = "lead-history" if first is not None else "market"
                    self.assertEqual(receipt["reportSha256"], migration.sha(run / f"{name}.json"))
                    self.assertFalse(receipt["activationAllowed"])
                    if first is not None:
                        self.assertFalse((run / "market.json").exists())
                        self.assertEqual(receipt["historyDigest"], history["historyDigest"])
                        self.assertEqual(receipt.get("leadHistoryThroughBlock"), cfg.get("leadHistoryThroughBlock"))
                        self.assertEqual(receipt["unattributedAttempts"], 2)
                        self.assertIs(receipt["ledgerWrites"], False)
                    else:
                        self.assertEqual(receipt["schema"], "misaka.recorded-market-audit/v1")
                        self.assertIs(receipt["marketSettlementVerified"], False)

    def test_lead_history_preflight_and_private_child_require_explicit_mode(self):
        from unittest.mock import Mock, patch
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            path = root / "input.json"
            path.write_text("{}")
            pin, _ = self.lead_report()
            argv = ["audit", "--input", str(path), "--output-parent", str(root), "--lead-history", "110"]
            with (patch.object(sys, "argv", argv), patch.object(sys, "platform", "linux"),
                  patch.object(migration.os, "uname", return_value=Mock(machine="x86_64")),
                  patch.object(migration.os, "umask"), patch.object(migration.signal, "signal"),
                  patch.object(migration, "archive_inputs", return_value=dict(checkpoint=pin, backup="backup")) as inputs,
                  patch.object(migration, "check_space"), patch.object(migration, "tool", return_value="unshare"),
                  patch.object(migration.subprocess, "Popen") as launch, patch("builtins.print") as output):
                migration.main()
                launch.assert_not_called()
                inputs.assert_called_once_with(path, root, first_daa=110)
                self.assertEqual(json.loads(output.call_args.args[0])["firstDaa"], 110)
                argv.append("--execute")
                launch.return_value.wait.return_value = 1
                with self.assertRaisesRegex(SystemExit, "verification failed"):
                    migration.main()
                command = launch.call_args.args[0]
                self.assertEqual(command[-2:], ["--lead-history", "110"])
                self.assertIn("--net", command)
                self.assertIn("--mount", command)
                self.assertNotIn("--market-archive", command)
                argv.append("--market-archive")
                with patch.object(sys, "stderr"), self.assertRaises(SystemExit):
                    migration.main()
                launch.assert_called_once()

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
