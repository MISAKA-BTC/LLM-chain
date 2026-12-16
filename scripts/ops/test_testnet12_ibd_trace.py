import unittest

from testnet12_ibd_trace import inspect, mixed_checkpoint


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

    def test_single_transfer_only(self):
        result = inspect(self.source, self.receiver)
        self.assertEqual(result, dict(scope="single-transfer-only", pages=2, headerSlots=4, uniqueHeaders=3,
                                      encodedBytes=64, maximumFrameBytes=32, maximumPerPageProcessReservationBytes=95,
                                      releasedLeases=8))

    def test_reject_partial_duplicate_and_changed_frames(self):
        for src in (self.source + "\n" + self.source, self.source.rsplit("\n", 1)[0],
                    self.source.replace("connection=11", "connection=2", 1),
                    self.source.replace("encoded=32", "encoded=335544321", 1),
                    self.source.replace("retained=45", "retained=46", 1),
                    self.source.replace("paged=true", "paged=false", 1),
                    self.source.replace("success=true", "success=false", 1)):
            with self.assertRaises(ValueError):
                inspect(src, self.receiver)

    def test_release_before_encoding_finishes_is_not_success(self):
        lines = self.source.splitlines()
        lines[7], lines[8] = lines[8], lines[7]
        with self.assertRaises(ValueError):
            inspect("\n".join(lines), self.receiver)

    def test_cannot_add_retries_or_unreceived_slots(self):
        for text in ("", self.receiver*2, self.receiver.replace("4 headers", "5 headers"),
                     self.receiver.replace("3 unique", "5 unique")):
            with self.assertRaises(ValueError):
                inspect(self.source, text)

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
        frame = "\n".join(self.source.splitlines()[:12]).replace(
            "paged=true", "paged=false header_format=compressed response_field_bytes=0 response_varint_bytes=0"
        ).replace("without_palw=1", "without_palw=49374")
        measured = mixed_checkpoint(source + frame, receiver, rc1_sender=True)
        self.assertEqual(measured["transfer"]["releasedLeases"], 4)
        with self.assertRaises(ValueError):
            mixed_checkpoint(source, receiver, rc1_sender=True)
        for src in (source + frame, source*2, source.replace("108", "109"), source.replace("127.", "128.")):
            with self.assertRaises(ValueError):
                mixed_checkpoint(src, receiver, rc1_sender=False)
        for rx in (receiver*2, receiver.replace("42911", "42912"), receiver.replace("49150", "49151"),
                   receiver.replace("(1%)", "(100%)"), receiver.replace("started", "stopped"),
                   receiver + "IBD with peer 127.0.0.1:42911 completed with error\n",
                   receiver + "IBD: Processed 12 block bodies (1%)\n", receiver + "panicked at"):
            with self.assertRaises(ValueError):
                mixed_checkpoint(source, rx, rc1_sender=False)
