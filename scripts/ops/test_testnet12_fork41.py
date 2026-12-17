"""Offline fork41 journal tests. Set T12_EPOCH_ROOT to the evidence parent."""
from copy import deepcopy
import os
from pathlib import Path
import struct
import unittest

import testnet12_fork41 as audit


class Framing(unittest.TestCase):
    def test_only_exact_market_and_activation_sinks_are_excluded_from_totals(self):
        for tag in (b"MSKMDL01", b"MSKACT01", b"MSKMDL00"):
            for version in (0, 1):
                script = b"\x6a\x08" + tag + b"\x40" + bytes(64)
                v = struct.pack("<QQ?HQ", 30658, 10, False, version, len(script)) + script
                self.assertEqual(audit.amount(v), 10)
                self.assertEqual(audit.reported_amount(v), 10 if version or tag.endswith(b"00") else 0)

    def test_ledger_keeps_outpoint_and_rejects_invalid_lengths(self):
        key, value = audit.point("ab"*64, 0, 30658, 10, False, "0000" + "01"*69)
        raw = key + struct.pack("<I", len(value)) + value
        self.assertEqual(list(audit.entries(raw)), [(key, value)])
        for broken in (raw[:-1], raw + b"x", raw[:91] + bytes(8) + raw[99:]):
            with self.assertRaises(ValueError):
                list(audit.entries(broken))


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "external fork41 observations required")
class ForkObservations(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.window, cls.data = audit.load(Path(os.environ["T12_EPOCH_ROOT"]))

    def changed(self, name):
        data = self.data.copy()
        data[name] = deepcopy(data[name])
        return data

    def test_replacement_by_accepting_hash_and_later_view(self):
        result = audit.verify(self.window, self.data)
        self.assertEqual([row["hash"] for row in result["accepting_blocks"]], self.window["reorg.json"]["path"])
        self.assertEqual([len(row["ids"]) for row in result["accepting_blocks"]], [1, 2, 1])
        self.assertEqual(result["replayed_count"], 154901)
        self.assertEqual(result["replayed_total_sompi"], 1007522005774229601)
        self.assertEqual(result["fee_remainder_sompi"], 103507)
        self.assertEqual(result["peers"], 4)
        self.assertTrue(result["target_undo_redo"])
        for key in ("old_branch_spend_undo_tested", "node_restart_verified", "ibd_verified", "palw_replayed"):
            self.assertFalse(result[key])

    def test_equal_daa_cannot_substitute_a_sibling(self):
        data = self.changed("tail.gz")
        rows = data["tail.gz"]["chainBlockAcceptedTransactions"]
        rows[-2]["chainBlockHeader"]["hash"] = rows[-3]["chainBlockHeader"]["hash"]
        with self.assertRaisesRegex(ValueError, "accepting block"):
            audit.verify(self.window, data)

    def test_duplicate_or_wrongly_attributed_spend(self):
        for duplicate in (True, False):
            data = self.changed("tail.gz")
            txs = data["tail.gz"]["chainBlockAcceptedTransactions"][-2]["acceptedTransactions"]
            if duplicate:
                txs.append(txs[-1])
            else:
                txs[-1]["verboseData"]["blockHash"] = self.window["reorg.json"]["new"]
            with self.assertRaises(ValueError):
                audit.verify(self.window, data)

    def test_saved_ledger_value_must_match_spent_entry(self):
        (key, value), *_ = audit.changes(self.data)
        raw = self.data["old-ledger.gz"]
        offset = raw.index(key + struct.pack("<I", len(value)) + value) + 72
        changed = raw[:offset] + bytes([raw[offset] ^ 1]) + raw[offset+1:]
        with self.assertRaisesRegex(ValueError, "saved target"):
            audit.verify(self.window, {**self.data, "old-ledger.gz": changed})

    def test_duplicate_worker_credit_and_changed_step(self):
        data = self.changed("restore.json")
        data["restore.json"]["steps"][2][4] += 931568
        with self.assertRaisesRegex(ValueError, "replay balance"):
            audit.verify(self.window, data)
        data = self.changed("fleet.json")
        points = data["fleet.json"]["c"]["reads"]["outpoints"]
        points[1] = points[2]
        with self.assertRaisesRegex(ValueError, "observed outputs"):
            audit.verify(self.window, data)

    def test_later_sink_and_known_zero_are_required(self):
        data = self.changed("fleet.json")
        read = data["fleet.json"]["b"]["reads"]
        read["reserveBalances"][0]["known"] = False
        with self.assertRaisesRegex(ValueError, "reserve"):
            audit.verify(self.window, data)
        read["sink"] = self.window["reorg.json"]["path"][-1]
        with self.assertRaisesRegex(ValueError, "later read"):
            audit.verify(self.window, data)

    def test_changed_palw_preimage(self):
        name = self.window["reorg.json"]["old"] + ".gz"
        data = self.changed(name)
        data[name][1]["statePreimage"][0] ^= 1
        with self.assertRaisesRegex(ValueError, "PALW preimage"):
            audit.verify(self.window, data)


if __name__ == "__main__":
    unittest.main()
