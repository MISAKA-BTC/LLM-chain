"""Synthetic units and files only. No running service required."""
from contextlib import ExitStack
import hashlib
import os
import subprocess
from pathlib import Path
import shlex
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import testnet12_ordinary_launcher as launch
import testnet12_ordinary_service as service


def digest(data):
    return hashlib.sha256(data).hexdigest()


class OrdinaryLauncher(unittest.TestCase):
    def setUp(self):
        stack = ExitStack()
        self.addCleanup(stack.close)
        root = Path(stack.enter_context(tempfile.TemporaryDirectory())).resolve()
        self.old, self.new = root / "old", root / "new"
        self.old.mkdir()
        self.new.mkdir()
        stack.enter_context(patch.object(launch, "OLD", self.old))
        stack.enter_context(patch.object(launch, "NEW", self.new))
        stack.enter_context(patch.object(launch, "TEMPLATES", launch.TEMPLATES.copy()))
        for folder in (self.old, self.new):
            binary = folder / "kaspad"
            commit = launch.ORIGINAL if folder == self.old else launch.CANDIDATE
            binary.write_bytes(b"#!/bin/sh\nexit 99\n# " + commit.encode())
            binary.chmod(0o700)
        stack.enter_context(patch.object(launch.previous, "NODE", digest((self.old / "kaspad").read_bytes())))
        self.sha = digest((self.new / "kaspad").read_bytes())
        profile = self.old / "profile.json"
        profile.write_bytes(b"fixture")
        stack.enter_context(patch.object(launch.previous, "PROFILE", digest(profile.read_bytes())))
        declarations = self.old / "declarations"
        declarations.mkdir()
        manifest = b""
        self.inputs = [f"--override-params-file={profile}"]
        for tag in "abc":
            cid = tag * 128
            path = declarations / (cid + ".declaration")
            path.write_bytes(tag.encode())
            self.inputs.append(f"--palw-class-carriage={cid}:{path}")
            manifest += f"{digest(path.read_bytes())}  {path.name}\n".encode()
        (declarations / "SHA256SUMS").write_bytes(manifest)
        stack.enter_context(patch.object(launch, "MANIFEST", digest(manifest)))
        self.observe = stack.enter_context(patch.object(service, "observation", return_value={}))
        self.live = stack.enter_context(patch.object(launch, "live_arguments"))

    def fixture(self, unit, extra=()):
        old_sha = launch.previous.NODE
        guard = ('[[ $(sha256sum "$BIN" | cut -d" " -f1) == ' + old_sha + ' ]] || exit 78'
                 if unit == launch.RELAY else
                 f'EXPECT_SHA={old_sha}\ngot=$(sha256sum "$BIN" | cut -d" " -f1)\n'
                 'if [ "$got" != "$EXPECT_SHA" ]; then exit 78; fi')
        args = ["--testnet", "--netsuffix=12", "--yes", "--appdir=/example with spaces", *extra]
        if unit == launch.IBM:
            args.append(launch.previous.NEW_CHECKPOINT)
        script = (f"#!/bin/bash\nset -u\nBIN={self.old}/kaspad\n{guard}\n"
                  f"ARGS=(\n{shlex.join(args)}\n)\nARGS+=({shlex.join(self.inputs)})\n"
                  + launch.previous.FINAL_EXEC + "\n")
        (self.old / "start-candidate").write_text(script)
        launch.TEMPLATES[unit] = digest(script.encode())
        self.live.return_value = (1234, [v.encode() for v in args + self.inputs])
        return script

    def test_four_pinned_shapes_keep_every_other_argument_and_never_overwrite(self):
        for unit in launch.TEMPLATES:
            with self.subTest(unit=unit):
                original = self.fixture(unit)
                launch.stage(unit, self.sha)
                output = self.new / "start-candidate"
                self.assertEqual(output.stat().st_mode & 0o777, 0o700)
                result = output.read_text()
                self.assertIn(f"BIN={self.new}/kaspad\n", result)
                self.assertEqual(result.count(self.sha), 1)
                self.assertNotIn(launch.previous.NODE, result)
                self.assertNotIn("--yes", result)
                self.assertEqual(launch.capture(result), [a for a in self.live.return_value[1] if a != b"--yes"])
                with self.assertRaises(FileExistsError):
                    launch.stage(unit, self.sha)
                self.assertEqual(output.read_text(), result)
                self.assertEqual((self.old / "start-candidate").read_text(), original)
                output.unlink()

    def test_inspect_original_and_candidate_on_all_units(self):
        for unit in launch.TEMPLATES:
            with self.subTest(unit=unit):
                self.fixture(unit)
                before = launch.inspect_running(unit, launch.ORIGINAL, launch.previous.NODE)
                self.assertFalse((self.new / "start-candidate").exists())
                self.assertEqual(before["launcherSha256"], launch.TEMPLATES[unit])
                launch.stage(unit, self.sha)
                pid, args = self.live.return_value
                self.live.return_value = pid, [a for a in args if a != b"--yes"]
                after = launch.inspect_running(unit, launch.CANDIDATE, self.sha)
                self.assertEqual(after["sourceCommit"], launch.CANDIDATE)
                self.assertEqual(after["binarySha256"], self.sha)
                self.assertEqual(before["profileSha256"], after["profileSha256"])
                self.assertEqual(before["declarationsSha256"], after["declarationsSha256"])
                self.assertFalse(after["deploymentAuthorized"] or after["activationAllowed"])
                self.assertNotIn("appdir", str(after))
                self.live.assert_called_with(unit, self.new)
                (self.new / "start-candidate").unlink()

    def test_matching_digest_does_not_make_the_baseline_the_current_build(self):
        self.fixture(launch.RELAY)
        baseline = "846fca09e88e2e9de623207d595047a1b255fb17"
        self.assertEqual(launch.CANDIDATE, "7ad4e4638f3aba175d4fbdded8594f1297669093")
        with self.assertRaisesRegex(ValueError, "unknown ordinary source"):
            launch.inspect_running(launch.RELAY, baseline, self.sha)
        data = b"old candidate " + baseline.encode()
        (self.new / "kaspad").write_bytes(data)
        with self.assertRaisesRegex(ValueError, "embedded source commit"):
            launch.stage(launch.RELAY, digest(data))
        self.assertFalse((self.new / "start-candidate").exists())

    def test_old_candidate_and_mislabelled_binary_are_refused(self):
        self.fixture(launch.RELAY)
        with self.assertRaisesRegex(ValueError, "unknown ordinary source"):
            launch.inspect_running(launch.RELAY, "d423c70c4d2844ccdb5a9c25bce7171e1a91daa2", self.sha)
        with self.assertRaisesRegex(ValueError, "wrong original digest"):
            launch.inspect_running(launch.RELAY, launch.ORIGINAL, self.sha)
        data = b"wrong " + launch.CANDIDATE[:9].encode()
        (self.new / "kaspad").write_bytes(data)
        with self.assertRaisesRegex(ValueError, "embedded source commit"):
            launch.stage(launch.RELAY, digest(data))
        self.live.assert_not_called()

    def test_inspect_rejects_argument_launcher_and_pid_changes(self):
        self.fixture(launch.RELAY)
        launch.stage(launch.RELAY, self.sha)
        with self.assertRaisesRegex(ValueError, "running arguments"):
            launch.inspect_running(launch.RELAY, launch.CANDIDATE, self.sha)
        pid, args = self.live.return_value
        clean = [a for a in args if a != b"--yes"]
        self.live.return_value = pid, clean
        script = self.new / "start-candidate"
        script.write_bytes(script.read_bytes() + b"# drift")
        with self.assertRaisesRegex(ValueError, "file digest"):
            launch.inspect_running(launch.RELAY, launch.CANDIDATE, self.sha)
        self.live.side_effect = [(pid, args), (pid + 1, args)]
        with self.assertRaisesRegex(ValueError, "service changed"):
            launch.inspect_running(launch.RELAY, launch.ORIGINAL, launch.previous.NODE)

    def test_reset_checkpoint_duplicates_and_live_drift_refused(self):
        for bad in ("--rocksdb-wal-dir=/external", "--configfile=/other", "-C", "-C/other", "-aC/other", "--reset-db", "--reset-db=true", "--yes", launch.previous.NEW_CHECKPOINT,
                    "--override-params-file=/other", "--palw-class-carriage=wrong"):
            self.fixture(launch.RELAY, [bad])
            with self.assertRaises(ValueError):
                launch.stage(launch.RELAY, self.sha)
        self.fixture(launch.IBM)
        self.live.return_value[1].append(b"--utxoindex")
        with self.assertRaisesRegex(ValueError, "running arguments"):
            launch.stage(launch.IBM, self.sha)
        self.assertFalse((self.new / "start-candidate").exists())

    def test_template_and_input_hashes_checked_before_shell(self):
        self.fixture(launch.IBM)
        with patch.object(launch, "capture") as capture:
            for path in (self.new / "kaspad", self.old / "kaspad", self.old / "profile.json",
                         self.old / "start-candidate", *(self.old / "declarations").iterdir()):
                data = path.read_bytes()
                path.write_bytes(data + b"x")
                with self.assertRaises(ValueError):
                    launch.stage(launch.IBM, self.sha)
                path.write_bytes(data)
            capture.assert_not_called()

    def test_pid_change_aborts_before_publication(self):
        self.fixture(launch.RELAY)
        self.live.side_effect = [self.live.return_value, (9876, self.live.return_value[1])]
        with self.assertRaisesRegex(ValueError, "service changed"):
            launch.stage(launch.RELAY, self.sha)
        self.assertFalse((self.new / "start-candidate").exists())

    def test_inherited_relay_checkpoint_is_rebound_for_upgrade_and_recovery(self):
        self.fixture(launch.RELAY)
        for is_recovery in (False, True):
            launch.stage(launch.RELAY, self.sha, recovery=is_recovery)
            text = (self.new / ("recover-v8" if is_recovery else "start-candidate")).read_text()
            # Replace the final exec with a read of the effective exported value.
            command = launch.previous.replace_once(text, launch.previous.FINAL_EXEC,
                                                   "printenv " + launch.ENV_CHECKPOINT)
            for value in (launch.STALE_CHECKPOINT, launch.CURRENT_CHECKPOINT, "unknown"):
                with patch.dict(os.environ, {launch.ENV_CHECKPOINT: value}):
                    result = subprocess.run(["bash", "-s"], input=command, text=True, capture_output=True)
                if value == "unknown":
                    self.assertEqual(result.returncode, 78)
                else:
                    self.assertEqual(result.returncode, 0)
                    self.assertEqual(result.stdout.strip(), launch.CURRENT_CHECKPOINT)
                    self.assertEqual(value.split(":")[:2], result.stdout.strip().split(":")[:2])

    def test_effective_environment_and_process_generation(self):
        for folder, value in [(self.old, launch.STALE_CHECKPOINT), (self.new, launch.CURRENT_CHECKPOINT)]:
            env = f"{launch.ENV_CHECKPOINT}={value}".encode()
            launch.check_environment(launch.RELAY, folder, env)
            for bad in (b"", env+b"x", env+b"\0"+env, env+b"\0KASPAD_ROCKSDB_WAL_DIR=/other"):
                with self.assertRaises(ValueError):
                    launch.check_environment(launch.RELAY, folder, bad)
            with self.assertRaises(ValueError):
                launch.check_environment(launch.IBM, folder, env)
        self.fixture(launch.IBM)
        self.observe.side_effect = [{"generationSha256": "a"*64}, {"generationSha256": "b"*64}]
        with self.assertRaisesRegex(ValueError, "identity changed"):
            launch.inspect_running(launch.IBM, launch.ORIGINAL, launch.previous.NODE)

    def test_recovery_guards_include_config_file(self):
        for unit in launch.TEMPLATES:
            self.fixture(unit)
            launch.stage(unit, self.sha, recovery=True)
            output = self.new / "recover-v8"
            script = output.read_text()
            self.assertIn(f"BIN={self.old}/kaspad", script)
            self.assertIn(launch.previous.NODE, script)
            self.assertNotIn("--yes", script)
            for var in ("KASPAD_CONFIGFILE", "KASPAD_RESET_DB", "KASPAD_NONINTERACTIVE"):
                with patch.dict(os.environ, {var: "unexpected"}), self.assertRaises(subprocess.CalledProcessError):
                    launch.capture(script)
            output.unlink()

    def test_explicit_recovery_inspection_on_all_units(self):
        for unit in launch.TEMPLATES:
            with self.subTest(unit=unit):
                self.fixture(unit)
                launch.stage(unit, self.sha, recovery=True)
                output = self.new / "recover-v8"
                pid, args = self.live.return_value
                self.live.return_value = pid, [arg for arg in args if arg != b"--yes"]
                outcome = launch.inspect_running(unit, launch.ORIGINAL, launch.previous.NODE, recovered=True)
                self.live.assert_called_with(unit, self.old, recovered=True)
                self.assertEqual(outcome["launcherSha256"], digest(output.read_bytes()))
                self.assertEqual(outcome["sourceCommit"], launch.ORIGINAL)
                self.assertEqual(outcome["binarySha256"], launch.previous.NODE)
                self.assertTrue(outcome["recoveredLauncher"])
                self.assertFalse(outcome["snapshotVerified"])
                self.assertFalse(outcome["inheritedCheckpointMismatch"])
                with self.assertRaisesRegex(ValueError, "running arguments differ"):
                    launch.inspect_running(unit, launch.ORIGINAL, launch.previous.NODE)
                with self.assertRaisesRegex(ValueError, "original source"):
                    launch.inspect_running(unit, launch.CANDIDATE, self.sha, recovered=True)
                with self.assertRaisesRegex(ValueError, "wrong original digest"):
                    launch.inspect_running(unit, launch.ORIGINAL, self.sha, recovered=True)
                output.write_bytes(output.read_bytes() + b"# drift\n")
                with self.assertRaisesRegex(ValueError, "file digest mismatch"):
                    launch.inspect_running(unit, launch.ORIGINAL, launch.previous.NODE, recovered=True)
                output.unlink()
