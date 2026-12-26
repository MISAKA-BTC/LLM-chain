"""No production services, profiles or credentials. File writes stay inside the fixture."""
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_mad2_stopped as fixture
import testnet12_mad2_install as op

UNIT = op.launch.IBM


class Install(TestCase):
    def setUp(self):
        f = fixture.Stopped()
        self.addCleanup(f.doCleanups)
        f.setUp()
        plans = op.plans(f.root, f.expected, **f.opts)
        self.assertEqual(set(plans), set(op.service.PINS))
        self.plan = plans[UNIT]
        self.pin = op.frozen.capture.digest(self.plan)
        root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.start = root / "start-mad2"
        folder = root / (UNIT + ".d")
        folder.mkdir(mode=0o755)
        self.target = folder / op.service.OVERRIDE
        self.preview = root / ("preview-" + self.plan["launcher"])
        self.text = "launcher" + UNIT
        self.preview.write_text(self.text)
        self.preview.chmod(0o600)
        self.enterContext(patch.multiple(op.service, ROOT=root, START=self.start))
        self.enterContext(patch.object(op.service.ordinary, "ROOT", root))
        self.inbox = self.enterContext(patch.object(op.dispatch, "empty_inbox"))
        self.shell = self.enterContext(patch.object(op.subprocess, "run"))
        self.read = self.enterContext(patch.object(op.service, "observe", return_value=dict(pid=0, effectiveSha256="a"*64)))
        self.verify = self.enterContext(patch.object(op.recovery, "verify", return_value=self.plan["pair"]))
        self.stop = dict(bootSha256=self.plan["pair"]["bootSha256"],
                         InactiveEnterTimestampMonotonic=self.plan["pair"]["stoppedSince"])
        self.status = self.enterContext(patch.object(op.cold, "stopped", return_value=self.stop))
        report = op.document(bytes.fromhex(self.plan["tip"]))
        cp = report["before"]["checkpoint"]
        stage = dict(activation_daa=31001, adoption_anchor=dict(block=cp["block"], daa_score=cp["daa"],
                     blue_score=cp["blue"], palw_state=report["nativePostStateRoot"]))
        self.prepare = self.enterContext(patch.object(op.bundle, "prepare", return_value=(self.text, {}, stage)))

    def invoke(self, **opts):
        return op.install(self.plan, self.pin, db_name="stopped-database.abcdefgh",
                          seat_name="stopped-seat.aBCdE123", **opts)

    def test_default_does_not_install(self):
        self.assertFalse(self.invoke()["installed"])
        self.assertFalse(self.target.exists() or self.start.exists())
        self.verify.assert_called_once()
        self.assertIs(self.verify.call_args.kwargs["integrated"], False)
        self.assertNotIn("expected", self.verify.call_args.kwargs)
        self.shell.assert_not_called()

    def test_apply_only_once_and_no_service_start(self):
        result = self.invoke(apply=True)
        self.assertTrue(result["installed"])
        self.assertFalse(result["started"] or result["signingAuthorized"] or result["activationAllowed"])
        self.assertEqual(self.start.read_text(), self.text)
        self.assertEqual(self.start.stat().st_mode & 0o7777, 0o700)
        self.assertEqual(self.target.read_bytes(), op.service.BODY)
        self.assertEqual(self.target.stat().st_mode & 0o7777, 0o644)
        self.read.assert_called_with(UNIT, integrated=True)
        self.inbox.assert_called()
        with self.assertRaises(ValueError):
            self.invoke(apply=True)
        self.shell.assert_called_once_with(["systemctl","daemon-reload"], check=True, timeout=60)

    def test_recheck_installed_pair_without_start(self):
        receipt = self.invoke(apply=True)
        self.shell.reset_mock()
        self.assertEqual(self.invoke(installed=receipt), dict(receipt, rechecked=True))
        self.assertIs(self.verify.call_args.kwargs["integrated"], True)
        self.read.assert_called_with(UNIT, integrated=True)
        for change in (dict(started=True), dict(planSha256="0"*64), dict(effectiveSha256="f"*64)):
            self.assertRaises(ValueError, self.invoke, installed=dict(receipt, **change))
        self.assertRaises(ValueError, self.invoke, installed=receipt, apply=True)
        self.target.chmod(0o666)
        self.assertRaises(ValueError, self.invoke, installed=receipt)
        self.target.chmod(0o644)
        self.start.write_text("changed")
        self.assertRaises(ValueError, self.invoke, installed=receipt)
        self.shell.assert_not_called()

    def test_start_checks_generation_and_install(self):
        import testnet12_mad2_start as worker
        checked = self.invoke(installed=self.invoke(apply=True))
        self.shell.reset_mock()
        self.enterContext(patch.object(op.bundle, "check_release"))
        self.enterContext(patch.object(op.launch, "check_file"))
        self.assertRaises(ValueError, worker.start, self.plan, self.pin, dict(checked, started=True))
        with patch.dict(self.stop, bootSha256="ba"*32):
            self.assertRaises(ValueError, worker.start, self.plan, self.pin, checked)
        self.shell.assert_not_called()
        before = self.read.return_value
        self.read.side_effect = [before, before, dict(before, pid=17, generation="dd"*16, restarts=0)]
        self.assertEqual(worker.start(self.plan, self.pin, checked)["pid"], 17)
        self.shell.assert_called_once_with(["systemctl", "start", UNIT], check=True, timeout=300,
                                           stdin=op.subprocess.DEVNULL)

    def test_changed_stop_during_write_leaves_no_override(self):
        self.status.side_effect = [self.stop, self.stop, dict(self.stop, InactiveEnterTimestampMonotonic="987")]
        with self.assertRaises(ValueError):
            self.invoke(apply=True)
        self.assertTrue(self.start.exists())
        self.assertFalse(self.target.exists())
        self.shell.assert_not_called()

    def test_pair_or_preview_changed(self):
        self.verify.return_value = dict(self.plan["pair"], bytes=99)
        with self.assertRaises(ValueError):
            self.invoke(apply=True)
        self.verify.return_value = self.plan["pair"]
        self.preview.write_text("replacement")
        with self.assertRaises(ValueError):
            self.invoke(apply=True)
        self.assertFalse(self.start.exists() or self.target.exists())

    def test_no_overwrite_or_changed_plan(self):
        self.target.write_bytes(b"previous")
        with self.assertRaises(ValueError):
            self.invoke(apply=True)
        self.assertEqual(self.target.read_bytes(), b"previous")
        self.assertFalse(self.start.exists())
        self.plan["launcher"] = "3"*64
        with self.assertRaisesRegex(ValueError, "different installation plan"):
            self.invoke(apply=True)
        self.shell.assert_not_called()


