"""Stage temporary launchers only, without live services or signing keys."""
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_mad2_bundle as fixtures
import testnet12_mad2_stage as stage
from testnet12_mad2_stage import bundle, dispatch, launch


class Staging(TestCase):
    def setUp(self):
        self.fixture = f = fixtures.Bundle()
        self.addCleanup(f.doCleanups)
        f.setUp()
        _, self.previews, self.services, self.inputs = f.f.fleet()
        self.release = f.pins
        bundle.ROOT.chmod(0o700)
        root = Path(self.enterContext(TemporaryDirectory())).resolve()
        (root/"issuer").mkdir(mode=0o700)
        self.enterContext(patch.object(dispatch, "PACKET", root/"issuer"/"first"/"heartbeat.json"))
        self.unit = self.enterContext(patch.object(bundle.service_unit, "observe",
                                                   return_value=dict(pid=101, generation="first")))

    def install(self, unit):
        self.fixture.f.install_fixture(unit)
        self.fixture.f.local["service"] = self.services[unit]["service"]
        return next(p for p in self.previews if p["unit"] == unit)

    def prepare(self, row):
        return stage.stage(row["unit"], self.inputs["pins"], self.release, row, self.inputs["tip"])

    def test_four_previews_and_replay(self):
        rows = {}
        for unit in self.services:
            row = self.install(unit)
            rows[unit] = self.prepare(row)
            self.assertEqual(rows[unit], self.prepare(row))
            self.assertFalse((bundle.ROOT/"start-mad2").exists())
            self.assertFalse(rows[unit]["signingAuthorized"])
            (launch.NEW/"start-candidate").unlink()
        self.assertFalse(dispatch.PACKET.exists())

        def match():
            return stage.match(rows, self.services, self.previews, deepcopy(self.services),
                               release=self.release, **self.inputs)
        self.assertEqual(set(match()), set(self.services))
        original = rows[launch.IBM]
        for change in (dict(launcherSha256=rows[launch.RELAY]["launcherSha256"]),
                       dict(review=rows[launch.RELAY]["review"]),
                       dict(release=dict(self.release, misaka="c"*64)), dict(activationAllowed=True)):
            rows[launch.IBM] = original | change
            self.assertRaises(ValueError, match)
        rows.pop(launch.IBM)
        self.assertRaises(ValueError, match)

    def test_mismatched_tip_or_service(self):
        row = self.install(launch.IBM)
        self.assertRaises(ValueError, self.prepare, dict(row, tipSha256="a"*64))
        self.assertRaises(ValueError, self.prepare, dict(row, activationDaa=row["activationDaa"]+1))
        self.unit.side_effect = [self.unit.return_value, dict(pid=101, generation="second")]
        self.assertRaisesRegex(ValueError, "changed ordinary", self.prepare, row)

    def test_stale_template_or_existing_packet(self):
        row = self.install(launch.IBM)
        with patch.object(stage, "check_local_sample", side_effect=ValueError("stale parent")):
            self.assertRaisesRegex(ValueError, "stale parent", self.prepare, row)
        self.assertFalse((bundle.ROOT/"start-mad2").exists())
        dispatch.PACKET.write_bytes(b"prior")
        self.assertRaisesRegex(ValueError, "nonempty heartbeat", self.prepare, row)
        self.assertEqual(dispatch.PACKET.read_bytes(), b"prior")

    def test_no_launcher_replacement(self):
        row = self.install(launch.RELAY)
        result = self.prepare(row)
        preview = bundle.ROOT / ("preview-"+result["launcherSha256"])
        preview.chmod(0o700)
        self.assertRaisesRegex(ValueError, "unsafe staged", self.prepare, row)
        preview.write_bytes(b"changed")
        self.assertRaisesRegex(ValueError, "file digest", self.prepare, row)
        self.assertEqual(preview.read_bytes(), b"changed")
        (bundle.ROOT/"start-mad2").touch()
        self.assertRaisesRegex(ValueError, "prior integrated", self.prepare, row)
