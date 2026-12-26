"""Use temporary synthetic hosts. No real SSH, chain, keys or unit changes."""
from copy import deepcopy
from unittest import TestCase
from unittest.mock import Mock, patch

import test_testnet12_mad2_stage as fixtures
import testnet12_mad2_native_worker as worker
import testnet12_mad2_native_fleet as fleet
from testnet12_mad2_native_worker import digest, launch


class NativeFleet(TestCase):
    def setUp(self):
        self.f = f = fixtures.Staging()
        self.addCleanup(f.doCleanups)
        f.setUp()
        self.data = f.inputs
        self.pins = self.data["pins"]
        self.host = host = f.fixture.f
        launch.NEW.chmod(0o700)
        host.path.chmod(0o600)
        self.manifest = launch.NEW / f"mad2-seats-{worker.SERVICE_MANIFEST}.json"
        self.manifest.write_bytes(worker.setup.SERVICE_SEATS.read_bytes())
        self.review = dict(stageId="12"*64, profileSha256=self.pins["profile"], tipSha256=self.pins["tip"],
                           candidate=host.tip["candidate"])
        self.enterContext(patch.object(worker.setup, "prepare", return_value=(self.data["profile"], self.review)))
        self.unit = launch.IBM

    def start(self, unit, *, live=True):
        self.f.install(unit)
        self.host.local.update(self.f.services[unit])
        self.host.local["launcherSha256"] = digest((launch.NEW / "start-candidate").read_bytes())
        self.host.fixture.observe.return_value = self.host.local["service"]
        self.host.fixture.live.return_value = (101, launch.capture((launch.NEW / "start-candidate").read_text()))
        peer = digest(self.host.local["service"]["peer"].encode())
        return worker.Native(unit, peer, self.pins["node"], self.pins["seeder"], self.f.release if live else None)

    def evaluate(self, reader):
        return reader.evaluate(self.data["tip"], 31004)

    def test_four_staged_hosts_and_final_barrier(self):
        channels = {}
        for unit in fleet.PORTS:
            reader = self.start(unit)
            result = deepcopy(self.evaluate(reader))
            self.assertFalse(result["staged"]["activationAllowed"])
            channels[unit] = Mock(peer=reader.peer, epoch=result["before"]["service"]["importEpoch"], tracked=True)
            channels[unit].read.return_value = dict(
                block=self.host.tip["before"]["checkpoint"]["block"], peerSha256=reader.peer,
                importEpoch=channels[unit].epoch, feeInputsSha256=fleet.window.FEE_INPUTS,
                tracked=dict(balancesSha256=fleet.window.balances.BALANCES,
                             parentsSha256=fleet.window.balances.digest(self.host.view["candidate"]["parents"])),
                viewSha256=fleet.window.balances.digest(self.host.view), signingAuthorized=False, activationAllowed=False)
            channels[unit].evaluate.return_value = result
            self.assertRaisesRegex(ValueError, "consumed", self.evaluate, reader)
            (launch.NEW / "start-candidate").unlink()
        self.assertFalse((worker.bundle.ROOT / "start-mad2").exists())
        snapshot = dict(tip=self.data["tip"], profile=self.data["profile"], review=self.review)
        final = dict(block="1"*128, daa=31000, virtual=31004, parents=["1"*128])
        def collect():
            return fleet.collect(channels, channels, self.data["original"], self.pins["node"],
                                 self.pins["seeder"], self.f.release, 31004)
        with patch.object(fleet.window, "capture", return_value=snapshot), \
             patch.object(fleet, "prepare", return_value=(snapshot["profile"], self.review)), \
             patch.object(fleet.window, "scan", return_value=[final]*4):
            with patch.object(channels[self.unit], "epoch", 99):
                self.assertRaisesRegex(ValueError, "import since CLI", collect)
                for channel in channels.values():
                    channel.evaluate.assert_not_called()
            with patch.object(channels[self.unit], "tracked", False):
                self.assertRaisesRegex(ValueError, "missing final reward", collect)
                channels[self.unit].evaluate.assert_not_called()
            checked = collect()
            value = channels[self.unit].read.return_value
            for key in ("peerSha256", "feeInputsSha256", "tracked", "viewSha256", "block", "importEpoch"):
                with self.subTest(field=key), patch.dict(value, {key: False}):
                    self.assertRaisesRegex(ValueError, "different final", collect)
            self.assertEqual(set(checked["launchers"]), set(fleet.PORTS))
            self.assertEqual(checked["pins"], self.pins)
            with patch.dict(final, block="f"*128):
                self.assertRaisesRegex(ValueError, "expired after", collect)
            item = channels[self.unit].evaluate.return_value
            with patch.dict(item, native="a1"):
                self.assertRaisesRegex(ValueError, "different native", collect)
            with patch.dict(item, staged=None):
                self.assertRaisesRegex(ValueError, "wrong boundary", collect)

    def test_reject_expired_candidate_before_profile_write(self):
        self.host.path.unlink()
        reader = self.start(self.unit)
        with patch.object(worker.handoff.tip_reader, "sample", return_value=self.host.view | {"history":{}}):
            self.assertRaisesRegex(ValueError, "expired local", self.evaluate, reader)
        self.assertFalse(self.host.path.exists())

    def test_rehearsal_cannot_write_preview_or_profile(self):
        reader = self.start(self.unit, live=False)
        self.host.path.unlink()
        with patch.object(worker, "decode", return_value=self.data["native"]), patch.object(worker, "stage") as stage:
            result = self.evaluate(reader)
            stage.assert_not_called()
        self.assertIsNone(result["staged"])
        self.assertFalse(self.host.path.exists())
        self.assertFalse(list(worker.bundle.ROOT.glob("preview-*")))

    def test_use_pinned_host_manifest_without_checkout(self):
        reader = self.start(self.unit, live=False)
        with patch.object(worker.setup, "SERVICE_SEATS", None), patch.object(worker, "decode", return_value=self.data["native"]):
            self.evaluate(reader)
            self.assertEqual(worker.setup.prepare.call_args.kwargs["manifest"], self.manifest.read_bytes())
        self.manifest.write_bytes(b"{}")
        self.assertRaisesRegex(ValueError, "file digest", worker.Native, self.unit, reader.peer, reader.node, reader.seeder, None)

    def test_changed_service_arguments_or_inputs_after_early_review(self):
        reader = self.start(self.unit, live=False)
        check = reader.prepared.verify
        args = (self.unit, reader.node)
        self.assertRaisesRegex(ValueError, "different ordinary host", check, launch.RELAY, reader.node)
        with patch.object(launch, "live_arguments", return_value=(101, [b"--reset-db"])):
            self.assertRaisesRegex(ValueError, "changed live arguments", check, *args)
        with patch("testnet12_ordinary_service.observation", return_value=self.host.local["service"] | {"importEpoch": 11}):
            self.assertRaisesRegex(ValueError, "changed ordinary peer", check, *args)
        for path in (launch.NEW / "start-candidate", launch.OLD / "profile.json", launch.NEW / "kaspad",
                     launch.OLD / "kaspad", launch.OLD / "start-candidate"):
            original = path.read_bytes()
            path.write_bytes(original + b"x")
            with self.assertRaises(ValueError):
                check(*args)
            path.write_bytes(original)
        self.assertEqual(check(*args), reader.before)

    def test_existing_wrong_profile_preserved(self):
        reader = self.start(self.unit)
        self.host.path.write_bytes(b"prior")
        self.assertRaisesRegex(ValueError, "file digest", self.evaluate, reader)
        self.assertEqual(self.host.path.read_bytes(), b"prior")

    def test_stale_ordinary_generation(self):
        reader = self.start(self.unit)
        self.f.unit.return_value = dict(pid=999, generation="different")
        self.assertRaisesRegex(ValueError, "ordinary service changed", self.evaluate, reader)

    def test_subset_cannot_stage(self):
        with self.assertRaisesRegex(ValueError, "all four"):
            with fleet.connect("a"*40, {self.unit:["ssh","mock"]}, {self.unit:"b"*64},
                               "c"*64, "d"*64, release=self.f.release):
                self.fail("unexpected connection")


