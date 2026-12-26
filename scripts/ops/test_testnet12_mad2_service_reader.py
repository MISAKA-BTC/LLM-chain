"""Exercise repeated inspections on temporary binaries and mock process/service metadata only."""
from copy import deepcopy
from hashlib import sha256
from io import BytesIO, StringIO
from unittest import TestCase
from unittest.mock import Mock, patch

import test_testnet12_mad2_bundle as fixture
import testnet12_mad2_service_reader as worker
import testnet12_mad2_service_fleet as fleet
from testnet12_mad2_bundle import launch
from testnet12_mad2_payments import canonical, document

bundle = worker.bundle


class ReadService(TestCase):
    def setUp(self):
        f = fixture.Bundle()
        self.addCleanup(f.doCleanups)
        f.setUp()
        _, previews, ordinary, inputs = f.f.fleet()
        unit = self.unit = launch.IBM
        row = next(p for p in previews if p["unit"] == unit)
        f.f.install_fixture(unit)
        args = (unit, inputs["pins"], f.pins, row["launcherPreviewSha256"])
        script, _, _ = bundle.prepare(*args)
        path = bundle.ROOT/"start-mad2"
        path.write_text(script)
        digest = sha256(script.encode()).hexdigest()
        proc = bundle.ROOT/"proc"
        (proc/"123").mkdir(parents=True)
        self.env = proc/"123"/"environ"
        self.env.write_text(f"exported=0\0{bundle.ENV}={bundle.PACKET}\0")
        self.svc = deepcopy(ordinary[unit]["service"])
        self.svc["generationSha256"] = "1"*64
        self.observe = self.enterContext(patch.object(bundle.service_unit, "observe",
                                                      return_value=dict(pid=123, generation="first")))
        self.enterContext(patch.object(bundle, "profile_observation", side_effect=lambda *args: deepcopy(self.svc)))
        self.enterContext(patch.object(bundle, "Path", return_value=proc))
        self.process = self.enterContext(patch.object(launch, "_live_arguments",
                                                       return_value=(123, launch.capture(script))))
        original = sha256((launch.NEW/"start-candidate").read_bytes()).hexdigest()
        self.enterContext(patch.dict(bundle.service_unit.PINS, {unit: ("unused",original)}))
        self.reference = bundle.inspect(*args, digest)
        self.reader = worker.IntegratedReview(*args, digest)
        self.profile = f.f.path

    def test_fresh_service_matches_full_inspector_without_repeating_shell_capture(self):
        with patch.object(launch, "capture", side_effect=AssertionError("repeated capture")):
            self.observe.reset_mock()
            self.assertEqual(self.reader.verify(), self.reference)
            self.assertEqual(self.reader.verify(), self.reference)
            self.assertEqual(self.observe.call_count, 4)

    def test_file_changes_on_repeated_inspection(self):
        for p in [bundle.ROOT/k for k in ("kaspad","misaka","misaka-dnsseeder","start-mad2")] + [
                self.profile, launch.NEW/"start-candidate", launch.NEW/"misaka-dnsseeder", launch.OLD/"profile.json"]:
            orig = p.read_bytes()
            p.write_bytes(orig + b"x")
            with self.subTest(path=p.name), self.assertRaises(ValueError):
                self.reader.verify()
            p.write_bytes(orig)

    def test_process_change_between_and_within_rounds(self):
        self.svc["generationSha256"] = "2"*64
        with self.assertRaisesRegex(ValueError, "generation changed"):
            self.reader.verify()
        self.svc["generationSha256"] = "1"*64
        self.observe.side_effect = [self.observe.return_value,dict(pid=123,generation="other")]
        with self.assertRaisesRegex(ValueError, "service changed"):
            self.reader.verify()

    def test_inbox_and_arguments_must_be_rechecked(self):
        with patch.object(self.process, "return_value", (123, [b"--other"])), self.assertRaises(ValueError):
            self.reader.verify()
        self.env.write_bytes(b"")
        with self.assertRaises(ValueError):
            self.reader.verify()


class Protocol(TestCase):
    def test_no_inputs_besides_sequential_inspection(self):
        request = canonical(dict(seq=0, action="inspect", block=None))+b"\n"
        for bad in (request, request.replace(b"inspect",b"issue"), request.replace(b"null",b"1"), b"{}\n"):
            out = StringIO()
            read = Mock(return_value=dict(checked=True))
            with patch.object(worker,"initialize",return_value=read), self.assertRaises(ValueError):
                worker.serve({}, BytesIO(request+bad), out)
            read.assert_called_once()
            self.assertEqual(document(out.getvalue().splitlines()[1].encode()),dict(seq=0,result=dict(checked=True)))

    def test_rehearsal_cannot_open_partial_successor_or_mix_entries(self):
        u = launch.IBM
        with self.assertRaises(ValueError), fleet.connect("1"*40,{u:["ssh","test"]},{u:"2"*64},{u:{}}):
            self.fail("partial service accepted")
        with self.assertRaises(ValueError):
            fleet.transport.pack({}, {}, services=True, recheck=True)

    def test_controller_rechecks_generation_and_closes_after_error(self):
        unit = launch.IBM
        c = Mock()
        reply = dict(unit=unit, deploymentAuthorized=False, activationAllowed=False,
                     service=dict(peer="peer", generationSha256="a"*64))
        c.read.side_effect = [reply,dict(reply,service=dict(peer="peer",generationSha256="b"*64))]
        with patch.object(fleet, "ServiceChannel", return_value=c), patch.object(fleet.transport, "sources",return_value={}):
            with fleet.connect("1"*40,{unit:["ssh","test"]},{unit:sha256(b"peer").hexdigest()},
                               {unit:dict(node="a"*64)}) as services:
                self.assertEqual(services(), {unit:reply})
                with self.assertRaisesRegex(ValueError, "changed service"):
                    services()
        c.close.assert_called_once()
