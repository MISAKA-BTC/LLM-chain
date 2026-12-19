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


class Receipt(TestCase):
    def setUp(self):
        self.ids = ["a1"*64, "a2"*64]
        self.scope, self.mailbox, self.origin = "00"*32, "11"*32, "22"*64
        seal = dict(hashes=self.ids, mailboxSha256=self.mailbox, nativeIntentObserved=False,
                    childPointerObserved=False, resendAuthorized=False)
        trail = dict(origin=self.origin, firstSelectedChild="77"*64, tip="33"*64, edges=8, bodies=10, mergedBlocks=["66"*64], acceptedIdsChecked=12,
                     tipCommitment="44"*32, chainSha256="55"*32, matchedTransactions=0,
                     resendAuthorized=False, sideBodies=0, priorJunctions=0, bodyTips=1)
        result = dict(trail=trail, tip=trail["tip"], phase="boundary_only", ownerCount=4, inputs=2,
                      inputSha256=reader.audit.FEE_INPUTS, authorized=0)
        self.report = dict(scopeSha256=self.scope, seal=seal, services=4, result=result,
                           priorTipsByHost={k: [] for k in reader.HOSTS}, resendAuthorized=False)

    def read(self, pin=None):
        raw = reader.canonical(self.report)
        return reader.checkpoint_trail(raw, pin or reader.sha256(raw).hexdigest(), self.scope,
                                       self.origin, self.ids, self.mailbox)

    def test_require_independent_digest_and_matching_scope(self):
        self.assertEqual(self.read()["edges"], 8)
        self.assertRaisesRegex(ValueError, "receipt digest", self.read, "ef"*32)
        self.scope = "aa"*32
        self.assertRaisesRegex(ValueError, "ineligible", self.read)

    def test_no_checkpoint_after_change_or_unresolved_fork(self):
        result = self.report["result"]
        for row, key, changed in [(self.report, "services", 3), (self.report["seal"], "nativeIntentObserved", True),
                                  (result, "inputSha256", "ff"*32),
                                  (result, "authorized", 1), (result, "inputs", 1), (result, "tip", "aa"*64),
                                  (result["trail"], "mergedBlocks", []), (result["trail"], "mergedBlocks", None),
                                  (result["trail"], "origin", "01"*64), (result["trail"], "sideBodies", 1),
                                  (result["trail"], "priorJunctions", 1), (result["trail"], "bodyTips", 2),
                                  (result["trail"], "resendAuthorized", True), (result["trail"], "edges", True)]:
            with self.subTest(key=key):
                old, row[key] = row[key], changed
                self.assertRaisesRegex(ValueError, "ineligible", self.read)
                row[key] = old



class ReadOnlyPeerResponse(TestCase):
    def test_fixed_hints_never_accept_failed_process_or_expose_remote_text(self):
        for message, hint in reader._FAILURE_HINTS.items():
            with self.subTest(message=message):
                process = reader.subprocess.CompletedProcess([], 1, b'{}', b'private data\n' + message + b'\n')
                with self.assertRaises(ValueError) as err:
                    reader.peer_response("node", process)
                self.assertEqual(str(err.exception), f"node audit incomplete ({hint})")

    def test_unknown_errors_and_ssh_failure_use_generic_hints(self):
        for code, stderr, hint in [(1, b"ValueError: changed audit tip private", "remote check failed"),
                                   (1, b"ValueError: changed audit tip\nprivate", "remote check failed"),
                                   (1, b"", "remote check failed"), (255, b"private", "SSH failed")]:
            with self.assertRaises(ValueError) as err:
                reader.peer_response("node", reader.subprocess.CompletedProcess([], code, b'{}', stderr))
            self.assertEqual(str(err.exception), f"node audit incomplete ({hint})")

    def test_output_limits_and_decoding_are_still_required(self):
        for data in (b"", b" " * 65535 + b"{}", b"{"):
            with self.assertRaises(ValueError):
                reader.peer_response("node", reader.subprocess.CompletedProcess([], 0, data, b""))
        self.assertEqual(reader.peer_response("node", reader.subprocess.CompletedProcess([], 0, b'{"ok":true}', b"")), {"ok": True})
