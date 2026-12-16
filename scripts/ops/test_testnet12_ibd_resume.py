import unittest

from testnet12_ibd_resume import body_attempt, stable_epoch, timeout_only


class ResumeTest(unittest.TestCase):
    peer = "127.0.0.1:42911"
    pin = dict(block="c"*128, daa=50, genesis="gen", params="params", schedule="schedule")
    start = "IBD started with peer " + peer
    done = "IBD with peer " + peer + " completed successfully"
    close = "IBD with peer " + peer + " completed with error: peer connection is closed"
    stop = "Kaspad main is returning; process exit pending"
    first = [start, "Starting IBD with headers proof with peer " + peer, "Committed staging consensus."]
    resumed = [start, "syncing ahead from current pruning point"]

    def request(self, total, low="a"):
        return (f"IBD: {total} missing block bodies to sync from peer {self.peer} (header sync complete; "
                f"first {low*128} DAA 12, last {self.pin['block']} DAA 50)")

    def read(self, lines, *, retry=False, shutdown=None):
        raw = [("[INFO ] " + x + "\n").encode() for x in lines]
        return body_attempt(raw + [(x+"\n").encode() for x in (shutdown or [self.stop])],
                            peer=self.peer, pin=self.pin, pre_stop_bytes=sum(map(len, raw)),
                            previous=self.old if retry else None)

    def setUp(self):
        self.partial = self.first + [self.request(100), "IBD: Processed 80 block bodies (50%)"]
        self.old = self.read(self.partial, shutdown=[self.close, self.stop])
        self.complete = self.resumed + [self.request(19, "b"), "IBD: Processed 19 block bodies (100%)", self.done]

    def test_interrupted_then_smaller_request(self):
        self.assertTrue(self.old["disconnectAfterStop"])
        self.assertFalse(self.old["ibdSuccess"])
        self.assertTrue(self.read(self.complete, retry=True)["ibdSuccess"])

    def test_local_virtual_resolution_exit_is_an_interruption_only_after_stop(self):
        end = ("IBD with peer " + self.peer + " completed with error: "
               "local consensus is exiting; virtual resolution was not completed")
        shutdown = self.read(self.partial, shutdown=[end, self.stop])
        self.assertTrue(shutdown["localConsensusExitAfterStop"])
        self.assertFalse(shutdown["disconnectAfterStop"])
        self.assertFalse(shutdown["ibdSuccess"])
        self.assertEqual(shutdown["scope"], "interrupted")
        for extra in ([end, end], [end, self.close], [self.close, end],
                      [end + " extra"], [end.replace("local consensus is exiting", "local native capacity unavailable")]):
            with self.subTest(lines=extra), self.assertRaises(ValueError):
                self.read(self.partial, shutdown=extra + [self.stop])
        with self.assertRaises(ValueError):
            self.read(self.partial + [end])
        with self.assertRaises(ValueError):
            self.read(self.complete[:-1], retry=True, shutdown=[end, self.stop])

    def test_silent_ranges_do_not_prove_body_reuse(self):
        with self.assertRaises(ValueError):
            self.read(self.resumed + [self.done], retry=True)
        with self.assertRaises(ValueError):
            self.read(self.complete[:-1], retry=True, shutdown=[self.done, self.stop])

    def test_completion_during_shutdown_is_not_partial(self):
        with self.assertRaises(ValueError):
            self.read(self.partial, shutdown=["IBD: Processed 100 block bodies (100%)", self.stop])
        self.old = self.read(self.partial, shutdown=["IBD: Processed 85 block bodies (71%)", self.stop])
        self.assertEqual(self.old["requests"][0]["processed"], 80)
        self.assertEqual(self.old["requests"][0]["finalCount"], 85)
        with self.assertRaises(ValueError):
            self.read(self.complete, retry=True)

    def test_interruption_must_follow_commit_and_precede_termination(self):
        for lines in (self.first, self.partial[1:], self.partial + [self.close], self.partial + [self.done],
                      self.partial + [self.start], self.partial + ["IBD: Processed 100 block bodies (100%)"]):
            with self.subTest(lines=lines), self.assertRaises(ValueError):
                self.read(lines)

    def test_resume_is_not_a_new_import(self):
        for entry in (self.first[1], self.first[2], self.start, self.close, "panicked at x",
                      "transport capacity unavailable", self.done, self.done.replace(self.peer, "other")):
            with self.subTest(entry=entry), self.assertRaises(ValueError):
                self.read(self.resumed + [entry, self.done], retry=True)

    def test_replayed_and_incomplete_ranges(self):
        for total, low, end in ((100, "b", 100), (21, "b", 21), (19, "a", 19), (19, "b", 18)):
            with self.subTest(total=total), self.assertRaises(ValueError):
                self.read(self.resumed + [self.request(total, low), f"IBD: Processed {end} block bodies (100%)",
                                          self.done], retry=True)

    def test_different_end_point_or_peer(self):
        for before, after in (("c"*128, "d"*128), ("DAA 50", "DAA 51"), (self.peer, "other")):
            with self.assertRaises(ValueError):
                self.read([x.replace(before, after) for x in self.complete], retry=True)

    def test_only_receiver_timeout_allows_retry(self):
        call = "wait([src,fresh],42922,cp['block'],21600)"
        log = f"Traceback (most recent call last):\n    {call}\nTimeoutError: sink\n"
        timeout_only(log, 1, call)
        for raw, code in ((log, 0), (log, True), (log+log, 1), (log.replace("42922", "42912"), 1),
                          (log.replace("sink", "peer"), 1), (log+"failed\n", 1)):
            with self.assertRaises(ValueError):
                timeout_only(raw, code, call)

    def test_receiver_epoch_keeps_import_and_profile(self):
        status = dict(importSessionAvailable=True, pruningImportStable=True, importSessionEpoch=2,
                      importSessionPhase="idle", importSessionPoint="", genesisHash="gen",
                      consensusParamsId="params", consensusScheduleId="schedule")
        self.assertEqual(stable_epoch(status, self.pin), 2)
        for change in (dict(importSessionEpoch=1), dict(importSessionEpoch=True), dict(importSessionPhase="active"),
                       dict(pruningImportStable=False), dict(importSessionPoint="x"), dict(genesisHash="different")):
            with self.assertRaises(ValueError):
                stable_epoch({**status, **change}, self.pin, 2)
