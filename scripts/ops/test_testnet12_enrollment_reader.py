from contextlib import closing
import sqlite3
from unittest import TestCase, skipUnless
import test_testnet12_mad2_dispatch as fixture
import testnet12_enrollment_reader as reader


@skipUnless(fixture.owners.MLDSA87PrivateKey, "requires isolated ML-DSA-87 signing")
class Controller(TestCase):
    def setUp(self):
        f = self.f = fixture.Dispatch()
        self.addCleanup(f.doCleanups)
        f.setUp()
        f.publish()

    def read(self):
        f = self.f
        with reader.d.fee_writer(f.db, preparing=True):
            return reader.reservation(f.db, f.stage, f.expected, f.cp, f.packet)

    def test_matches_original_packet_and_separate_companion(self):
        req, hashes, mailbox = self.read()
        self.assertEqual(req, reader.document(self.f.calls[0]))
        self.assertEqual(hashes, self.f.hashes)
        self.assertEqual(mailbox, reader.sha256(reader.d.PACKET.read_bytes()).hexdigest())

    def test_native_pointer_even_if_dangling_blocks_audit(self):
        db = self.f.db
        db.with_name(db.name + ".first-native.json").symlink_to("absent")
        self.assertRaisesRegex(ValueError, "native record", self.read)

    def test_each_missing_or_changed_row_prevents_reconciliation(self):
        for sql in ("DELETE FROM committee_companion", "DELETE FROM reservations WHERE stage='binding'",
                    "UPDATE signed_carriers SET transaction_json='{}'", "DELETE FROM admission_packets"):
            with self.subTest(sql=sql):
                with closing(sqlite3.connect(":memory:")) as backup, closing(sqlite3.connect(self.f.db)) as db:
                    db.backup(backup)
                    with db:
                        db.execute(sql)
                    self.assertRaisesRegex(ValueError, "different", self.read)
                    backup.backup(db)
                    self.read()
