import unittest

from testnet12_ibd_trace import inspect, inspect_loopback, inspect_received, mixed_checkpoint


class IbdTrace(unittest.TestCase):
    def setUp(self):
        self.receiver = ("Starting IBD with headers proof with peer localhost\n"
                         "Received headers proof with overall 4 headers (3 unique)\n")
        rows = []
        for send in (1, 2):
            rows.extend([f"event=start send={send} connection=11",
                         f"event=estimate send={send} encoded=32 retained=45 codec=50",
                         f"event=pruning_proof send={send} paged=true with_palw=1 without_palw=1"])
            releases = []
            for scope, bank in (("process", 1), ("connection", 11)):
                for phase, charge in (("retained", 45), ("codec", 50)):
                    lease = len(rows)
                    rows.append(f"event=assign send={send} scope={scope} phase={phase} lease={lease} bytes={charge}")
                    releases.append(f"event=release bank={bank} lease={lease} class=Transport bytes={charge}")
            rows.append(f"event=encode_result send={send} success=true")
            rows.extend(releases)
        self.source = "\n".join(f"transport mono_us={i} {row}" for i, row in enumerate(rows))
        self.shape = ("header_format=compressed response_field_bytes=3 response_varint_bytes=1 "
                      "level_count=1 sent_per_level=[2]")
        self.paged = self.source.replace("without_palw=1", "without_palw=1 " + self.shape)
        self.traced = self.paged.replace("paged=true", "paged=true stream=71 offset=0", 1).replace(
            "send=2 paged=true", "send=2 paged=true stream=71 offset=2")
        self.decoded = (
            "transport mono_us=1 event=proof_page_decoded stream=71 offset=0 end=2 page=1 proof_bytes=26 "
            "unique=2 complete=false compressed=true levels=[]\n"
            "transport mono_us=2 event=proof_page_decoded stream=71 offset=2 end=4 page=2 proof_bytes=26 "
            "unique=3 complete=true compressed=true levels=[4]\n")
        self.rx = self.receiver.replace("Received", self.decoded + "Received")

    def test_decoded_pages_require_a_complete_single_stream(self):
        receipt = inspect_received(self.rx)
        self.assertEqual((receipt["pages"], receipt["totalProofBytes"], receipt["uniqueHeaders"]), (2, 52, 3))
        self.assertEqual(receipt["legacyOrdinaryMaxBytes"], 27)
        self.assertFalse(receipt["fullSyncVerified"])
        for old, new in (("stream=71", "stream=72"), ("offset=0", "offset=2"), ("page=2", "page=1"),
                         ("end=2", "end=1"), ("end=4", "end=5"), ("unique=2", "unique=0"),
                         ("unique=3", "unique=2"), ("compressed=true", "compressed=false"),
                         ("proof_bytes=26", "proof_bytes=8388609"), ("levels=[4]", "levels=[1, 2]"),
                         ("levels=[]", "levels=[4]"), ("complete=false", "complete=true"),
                         ("complete=true", "complete=false"), ("stream=71", "stream=0")):
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                inspect_received(self.rx.replace(old, new, 1))
        for rx in (self.receiver, self.rx + self.decoded, self.decoded + self.receiver,
                   self.rx.replace(self.decoded.splitlines()[0], "")):
            with self.assertRaises(ValueError):
                inspect_received(rx)

    def test_sent_and_decoded_pages_must_agree(self):
        self.assertTrue(inspect(self.traced, self.rx)["decodedPagesMatched"])
        for src, rx in ((self.paged, self.rx), (self.traced, self.receiver),
                        (self.traced.replace("stream=71", "stream=72"), self.rx),
                        (self.traced.replace("offset=2", "offset=1"), self.rx),
                        (self.traced, self.rx.replace("proof_bytes=26", "proof_bytes=25")),
                        (self.traced, self.rx.replace("levels=[4]", "levels=[4, 0]"))):
            with self.assertRaises(ValueError):
                inspect(src, rx)

    def test_loopback_disallows_node_or_incomplete_test_records(self):
        for bad in (self.rx, self.traced, self.rx + self.traced, "running 1 test\n" + self.decoded):
            with self.assertRaisesRegex(ValueError, "wrong loopback result"):
                inspect_loopback(bad)

    def test_single_transfer_only(self):
        result = inspect(self.paged, self.receiver)
        self.assertEqual(result, dict(scope="single-transfer-only", pages=2, headerSlots=4, uniqueHeaders=3,
                                      encodedBytes=64, maximumFrameBytes=32, maximumPerPageProcessReservationBytes=95,
                                      releasedLeases=8, maximumProofBytes=26, totalProofBytes=52,
                                      legacyOrdinaryMinBytes=27, legacyOrdinaryMaxBytes=27,
                                      legacyOrdinarySize="within-limit"))

    def test_paged_inner_budget_and_level_spans(self):
        # Field 49 costs two tag bytes, four length bytes here. Response id costs three.
        limit = 8 << 20
        at_limit = self.paged.replace("encoded=32", f"encoded={limit + 9}", 1)
        self.assertEqual(inspect(at_limit, self.receiver)["maximumProofBytes"], limit)
        split = "level_count=2 sent_per_level=[1, 1]"
        for bad in (self.source, self.paged.replace("encoded=32", f"encoded={limit + 10}", 1),
                    self.paged.replace("encoded=32", "encoded=18", 1),
                    self.paged.replace("varint_bytes=1", "varint_bytes=2", 1),
                    self.paged.replace("field_bytes=3 response_varint_bytes=1", "field_bytes=4 response_varint_bytes=2", 1),
                    self.paged.replace("header_format=compressed", "header_format=legacy", 1),
                    self.paged.replace("level_count=1 sent_per_level=[2]", split),
                    self.paged.replace("sent_per_level=[2]", "sent_per_level=[3]", 1),
                    self.paged.replace("level_count=1", "level_count=2", 1),
                    self.paged.replace("with_palw=1 without_palw=1", "with_palw=-1 without_palw=3", 1)):
            with self.subTest(bad=bad[:300]), self.assertRaises(ValueError):
                inspect(bad, self.receiver)

    def test_ordinary_frame_is_not_the_sum_of_page_frames(self):
        def frames(n, last_size=None):
            rows = []
            for i in range(n):
                for line in self.paged.splitlines()[:12]:
                    line = line.replace("send=1 ", f"send={i+1} ").replace("encoded=32", "encoded=8388617")
                    for old in (3,4,5,6):
                        line = line.replace(f"lease={old} ", f"lease={old+10*i} ")
                    if i == n - 1 and last_size is not None:
                        line = line.replace("encoded=8388617", f"encoded={last_size}")
                    rows.append(line)
            rx = self.receiver.replace("4 headers (3 unique)", f"{2*n} headers (2 unique)")
            return inspect("\n".join(rows), rx)

        self.assertEqual(frames(40)["legacyOrdinarySize"], "within-limit")
        self.assertEqual(frames(41)["legacyOrdinarySize"], "over-limit")
        # At the boundary the missing byte lengths per level prevent a precise verdict.
        uncertain = frames(41, 771)
        self.assertEqual(uncertain["legacyOrdinarySize"], "indeterminate")
        self.assertLessEqual(uncertain["legacyOrdinaryMinBytes"], 320 << 20)
        self.assertGreater(uncertain["legacyOrdinaryMaxBytes"], 320 << 20)
        self.assertEqual(frames(256)["totalProofBytes"], 2 << 30)
        with self.assertRaisesRegex(ValueError, "budget"):
            frames(257)

    def test_level_spans_may_include_empty_levels(self):
        shape = "level_count=1 sent_per_level=[2]"
        pages = self.paged.replace(shape, "level_count=3 sent_per_level=[2, 0, 0]", 1)
        pages = pages.replace(shape, "level_count=3 sent_per_level=[0, 0, 2]")
        self.assertEqual(inspect(pages, self.receiver)["legacyOrdinaryMaxBytes"], 27)

    def test_reject_partial_duplicate_and_changed_frames(self):
        for src in (self.paged + "\n" + self.paged, self.paged.rsplit("\n", 1)[0],
                    self.paged.replace("connection=11", "connection=2", 1),
                    self.paged.replace("encoded=32", "encoded=335544321", 1),
                    self.paged.replace("retained=45", "retained=46", 1),
                    self.paged.replace("paged=true", "paged=false", 1),
                    self.paged.replace("success=true", "success=false", 1)):
            with self.assertRaises(ValueError):
                inspect(src, self.receiver)

    def test_release_before_encoding_finishes_is_not_success(self):
        lines = self.paged.splitlines()
        lines[7], lines[8] = lines[8], lines[7]
        with self.assertRaises(ValueError):
            inspect("\n".join(lines), self.receiver)

    def test_cannot_add_retries_or_unreceived_slots(self):
        for text in ("", self.receiver*2, self.receiver.replace("4 headers", "5 headers"),
                     self.receiver.replace("3 unique", "5 unique")):
            with self.assertRaises(ValueError):
                inspect(self.paged, text)

    def test_legacy_ordinary_ibd_cannot_satisfy_paged_or_challenger_checks(self):
        src = "\n".join(self.source.splitlines()[:12]).replace(
            "paged=true", "paged=false header_format=compressed response_field_bytes=0 response_varint_bytes=0")
        rx = self.receiver.replace("4 headers (3 unique)", "2 headers (2 unique)")
        result = inspect(src, rx, legacy_ibd=True)
        self.assertEqual(result, dict(scope="legacy-ibd-response-only", frames=1, headerSlots=2,
                                      uniqueHeaders=2, encodedBytes=32, processReservationBytes=95, releasedLeases=4))
        with self.assertRaises(ValueError):
            inspect(src, rx)
        for wrong in (src.replace("paged=false", "paged=true"), src.replace("field_bytes=0", "field_bytes=3"),
                      src.replace("varint_bytes=0", "varint_bytes=1"), src.replace("compressed", "legacy"),
                      src.replace("encoded=32", "encoded=335544321"), src.replace("success=true", "success=false"),
                      src.rsplit("\n", 1)[0]):
            with self.assertRaises(ValueError):
                inspect(wrong, rx, legacy_ibd=True)
        both = self.source.replace("paged=true", "paged=false header_format=compressed response_field_bytes=0 response_varint_bytes=0")
        with self.assertRaises(ValueError):
            inspect(both, self.receiver, legacy_ibd=True)

    def test_mixed_checkpoint_requires_same_single_ordinary_peer(self):
        source = ("Registering p2p flows for peer 127.0.0.1:39996 for protocol version 108\n"
                  "P2P Connected to incoming peer 127.0.0.1:39996 (inbound: 1)\n")
        receiver = ("Registering p2p flows for peer 127.0.0.1:42911 for protocol version 108\n"
                    "P2P Connected to outgoing peer 127.0.0.1:42911 (outbound: 1)\n"
                    "IBD started with peer 127.0.0.1:42911\n"
                    "Starting IBD with headers proof with peer 127.0.0.1:42911\n"
                    "Received headers proof with overall 49375 headers (49150 unique)\n"
                    "IBD: Processed 1015 block headers (1%)\n")
        observed = mixed_checkpoint(source, receiver, rc1_sender=False)
        self.assertEqual(observed["headers"], 1015)
        self.assertIsNone(observed["transfer"]["encodedBytes"])
        with self.assertRaises(ValueError):
            mixed_checkpoint(source, receiver.replace("Received", self.decoded + "Received"), rc1_sender=False)
        frame = "\n".join(self.source.splitlines()[:12]).replace(
            "paged=true", "paged=false header_format=compressed response_field_bytes=0 response_varint_bytes=0"
        ).replace("without_palw=1", "without_palw=49374")
        measured = mixed_checkpoint(source + frame, receiver, rc1_sender=True)
        self.assertEqual(measured["transfer"]["releasedLeases"], 4)
        with self.assertRaises(ValueError):
            mixed_checkpoint(source, receiver, rc1_sender=True)
        for message in ("transport capacity unavailable", "local transport byte capacity unavailable: refused"):
            failure = f"flow error: {message}\n"
            for sender, target in ((source + failure, receiver), (source, receiver + failure)):
                with self.subTest(message=message, sender=sender != source), self.assertRaisesRegex(ValueError, "peer error"):
                    mixed_checkpoint(sender, target, rc1_sender=False)
        retry = "transport mono_us=20 event=refused send=5 scope=process phase=codec requested=123 available=0 external=true\n"
        self.assertEqual(mixed_checkpoint(source + retry, receiver, rc1_sender=False), observed)
        for src in (source + frame, source*2, source.replace("108", "109"), source.replace("127.", "128.")):
            with self.assertRaises(ValueError):
                mixed_checkpoint(src, receiver, rc1_sender=False)
        for rx in (receiver*2, receiver.replace("42911", "42912"), receiver.replace("49150", "49151"),
                   receiver.replace("(1%)", "(100%)"), receiver.replace("started", "stopped"),
                   receiver + "IBD with peer 127.0.0.1:42911 completed with error\n",
                   receiver + "IBD: Processed 12 block bodies (1%)\n", receiver + "panicked at"):
            with self.assertRaises(ValueError):
                mixed_checkpoint(source, rx, rc1_sender=False)
