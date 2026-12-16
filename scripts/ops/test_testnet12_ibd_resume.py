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

    def capacity_failure(self, *, progress=0, source_change=None, receiver_change=None, send=3093,
                         source_stopped=False, receiver_stopped=False):
        # RC1 send 3093 on the isolated host. The processes have different
        # monotonic clock origins and their endpoints have different ports.
        source = [
            "P2P Connected to incoming peer 127.0.0.1:44030 (inbound: 1)",
            "transport mono_us=553539725 event=start send=3093 connection=11 "
            "message=kaspa_p2p_lib::pb::KaspadMessage preallocated=false",
            "transport mono_us=553539837 event=estimate send=3093 encoded=122 retained=812 codec=196974",
            "transport mono_us=553540939 event=assign send=3093 scope=process phase=retained lease=3094 bytes=812",
            "transport mono_us=553540953 event=assign send=3093 scope=connection phase=retained lease=3095 bytes=812",
            "transport mono_us=553541394 event=budget_refused bank=1 kind=external bytes=196974 request_pending=true "
            "pending_bytes=0 local_available=1316429824 class=Transport seq=3102",
            "transport mono_us=553541413 event=refused send=3093 scope=process phase=codec requested=196974 "
            "available=0 external=true",
            "HandleBlockBodyRequests flow error: local transport byte capacity unavailable: "
            "code: 'Some resource has been exhausted', message: \"Transport byte budget refused 196974 bytes "
            "(0 available): host unmaterialized bytes refused 196974: 1383635884 pending in other processes\", "
            "disconnecting from peer 127.0.0.1:44030.",
        ]
        receiver = [f"P2P Connected to outgoing peer {self.peer} (outbound: 1)"] + self.resumed + [self.request(19, "b")]
        if progress:
            receiver.append(f"IBD: Processed {progress} block bodies (20%)")
        receiver.extend([f"IBD waiting for compact body {'d'*128} from {self.peer}: peer connection is closed", self.close])

        def log(rows, times, change, stopped):
            lines = [f"2026-12-16 19:47:03.{ms:03}+01:00 [INFO ] {row}\n" for ms, row in zip(times, rows)]
            if change:
                lines = [line.replace(*change) for line in lines]
            raw = [line.encode() for line in lines]
            boundary = sum(map(len, raw[:-1] if stopped else raw))
            return raw + [f"2026-12-16 19:47:07.515+01:00 [INFO ] {self.stop}\n".encode()], boundary

        src, src_stop = log(source, [0, 0, 0, 0, 0, 1, 1, 7], source_change, source_stopped)
        recv, recv_stop = log(receiver, [0]*(len(receiver)-2) + [66, 66], receiver_change, receiver_stopped)
        return body_attempt(iter(recv), peer=self.peer, pin=self.pin, pre_stop_bytes=recv_stop,
                            previous=self.old, source_lines=iter(src), source_pre_stop_bytes=src_stop, refused_send=send)

    def test_shared_refusal_is_not_success_or_timeout_and_preserves_both_logs(self):
        initial = self.old
        self.old = self.capacity_failure()
        self.assertEqual(self.old["scope"], "capacity-interrupted")
        self.assertFalse(self.old["ibdSuccess"])
        self.assertFalse(self.old["disconnectAfterStop"])
        self.assertEqual(self.old["previousLogSha256"], initial["logSha256"])
        self.assertEqual(self.old["requests"][0]["finalCount"], 0)
        refusal = self.old["sourceRefusal"]
        self.assertEqual((refusal["encodedBytes"], refusal["codecRequested"], refusal["externalOtherPending"]),
                         (122, 196974, 1383635884))
        self.assertEqual(refusal["waitingHash"], "d"*128)
        retry = self.read(self.complete, retry=True)
        self.assertTrue(retry["ibdSuccess"])
        self.assertTrue(retry["sameRangeAsPrevious"])
        self.assertFalse(retry["fewerMissingThanPrevious"])
        self.assertEqual(retry["previousLogSha256"], self.old["logSha256"])
        self.assertEqual(retry["previousSourceLogSha256"], refusal["logSha256"])
        self.assertEqual(retry["initialLogSha256"], initial["logSha256"])
        self.assertEqual(initial["scope"], "interrupted")
        self.assertTrue(initial["disconnectAfterStop"])

    def test_second_resume_uses_immediate_predecessor_even_without_progress_output(self):
        initial = self.old
        for progress, count, low, allowed in ((0, 20, "d", False), (0, 19, "d", False), (0, 18, "d", True),
                                               (3, 19, "b", False), (3, 17, "d", False), (3, 16, "d", True)):
            with self.subTest(progress=progress, count=count, low=low):
                self.old = initial
                self.old = self.capacity_failure(progress=progress)
                lines = self.resumed + [self.request(count, low), f"IBD: Processed {count} block bodies (100%)", self.done]
                if allowed:
                    result = self.read(lines, retry=True)
                    self.assertTrue(result["fewerMissingThanPrevious"])
                    self.assertFalse(result["sameRangeAsPrevious"])
                else:
                    with self.assertRaises(ValueError):
                        self.read(lines, retry=True)

    def test_shared_refusal_requires_same_send_terminal_error_and_ordered_pre_stop_disconnect(self):
        with self.assertRaisesRegex(ValueError, "unexpected source failure"):
            self.capacity_failure(source_change=("event=start", "event=start note=transport capacity unavailable"))
        for change in (("external=true", "external=false"), ("scope=process phase=codec", "scope=connection phase=codec"),
                       ("kind=external", "kind=local"), ("lease=3095", "lease=3094"), ("encoded=122", "encoded=123"),
                       ("requested=196974", "requested=196975"), ("event=estimate send=3093", "event=estimate send=3092"),
                       ("553541413", "553541390"), ("HandleBlockBodyRequests", "OtherFlow"),
                       ("disconnecting from peer 127.0.0.1:44030", "disconnecting from peer 127.0.0.1:44031"),
                       ("03.007", "03.000"), ("1383635884 pending", "0 pending")):
            with self.subTest(source=change), self.assertRaises(ValueError):
                self.capacity_failure(source_change=change)
        for change in (("03.066", "03.000"), ("outbound: 1", "outbound: 2"),
                       (self.close, self.done), (self.close, "no result"),
                       ("IBD waiting for compact body", "other close"), ("from "+self.peer+":", "from other:"),
                       ("syncing ahead from current pruning point", "Committed staging consensus")):
            with self.subTest(receiver=change), self.assertRaises(ValueError):
                self.capacity_failure(receiver_change=change)
        for options in (dict(send=3094), dict(source_stopped=True), dict(receiver_stopped=True)):
            with self.subTest(options=options), self.assertRaises(ValueError):
                self.capacity_failure(**options)

    def test_success_rejects_terminal_transport_error_but_not_recovered_admission_trace(self):
        with self.assertRaises(ValueError):
            self.read(self.complete[:-1] + ["local transport byte capacity unavailable: error", self.done], retry=True)
        trace = "transport mono_us=20 event=refused send=5 scope=process phase=codec requested=123 available=0 external=true"
        self.assertTrue(self.read(self.complete[:-1] + [trace, self.done], retry=True)["ibdSuccess"])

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