class FailureReport(TestCase):
    def test_only_fixed_reasons(self):
        host = Mock(phase="stage")
        for error, code in [(ValueError("different_kernel_owner"), "moved"), (OSError("private"), "stage")]:
            host.evaluate.side_effect = error
            self.assertEqual(worker.evaluate_once(host, dict(tip="ab", activation=1)), dict(rejected=code))

    def test_distinguish_clock_from_view_and_import(self):
        host = Mock()
        for phase, reason, expected in (
            ("sink_changed", "different_kernel_owner", "sink_changed"),
            ("import_changed", "kernel_owner_changed", "import_changed"),
            ("virtual_changed", "different_kernel_owner", "virtual_changed"),
            ("local_after", "local_tip_view_changed", "final_view_changed"),
            ("candidate", "changed_mad2_virtual_parents", "parents_changed"),
        ):
            host.phase = phase
            host.evaluate.side_effect = ValueError(reason)
            self.assertEqual(worker.evaluate_once(host, dict(tip="ab", activation=1)), dict(rejected=expected))

    def test_all_results_retained_on_partial_failure(self):
        hosts = {u: Mock() for u in "abcd"}
        hosts["a"].evaluate.side_effect = ValueError("private")
        hosts["b"].evaluate.return_value = dict(rejected="moved")
        hosts["c"].evaluate.return_value = dict(rejected="private")
        hosts["d"].evaluate.return_value = dict(unit="d")
        archive = Mock()
        with self.assertRaisesRegex(ValueError, "a unconfirmed, b moved, c unknown"):
            fleet.read(hosts, b"tip", 1, archive=archive)
        archive.host.assert_called_once_with("d", dict(unit="d"))
        archive.rejections.assert_called_once_with(dict(a="unconfirmed", b="moved", c="unknown"))
        for host in hosts.values():
            host.evaluate.assert_called_once()
