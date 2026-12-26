"""Exercise both local entry points with no network, builds or browser access."""
from pathlib import Path
import subprocess
import tempfile
import unittest

OPS = Path(__file__).resolve().parent
ENTRYPOINTS = ("misaka-local-webui-fresh-start.sh", "misaka-local-webui-redeploy.sh")


class LocalWebUiTest(unittest.TestCase):
    def invoke(self, script, *args, **env):
        with tempfile.TemporaryDirectory() as directory:
            # Do not allow the real ssh/rsync/open binaries to resolve.
            for name, body in {
                "dirname": 'echo "${2%/*}"',
                "openssl": 'echo "$MOCK_TOKEN"\nexit "${MOCK_STATUS:-0}"',
                "ssh": 'echo "SSH $*"',
                "rsync": 'echo "SYNC $*"',
                "open": 'echo "OPEN $*"',
            }.items():
                program = Path(directory, name)
                program.write_text("#!/bin/sh\n" + body + "\n")
                program.chmod(0o700)
            return subprocess.run(
                ["/bin/sh", str(OPS / script), *args],
                cwd=directory, env={"PATH": directory, **env}, text=True, capture_output=True,
            )

    def test_options_and_explicit_token(self):
        for script in ENTRYPOINTS:
            with self.subTest(script=script):
                result = self.invoke(script, "192.0.2.1", MISAKA_SETUP_TOKEN="fixture",
                                     MISAKA_NETWORK="testnet-12", MISAKA_SETUP_PORT="9778")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.count("SSH root@192.0.2.1 "), 2)
                self.assertIn("MISAKA_NETWORK='testnet-12'", result.stdout)
                self.assertIn("MISAKA_SETUP_TOKEN='fixture'", result.stdout)
                self.assertIn(f"{OPS.parent.parent}/ root@192.0.2.1:/opt/misakas/", result.stdout)
                self.assertIn("OPEN http://192.0.2.1:9778/setup?token=fixture", result.stdout)

    def test_generated_token(self):
        for script in ENTRYPOINTS:
            with self.subTest(script=script):
                result = self.invoke(script, VPS_IP="192.0.2.2", MOCK_TOKEN="ab" * 24)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn("OPEN http://192.0.2.2:8787/setup?token=" + "ab" * 24, result.stdout)

    def test_missing_input_or_failed_randomness_stops_before_ssh(self):
        for script in ENTRYPOINTS:
            for env, status in [
                ({}, 2),
                ({"VPS_IP": "192.0.2.3", "MOCK_TOKEN": ""}, 1),
                ({"VPS_IP": "192.0.2.3", "MOCK_TOKEN": "ab" * 24, "MOCK_STATUS": "1"}, 1),
            ]:
                with self.subTest(script=script, env=env):
                    result = self.invoke(script, **env)
                    self.assertEqual(result.returncode, status)
                    self.assertNotIn("SSH ", result.stdout)
                    self.assertNotIn("SYNC ", result.stdout)
