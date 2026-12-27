from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from testnet12_tb1_paired_readback import stopped_before_production, issue_once, digest, document


class RefusedBeforeStart(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.runtime = self.root/'runtime'
        self.runtime.mkdir(mode=0o700)
        self.stop = self.runtime/'stopped.json'
        self.room = self.runtime/'retention-room.json'
        issue_once(self.stop, dict(exits=[], issues=[]))
        self.report = dict(freeBytes=13 << 30, reserveBytes=23 << 30, attemptBytes=9_770_922,
                           signingAuthorized=False, missingBytes=(10 << 30)+9_770_922)
        issue_once(self.room, self.report)
        self.pin = digest(self.room)

    def test_original_readback_refuses_existing_runtime(self):
        with self.assertRaises(ValueError):
            stopped_before_production(self.root)()
        with self.assertRaises(ValueError):
            stopped_before_production(self.root, '0'*64)

    def test_new_activity_or_stop_fails_during_readback(self):
        for name in ('runtime/active.json', 'runtime/node-1.json', 'paid-worker-runtime', 'watch-failure.json',
                     'STOP', 'run/heartbeat-permit.json', 'run/floor-parent.new'):
            with self.subTest(name=name):
                guard = stopped_before_production(self.root, self.pin)
                guard()
                target = self.root/name
                target.parent.mkdir(mode=0o700, exist_ok=True)
                target.touch()
                with self.assertRaises(ValueError):
                    guard()
                target.unlink()

    def test_refuse_prior_launch_and_changed_original(self):
        guard = stopped_before_production(self.root, self.pin)
        self.stop.rename(self.root/'prior')
        issue_once(self.stop, document(self.root/'prior'))
        with self.assertRaises(ValueError):
            guard()
        self.stop.unlink()
        issue_once(self.stop, dict(exits=[0]*8, issues=[]))
        with self.assertRaises(ValueError):
            stopped_before_production(self.root, self.pin)

    def test_no_missing_room_or_changed_signing(self):
        for spec in (dict(missingBytes=0), dict(freeBytes=12 << 30), dict(signingAuthorized=True),
                     dict(attemptBytes=0), dict(missingBytes=True), dict(extra=0)):
            with self.subTest(spec=spec):
                self.room.unlink()
                issue_once(self.room, dict(self.report, **spec))
                with self.assertRaises(ValueError):
                    stopped_before_production(self.root, digest(self.room))
