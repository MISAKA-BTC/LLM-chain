import sqlite3
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from pathlib import Path

from smol_fee_budget import LIMITS, TOTAL, check_unreserved, fee_writer, heartbeat_packet, lookup, lookup_packet, reserve


class FeeBudgetTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.db = Path(directory.name) / 'fees.db'
        self.rows = {
            stage: (stage, f'{i:0128x}', f'{i+100:0128x}:0', fee)
            for i, (stage, fee) in enumerate(LIMITS.items(), start=1)
        }

    def test_concurrent_reservations_and_restart(self):
        binding = self.rows['binding']
        with ThreadPoolExecutor(max_workers=2) as pool:
            jobs = [pool.submit(reserve, self.db, [binding]) for _ in range(2)]
            for job in jobs:
                job.result()
        with self.assertRaises(ValueError):
            reserve(self.db, [(*binding[:3], binding[3] - 1)])
        for stages in [('enrollment',), ('proposal', 'disclosure'), ('vote',)]:
            reserve(self.db, [self.rows[s] for s in stages])
        with closing(sqlite3.connect(self.db)) as connection:
            self.assertEqual(connection.execute('SELECT COUNT(*), SUM(fee) FROM reservations').fetchone(), (5, TOTAL))

    def test_preparation_lock_and_conflict_checks_precede_new_signatures(self):
        source = self.rows["binding"][2]
        with fee_writer(self.db, preparing=True) as write:
            check_unreserved(self.db, ["binding"], {source})
            self.assertFalse(self.db.exists())
            with self.assertRaises(BlockingIOError):
                with fee_writer(self.db.parent / "." / self.db.name, preparing=True):
                    self.fail("second fee writer acquired the same journal")
            write([self.rows["binding"]])
        with fee_writer(self.db, preparing=True):
            for stages, inputs in ((["binding"], {self.rows["vote"][2]}), (["vote"], {source})):
                with self.assertRaisesRegex(ValueError, "already reserved"):
                    check_unreserved(self.db, stages, inputs)
            check_unreserved(self.db, ["vote"], {self.rows["vote"][2]})
        self.assertEqual(lookup(self.db, "binding")["outpoint"], source)

    def test_preparation_never_replaces_an_unrecognized_journal(self):
        self.db.touch()
        with fee_writer(self.db, preparing=True):
            with self.assertRaisesRegex(ValueError, "not a fee journal"):
                check_unreserved(self.db, ["vote"], {self.rows["vote"][2]})
        self.assertEqual(self.db.read_bytes(), b"")

    def test_resume_uses_existing_journal_only(self):
        with self.assertRaises(sqlite3.OperationalError):
            lookup(self.db, 'binding')
        self.assertFalse(self.db.exists())
        stage, txid, point, fee = self.rows['binding']
        reserve(self.db, [self.rows[stage]])
        self.assertEqual(lookup(self.db, stage), dict(txid=txid, outpoint=point, fee=fee))
        with self.assertRaises(ValueError):
            lookup(self.db, 'vote')

    def test_recover_signed_pair_after_lost_builder_output(self):
        pair = [self.rows[s] for s in ('proposal', 'disclosure')]
        bodies = {row[1]: {'payload': row[0], 'inputs': []} for row in pair}
        with self.assertRaisesRegex(ValueError, 'transaction set'):
            reserve(self.db, pair, signed_transactions={})
        reserve(self.db, pair, signed_transactions=bodies)
        for stage, txid, _, _ in pair:
            self.assertEqual(lookup(self.db, stage, include_transaction=True)['transaction'], bodies[txid])
        with self.assertRaisesRegex(ValueError, 'saved signed transaction'):
            reserve(self.db, pair, signed_transactions={**bodies, pair[1][1]: {'payload': 'changed'}})
        self.assertEqual(lookup(self.db, 'disclosure', include_transaction=True)['transaction'], bodies[pair[1][1]])

    def test_packet_survives_restart_with_original_parent_and_pair_order(self):
        entries = [self.rows[stage] for stage in ("proposal", "disclosure")]
        ids = [entry[1] for entry in entries]
        txs = [{"payload": stage} for stage in ("proposal", "disclosure")]
        bodies = dict(zip(ids, txs))
        packet = dict(selectedParent="ab" * 64, commitment="cd" * 64, transactions=txs, transactionIds=ids)
        with self.assertRaisesRegex(ValueError, "differs from reviewed"):
            reserve(self.db, entries, signed_transactions=bodies, packet=dict(packet, transactionIds=ids[::-1]))
        self.assertFalse(self.db.exists())
        for _ in range(2):
            reserve(self.db, entries, signed_transactions=bodies, packet=packet)
        with self.assertRaisesRegex(ValueError, "saved submission"):
            reserve(self.db, entries, signed_transactions=bodies, packet=dict(packet, selectedParent="ef" * 64))
        self.assertEqual(lookup_packet(self.db, "proposal"), packet)

    def test_registered_proposal_export_keeps_legacy_fields_and_rejects_unreviewed_extras(self):
        entries = [self.rows[stage] for stage in ("proposal", "disclosure")]
        ids = [entry[1] for entry in entries]
        txs = [{"payload": stage} for stage in ("proposal", "disclosure")]
        packet = dict(selectedParent="ab"*64, templateParent="ac"*64, proposalId="ad"*64,
                      descriptor="ae"*64, generation=1, deadlineExclusive=20,
                      commitment="af"*64, transactions=txs, transactionIds=ids)
        for i, extra in enumerate(({}, {"modelAdmission": {}}, {"point": "ff"*64}, {"reviewDaa": 20})):
            db = self.db.with_name(f"journal-{i}.db")
            reserve(db, entries, signed_transactions=dict(zip(ids, txs)), packet=dict(packet, **extra))
            if not extra:
                self.assertEqual(heartbeat_packet(db, "proposal"), packet)
            else:
                with self.assertRaises(ValueError):
                    heartbeat_packet(db, "proposal")
            self.assertEqual(lookup_packet(db, "proposal"), dict(packet, **extra))

    def test_single_packet_and_legacy_journal(self):
        entry = self.rows["vote"]
        reserve(self.db, [entry])
        with self.assertRaisesRegex(ValueError, "no saved submission"):
            lookup_packet(self.db, "vote")
        packet = dict(selectedParent="ab" * 64, decisionMarker="cd" * 64, transactionId=entry[1], transaction={"payload":"vote"})
        reserve(self.db, [entry], signed_transactions={entry[1]:packet["transaction"]}, packet=packet)
        self.assertEqual(lookup_packet(self.db, "vote"), packet)

    def test_heartbeat_exports_original_enrollment_and_vote(self):
        for stage, key in (("enrollment", "rosterMarker"), ("vote", "decisionMarker")):
            entry = self.rows[stage]
            transaction = {"payload": stage}
            packet = dict(selectedParent="ab"*64, templateParent="bc"*64, transactionId=entry[1], transaction=transaction)
            packet[key] = "cd"*64
            if stage == "vote":
                packet["deadlineExclusive"] = 82
            reserve(self.db, [entry], signed_transactions={entry[1]:transaction}, packet=packet)
            expected = dict(packet, stage=stage, marker=packet[key])
            del expected[key]
            self.assertEqual(heartbeat_packet(self.db, stage), expected)

    def test_funded_enrollment_reserves_only_registrant_fee_and_pins_companion(self):
        entry = self.rows["enrollment"]
        tx = {"payload": b"MAD2AU01".hex()}
        sponsor_id, source = "a1"*64, "b2"*64
        companion = {"payload": b"MAD2BD01".hex(),
                     "inputs": [{"previousOutpoint": {"transactionId": source, "index": 0}}],
                     "outputs": [{"value": 17}]}
        envelope = dict(genesis="21"*64, pinned_block="ab"*64, source_parent="bc"*64, transactions=[tx, companion])
        sponsor = dict(transactionId=sponsor_id, feeInput=source+":0", inputSompi=19, feeSompi=2)
        packet = dict(selectedParent=envelope["source_parent"], templateParent=envelope["pinned_block"],
                      transactionId=entry[1], transaction=tx, committeeConsent=sponsor, signedStage=envelope)
        reserve(self.db, [entry], signed_transactions={entry[1]:tx}, packet=packet)
        self.assertEqual(heartbeat_packet(self.db, "enrollment"), envelope)
        self.assertEqual(lookup(self.db, "enrollment")["fee"], entry[3])
        with closing(sqlite3.connect(self.db)) as connection:
            self.assertEqual(connection.execute("SELECT COUNT(*), SUM(fee) FROM reservations").fetchone(), (1, entry[3]))
        with self.assertRaisesRegex(ValueError, "overlaps"):
            reserve(self.db, [("vote", self.rows["vote"][1], source+":0", 1)])
        with self.assertRaisesRegex(ValueError, "fee reservation"):
            reserve(self.db, [entry], signed_transactions={entry[1]:tx},
                    packet=dict(packet, committeeConsent=dict(sponsor, feeSompi=3)))

    def test_heartbeat_rejects_vote_missing_original_deadline(self):
        entry = self.rows["vote"]
        packet = dict(selectedParent="ab"*64, templateParent="bc"*64, decisionMarker="cd"*64,
                      transactionId=entry[1], transaction={"payload":"vote"})
        reserve(self.db, [entry], signed_transactions={entry[1]:packet["transaction"]}, packet=packet)
        with self.assertRaisesRegex(ValueError, "deadline"):
            heartbeat_packet(self.db, "vote")

    def test_pair_rolls_back_on_conflict(self):
        proposal, disclosure = self.rows['proposal'], self.rows['disclosure']
        with self.assertRaises(ValueError):
            reserve(self.db, [proposal])
        reserve(self.db, [self.rows['binding']])
        with self.assertRaises(sqlite3.IntegrityError):
            reserve(self.db, [proposal, (*disclosure[:2], self.rows['binding'][2], disclosure[3])])
        with closing(sqlite3.connect(self.db)) as connection:
            self.assertEqual(connection.execute('SELECT stage FROM reservations').fetchall(), [('binding',)])
        reserve(self.db, [proposal, disclosure])

    def test_refuses_invalid_fees(self):
        stage, txid, point, fee = self.rows['binding']
        for bad in (0, -1, True, fee + 1):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                reserve(self.db, [(stage, txid, point, bad)])


if __name__ == '__main__':
    unittest.main()
