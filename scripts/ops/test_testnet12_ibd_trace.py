import unittest

from testnet12_ibd_trace import inspect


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

    def test_cannot_add_retries_or_unreceived_slots(self):
        for text in ("", self.receiver*2, self.receiver.replace("4 headers", "5 headers"),
                     self.receiver.replace("3 unique", "5 unique")):
            with self.assertRaises(ValueError):
                inspect(self.source, text)
