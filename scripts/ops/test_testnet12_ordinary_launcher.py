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
            binary.write_bytes(b"#!/bin/sh\nexit 99\n# " + folder.name.encode())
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

    def test_reset_checkpoint_duplicates_and_live_drift_refused(self):
        for bad in ("--configfile=/other", "-C", "-C/other", "-aC/other", "--reset-db", "--reset-db=true", "--yes", launch.previous.NEW_CHECKPOINT,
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
