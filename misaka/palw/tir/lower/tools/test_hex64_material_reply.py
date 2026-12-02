import io
import json
import struct
import unittest

from check_decoder_work import digest, tree, work_ticket
from export_hex64_material_reply import export


class RetainedOriginalReply(unittest.TestCase):
    def setUp(self):
        self.claim = "01" * 64
        self.actor = "02" * 64
        spec, attempt = bytes(64), bytes(32)
        self.header = dict(version=1, descriptor=spec.hex(), attempt=attempt.hex(), inputTokens=[5, 7], eos=None, decodeLimit=1)
        self.rows = [dict(position=i, tiles=3, root=bytes([i]*64).hex(), readoutFirstTile=None if i == 0 else 1)
                     for i in range(2)]
        roots = [(2, bytes([7])*64), (1, bytes([8])*64), (1, bytes([9])*64)]
        self.records = [struct.pack("<BIQ", 1, 0, 3) + bytes(64) + b"\x00",
                        struct.pack("<BIQ", 1, 1, 3) + bytes([1])*64 + struct.pack("<BQ", 1, 1),
                        struct.pack("<BBIIII", 2, 0, 2, 1, 1, 17) + b"".join(root for _, root in roots)]
        roots.append(tree(4, self.records, spec, attempt))
        self.result = dict(claim=self.claim, answer=[17], body=dict(counts=[n for n, _ in roots],
                           roots=[r.hex() for _, r in roots], ticket=list(work_ticket(spec, attempt, roots))))

    def reply(self, index, status=None):
        stream = io.BytesIO(b"".join((json.dumps(row) + "\n").encode() for row in [self.header, *self.rows, self.result]))
        return export(stream, self.claim, self.actor, index, status)

    def test_each_position_and_canonical_path(self):
        leaves = [digest("MISAKA/PALW/TIR/hex64-work/leaf/v1", struct.pack("<BQ", 4, i) + record)
                  for i, record in enumerate(self.records)]
        pair = digest("misaka-palw/artifact/node/v1", leaves[0] + leaves[1])
        for i, path in enumerate([leaves[1] + leaves[2], leaves[0] + leaves[2], pair]):
            record = self.records[i]
            self.assertEqual(self.reply(i), b"TB1MREP1" + bytes.fromhex(self.actor) + struct.pack(">H", len(record)) + record + path)

    def test_selected_request_binds_trace_and_exclusive_deadline(self):
        status = dict(claim=self.claim, actor=self.actor, traceIndex=2, descriptor=self.header["descriptor"], attempt=self.header["attempt"],
                      traceRoot=self.result["body"]["roots"][3], traceCount=3, reviewDaa=9, requestDeadline=10)
        self.assertEqual(self.reply(2, status), self.reply(2))
        for change in (dict(traceRoot=self.actor), dict(traceCount=2), dict(reviewDaa=10)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.reply(2, dict(status, **change))

    def test_selected_panel_replay_supplies_the_same_opening(self):
        expected = self.reply(1)
        original = "03" * 64
        self.header.update(original=original, claim=self.claim)
        del self.result["claim"]
        status = dict(claim=self.claim, actor=self.actor, traceIndex=1, originalBlock=original,
                      traceRoot=self.result["body"]["roots"][3], traceCount=3, reviewDaa=9, requestDeadline=10,
                      descriptor=self.header["descriptor"], attempt=self.header["attempt"])
        self.assertEqual(self.reply(1, status), expected)
        for invalid in (None, dict(status, originalBlock=self.actor), dict(status, traceIndex=2)):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                self.reply(1, invalid)
        self.result["submittedBody"] = self.result["body"]
        with self.assertRaisesRegex(ValueError, "mismatch"):
            self.reply(1, status)

    def test_refuses_outside_position_and_altered_journal(self):
        with self.assertRaises(ValueError):
            self.reply(3)
        self.rows[0]["root"] = self.actor
        with self.assertRaisesRegex(ValueError, "Trace root"):
            self.reply(2)


if __name__ == "__main__":
    unittest.main()
