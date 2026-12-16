import unittest

from testnet12_ibd_shutdown import finish, lock_ids


class Shutdown(unittest.TestCase):
    def setUp(self):
        self.stop = dict(pid=42, requested=True, returncode=0, exitSignal=None, forced=False, timedOut=False,
                         groupRemaining=False, killWaitTimedOut=False, dbBefore=[2,3], dbAfter=[2,3],
                         requestMonotonicNs=20, waitStartedMonotonicNs=21, waitCompletedMonotonicNs=55,
                         preStopLogBytes=123)
        self.clock = dict(pid=42, db_identity=[2,3], start=10, last_alive=32, exited=53, disappeared=60, locks_empty=28,
                          marker=24, workers=3)

    def test_kernel_lock_ownership(self):
        rows = ["1: POSIX ADVISORY WRITE 42 08:01:9876 0 EOF", "3: POSIX ADVISORY WRITE 421 08:01:234 0 EOF",
                "4: -> POSIX ADVISORY WRITE 42 08:01:555 0 EOF", "5: POSIX ADVISORY READ 42 08:01:888 0 EOF"]
        self.assertEqual(lock_ids(42, rows), {"08:01:9876"})

    def test_banner_is_not_exit(self):
        report = finish(self.stop, **self.clock)
        self.assertEqual(report["workerSamplesAfterBanner"], 3)
        self.assertEqual(report["parentElapsedNs"], 35)
        self.assertFalse(report["ibdSuccessProven"])
        delayed = finish(self.stop, **(self.clock | dict(marker=60, exited=60, locks_empty=60, workers=0)))
        self.assertEqual(delayed["workerSamplesAfterBanner"], 0)

    def test_reject_incomplete_or_wrong_exit(self):
        for key, value in [("returncode", False), ("returncode", 1), ("pid", 43), ("forced", True),
                           ("timedOut", True), ("groupRemaining", True), ("dbAfter", [2, 4]),
                           ("requestMonotonicNs", 25), ("waitCompletedMonotonicNs", 11)]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                finish(self.stop | {key:value}, **self.clock)
        for k, v in (("db_identity", [2,4]), ("locks_empty", 17), ("marker", 11), ("start", 20), ("exited", 65), ("last_alive", 54)):
            with self.subTest(key=k), self.assertRaises(ValueError):
                finish(self.stop, **(self.clock | {k:v}))
