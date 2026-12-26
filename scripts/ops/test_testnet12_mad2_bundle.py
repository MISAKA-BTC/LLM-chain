"""Fake executables and service observations, no public node or secrets."""
from copy import deepcopy
from hashlib import sha256
import unittest
from unittest.mock import patch

import test_testnet12_mad2_handoff as handoff
import testnet12_mad2_bundle as bundle
from testnet12_mad2_bundle import launch
import testnet12_mad2_running as running


class Bundle(unittest.TestCase):
    def setUp(self):
        f = self.f = handoff.Handoff()
        self.addCleanup(f.doCleanups)
        f.setUp()
        self.enterContext(patch.object(bundle, "ROOT", launch.NEW.parent / "integration"))
        bundle.ROOT.mkdir()
        self.pins = {}
        for name in ("misaka", "kaspad", "misaka-dnsseeder"):
            path = bundle.ROOT / name
            if name == "misaka-dnsseeder":
                path.write_text((launch.NEW / name).read_text().replace(launch.CANDIDATE, bundle.SOURCE))
            else:
                path.write_text(name + bundle.SOURCE)
            path.chmod(0o700)
            self.pins[name] = sha256(path.read_bytes()).hexdigest()

    def test_parallel_release_checks_refuse_each_bad_file(self):
        from threading import Barrier
        for name in self.pins:
            with self.subTest(name=name):
                barrier = Barrier(3, timeout=5)
                check = launch.check_file
                def simultaneous(path, digest, commit):
                    barrier.wait()
                    return check(path, digest, commit)
                with patch.object(launch, "check_file", side_effect=simultaneous):
                    self.assertRaisesRegex(ValueError, "file digest mismatch", bundle.check_release,
                                           dict(self.pins, **{name: "1"*64}))

    def test_release_and_ordinary_review_join_before_integrated_decode(self):
        from threading import Barrier
        both = Barrier(2, timeout=5)
        def reject(pins):
            both.wait()
            raise ValueError("bad release")
        def ordinary(*args, **kwargs):
            both.wait()
            return "old", {}, {}
        prior = dict.fromkeys(("node", "seeder", "profile", "native", "tip"), "a"*64)
        with patch.object(bundle, "check_release", side_effect=reject), patch.object(
                bundle, "reviewed_script", side_effect=ordinary), patch.object(bundle.subprocess, "run") as run:
            self.assertRaisesRegex(ValueError, "bad release", bundle.prepare, launch.IBM, prior,
                                   self.pins, sha256(b"old").hexdigest())
            run.assert_not_called()

    def test_integrated_handoff_all_units(self):
        _, previews, ordinary, inputs = self.f.fleet()
        live, launchers = {}, {}
        proc = bundle.ROOT / "proc"
        (proc / "123").mkdir(parents=True)
        observed = self.enterContext(patch.object(bundle.service_unit, "observe",
                                                  return_value=dict(pid=123, generation="first")))
        for row in previews:
            unit = row["unit"]
            self.f.install_fixture(unit)
            args = unit, inputs["pins"], self.pins, row["launcherPreviewSha256"]
            script, identity, _ = bundle.prepare(*args)
            self.assertEqual(f"export {bundle.ENV}=" in script, unit == launch.IBM)
            self.assertIn(f"BIN={bundle.ROOT}/kaspad\n", script)
            path = bundle.ROOT / "start-mad2"
            path.write_text(script)
            launchers[unit] = sha256(script.encode()).hexdigest()
            service = deepcopy(ordinary[unit]["service"])
            service["generationSha256"] = sha256(("next"+unit).encode()).hexdigest()
            env = f"{bundle.ENV}={bundle.PACKET}" if unit == launch.IBM else ""
            (proc / "123" / "environ").write_text(env)
            with patch.object(launch, "_live_arguments", return_value=(123, launch.capture(script))), \
                    patch.object(bundle, "profile_observation", return_value=service), \
                    patch.object(bundle, "Path", return_value=proc):
                live[unit] = bundle.inspect(*args, launchers[unit])
                observed.assert_called_with(unit, integrated=True)
                observed.side_effect = [observed.return_value, dict(pid=123, generation="second")]
                self.assertRaisesRegex(ValueError, "service changed", bundle.inspect, *args, launchers[unit])
                observed.side_effect = None
            (launch.NEW / "start-candidate").unlink()
        snap = deepcopy(self.f.tip["before"])
        for row in [snap["checkpoint"], *snap["nodes"]]:
            row.update(identity)
        report = dict(before=snap, after=deepcopy(snap))
        with patch.object(running.follow, "collect", return_value=report) as reader:
            def collect(**changes):
                pins = dict(release=self.pins, launchers=launchers) | changes
                return running.collect([], [], lambda: deepcopy(live), previews, ordinary_before=ordinary,
                                       ordinary_after=ordinary, **inputs, **pins)
            self.assertEqual(collect()["matchedServices"], 4)
            submission = dict(importEpoch=live[launch.IBM]["service"]["importEpoch"])
            self.assertEqual(collect(submission=submission)["matchedServices"], 4)
            self.assertIs(reader.call_args.kwargs["submission"], submission)
            self.assertRaisesRegex(ValueError, "issuer epoch", collect,
                                   submission=dict(importEpoch=submission["importEpoch"]+1))
            self.assertRaises(ValueError, collect, release=None)
            self.assertRaises(ValueError, collect, release=dict(self.pins, misaka="1"*64))
            self.assertRaises(ValueError, collect, launchers=dict.fromkeys(launchers, "1"*64))

    def test_only_single_producer_may_read_packet(self):
        item = f"{bundle.ENV}={bundle.PACKET}".encode()
        bundle.packet_environment(launch.IBM, item + b"\0")
        for data in (b"", item+b"1", item+b"\0"+item, item+b"\0"+bundle.LEGACY.encode()+b"="):
            self.assertRaises(ValueError, bundle.packet_environment, launch.IBM, data)
        self.assertRaises(ValueError, bundle.packet_environment, launch.RELAY, item)

    def test_old_source_or_untrusted_binary(self):
        self.assertRaises(ValueError, bundle.check_release, dict(self.pins, kaspad="1"*64))
        (bundle.ROOT / "misaka").chmod(0o722)
        self.assertRaises(ValueError, bundle.check_release, self.pins)