class Fleet(TestCase):
    def setUp(self):
        import testnet12_mad2_install_fleet as fleet
        self.fleet = fleet
        f = fixture.Stopped()
        self.addCleanup(f.doCleanups)
        f.setUp()
        self.plans = op.plans(f.root, f.expected, **f.opts)
        self.expected = {u: fleet.digest(plan) for u, plan in self.plans.items()}
        self.records = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.sessions = {u: ("ssh", u) for u in self.plans}
        self.locations = {u: ("stopped-database.abcdefgh", "stopped-seat.abcdefgh") for u in self.plans}
        self.operations = f.opts["operations"]
        self.enterContext(patch.object(fleet.transport, "sources", return_value={}))
        self.send = self.enterContext(patch.object(fleet.subprocess, "run", side_effect=self.reply))
        self.fail = None

    def reply(self, argv, *, input, **opts):
        from io import BytesIO
        from types import SimpleNamespace
        import zipfile
        with zipfile.ZipFile(BytesIO(input)) as z:
            data = op.document(z.read("policy.json"))
            self.assertIn(b"testnet12_mad2_install import main", z.read("__main__.py"))
        u = data["plan"]["unit"]
        self.assertEqual(tuple(argv[:-1]), self.sessions[u])
        self.assertEqual(self.plans[u], data["plan"])
        row = dict(unit=u, installed=data["apply"], planSha256=data["expected"],
                   launcherSha256=data["plan"]["launcher"], started=False,
                   effectiveSha256="ab"*32 if data["apply"] else op.service.PINS[u][0], signingAuthorized=False, activationAllowed=False)
        if "installed" in data:
            row = dict(data["installed"], rechecked=True)
        return SimpleNamespace(returncode=int(u == self.fail), stdout=self.fleet.transport.canonical(row))

    def invoke(self, **opts):
        return self.fleet.run(self.sessions, self.operations, self.plans, self.expected, self.locations,
                              self.records, **opts)

    def test_four_requests_and_one_complete_record(self):
        self.assertTrue(all(not v["installed"] for v in self.invoke().values()))
        self.assertTrue((self.records / "complete.json").is_file())
        with self.assertRaises(ValueError):
            self.invoke(apply=True)
        self.assertEqual(self.send.call_count, 4)

    def test_recheck_requires_four_matching_installs(self):
        receipts = self.invoke(apply=True)
        self.records = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.send.reset_mock()
        self.assertRaises(ValueError, self.invoke, installed={})
        with patch.dict(receipts[UNIT], started=True):
            self.assertRaises(ValueError, self.invoke, installed=receipts)
        self.send.assert_not_called()
        rows = self.invoke(installed=receipts)
        self.assertTrue(all(r["rechecked"] and not r["started"] for r in rows.values()))
        self.assertEqual(self.send.call_count, 4)

    def test_start_controller_requires_checks_and_retains_partial(self):
        import testnet12_mad2_start_fleet as start
        from types import SimpleNamespace
        installed = self.invoke(apply=True)
        def attempt(**opts):
            self.records = Path(self.enterContext(TemporaryDirectory())).resolve()
            return start.run(self.sessions, self.operations, self.plans, self.expected, self.locations,
                             self.records, installed=installed, **opts)
        self.assertTrue(all(v["rechecked"] for v in attempt().values()))
        self.fail = UNIT
        self.assertRaises(ValueError, attempt, start=True)
        self.assertFalse((self.records / "intent.json").exists())
        rows = {u: dict(v, rechecked=True) for u, v in installed.items()}
        self.enterContext(patch.object(start.fleet, "run", return_value=rows))
        self.enterContext(patch.object(start.subprocess, "check_output", return_value=b"fixture"))
        def reply(argv, **opts):
            u = argv[1]
            row = dict(unit=u, planSha256=self.expected[u], started=True, pid=3, generation="ee"*16,
                       signingAuthorized=False)
            return SimpleNamespace(returncode=int(u==self.fail), stdout=self.fleet.transport.canonical(row))
        self.send.side_effect = reply
        self.assertRaises(ValueError, attempt, start=True)
        self.assertTrue((self.records / "incomplete.json").exists())
        self.assertEqual(len(list(self.records.glob("*.service.json"))), 3)
        self.fail = None
        self.assertEqual(len(attempt(start=True)), 4)

    def test_partial_retained_and_no_retry(self):
        self.fail = UNIT
        with self.assertRaises(ValueError):
            self.invoke(apply=True)
        self.assertFalse((self.records / "complete.json").exists())
        self.assertTrue((self.records / "intent.json").is_file())
        self.assertEqual(self.send.call_count, 4)
        self.assertEqual(len(list(self.records.glob("*.service.json"))), 3)

    def test_first_failure_with_other_requests_still_queued(self):
        from concurrent.futures import ThreadPoolExecutor
        self.fail = next(iter(self.plans))
        with patch.object(self.fleet, "ThreadPoolExecutor", side_effect=lambda _: ThreadPoolExecutor(1)):
            with self.assertRaisesRegex(ValueError, "unconfirmed installation"):
                self.invoke(apply=True)
        self.assertEqual(self.send.call_count, 4)
        self.assertEqual(op.document((self.records/"incomplete.json").read_bytes()),
                         dict(unconfirmed=[self.fail], retryAllowed=False))
        self.assertFalse((self.records/"complete.json").exists())
        for unit in self.plans:
            self.assertEqual((self.records/(unit + ".json")).exists(), unit != self.fail)

    def test_wrong_operations_or_one_bad_pin_prevents_all_calls(self):
        with patch.dict(self.expected, {UNIT: "a"*64}), self.assertRaises(ValueError):
            self.invoke(apply=True)
        self.operations = "b"*40
        with self.assertRaises(ValueError):
            self.invoke(apply=True)
        self.send.assert_not_called()
