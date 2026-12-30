"""Synthetic process supervision only. No signer, worker or live ledger."""
from hashlib import sha256
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import tb1_paid_watch as watch
import tb1_session as session


class TestWatch(unittest.TestCase):
    def setUp(self):
        profile = patch("t12_paid_final.ordinary_profile")
        profile.start()
        self.addCleanup(profile.stop)
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.path = self.root / "launch.json"
        self.ledger = self.root / "ledger.json"
        self.miner, self.panel = self.root / "miner", self.root / "panel"
        self.miner.mkdir()
        self.panel.mkdir()
        self.reader = self.root / "reader"
        self.reader.write_bytes(b"reader")
        self.spec = dict(producerDirectory=str(self.miner), panelDirectory=str(self.panel),
                         registration="a"*128, reservation="b"*128, slot=0,
                         sessionSeconds=7200, preparationSeconds=3000,
                         reader=dict(path=str(self.reader), sha256=sha256(b"reader").hexdigest()))
        self.plan = dict(genesis="c"*128, sourceCommit="2"*40, session="s1", nodeBinary=dict(sha256="3"*64),
                         firstPaidFinal=self.spec, clock=dict(mode="wall"))
        self.data = session.create("s1", "2"*40, "3"*64)
        self.data["profile"] = self.plan["sourceCommit"]+" synthetic"
        for row in self.data["cases"] + self.data["tb1"]:
            row["plan"] = "test"

    def bind(self):
        self.path.write_text(json.dumps(self.plan))
        self.data["launchSha256"] = sha256(self.path.read_bytes()).hexdigest()
        self.ledger.write_text(json.dumps(self.data))
        return watch.FirstFinal(self.path, self.ledger, self.plan, 100)

    def test_isolated_scope_and_award_caps(self):
        from t12_paid_replay import CANDIDATE
        observer = self.bind()
        pin = dict(network="devnet-1", genesis=self.plan["genesis"], chainClockMode="wall",
                   modelJobCounts={json.loads(CANDIDATE.read_bytes())["classId"]: 2},
                   awardSource=dict(sessionMaxRequests=3, maxRequests=[1,2]))
        observer.check_scope(pin, 8)
        for field, value in (("chainClockMode", "accelerated"), ("network", "testnet-12"),
                             ("awardSource", dict(sessionMaxRequests=4, maxRequests=[1,3]))):
            with self.assertRaises(ValueError):
                observer.check_scope(dict(pin, **{field:value}), 8)
        with self.assertRaises(ValueError):
            observer.check_scope(pin, 4)

    @patch("tb1_paid_watch.time.monotonic", return_value=500)
    @patch("tb1_paid_watch.subprocess.Popen")
    def test_deadline_starts_before_preflight_and_success_needs_report(self, launch, clock):
        observer = self.bind()
        child = observer.start()
        argv = launch.call_args.args[0]
        self.assertEqual(argv[-2:], ["--discover-seconds", "6800"])
        self.assertNotIn("--claim", argv)
        child.poll.return_value = 0
        with self.assertRaisesRegex(ValueError, "observation failed"):
            observer.tick()
        observer.output.mkdir()
        child.poll.return_value = 1
        with self.assertRaisesRegex(ValueError, "observation failed"):
            observer.tick()
        child.poll.return_value = 0
        final = dict(genesis=self.plan["genesis"], claim="d"*128, reservation=self.spec["reservation"],
                     winner=dict(registration=self.spec["registration"]), slot=0)
        report = dict(scope="isolated paid Final only", final=final,
                      workerReplay=dict(claim="e"*128, matchingRoots=4),
                      fleet=dict(checkpoint=dict(genesis=self.plan["genesis"]), nodes=[dict(peer=n) for n in range(4)]))
        result = observer.output/"report.json"
        result.write_text(json.dumps(report))
        with self.assertRaisesRegex(ValueError, "differs"):
            observer.tick()
        report["workerReplay"]["claim"] = final["claim"]
        result.write_text(json.dumps(report))
        observer.tick()
        clock.return_value = 7300
        with self.assertRaisesRegex(ValueError, "expired"):
            observer.tick()
        launch.assert_called_once()

    @patch("tb1_paid_watch.time.monotonic", return_value=500)
    @patch("tb1_paid_watch.subprocess.Popen")
    def test_fail_before_worker_launch(self, launch, clock):
        observer = self.bind()
        self.path.write_text("{}")
        with self.assertRaisesRegex(ValueError, "changed paid launch"):
            observer.start()
        observer = self.bind()
        self.reader.write_bytes(b"other")
        with self.assertRaisesRegex(ValueError, "digest"):
            observer.start()
        self.reader.write_bytes(b"reader")
        clock.return_value = 3100
        with self.assertRaisesRegex(ValueError, "preparation expired"):
            observer.start()
        (self.panel/"panel-old.jsonl").touch()
        with self.assertRaisesRegex(ValueError, "previous worker"):
            observer.start()
        self.spec["sessionSeconds"] = 7201
        with self.assertRaisesRegex(ValueError, "session limits"):
            self.bind()
        launch.assert_not_called()
