"""Synthetic fixtures only. No policy signer, native service, or public data."""
from contextlib import redirect_stdout
from hashlib import sha256
from io import StringIO
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

import testnet12_tb1_split_preflight as check


class Layout(TestCase):
    def setUp(self):
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.base = Path(temporary.name).resolve()
        self.worker = self.base / "holder"
        self.owner = self.base / "resident-duty-owner"
        self.pin = bytes(range(64))
        self.policy = b'{"terms":{"version":3},"sample":1}'
        self.args = dict(policy_id=self.pin.hex(), policy_sha256=sha256(self.policy).hexdigest())
        for d, role in ((self.worker, "worker"), (self.owner, "owner")):
            d.mkdir(mode=0o700)
            (d/"exchange").mkdir(mode=0o700)
            self.put(d/"exchange"/"policy-id", self.pin)
            self.put(d/(role+"-mode"), self.pin)
            self.put(d/check.POLICY, self.policy)
        self.put(self.owner/check.OWNER, b"0"*64+b"\n")
        self.put(self.worker/check.PAYER, b"x"*32)
        self.keys = self.worker/"common-87-keys"
        self.keys.mkdir(mode=0o700)
        for name in check.local.COMMON:
            self.put(self.keys/name, b"y"*32)

    def put(self, path, data):
        path.write_bytes(data)
        path.chmod(0o600)

    def samples(self):
        return check.inventory(self.worker, "worker"), check.inventory(self.owner, "owner")

    def test_only_public_files_opened_and_nothing_modified(self):
        def states():
            return {p: (p.stat().st_ino, p.stat().st_ctime_ns) for p in self.base.rglob("*")}
        state = states()
        real_open = os.open

        def guarded(path, flags, *args, **kwargs):
            name = Path(path).name
            self.assertFalse(flags & (os.O_CREAT | os.O_WRONLY | os.O_RDWR | os.O_TRUNC))
            self.assertTrue(flags & os.O_DIRECTORY or name in
                            (check.POLICY, "worker-mode", "owner-mode", "policy-id"))
            return real_open(path, flags, *args, **kwargs)
        with patch.object(check.os, "open", guarded):
            samples = self.samples()
            result = check.review(*samples, **self.args)
        self.assertEqual(state, states())
        self.assertTrue(result["splitCustodyLayoutVerified"])
        for flag in ("relayVerified", "localKeysVerified", "nativeAdmissionConfirmed",
                     "signingAuthorized", "paymentAuthorized", "authorityDocumentsChecked"):
            self.assertIs(result[flag], False)
        self.assertNotIn(self.pin.hex(), json.dumps(samples))

    def test_mixed_roles_and_key_placement(self):
        for path in (self.worker/check.OWNER, self.owner/check.PAYER, self.keys/check.OWNER,
                     self.owner/"common-87-keys", self.owner/"worker-mode", self.worker/"owner-mode",
                     self.owner/check.local.COMMON[0]):
            with self.subTest(path=path):
                self.put(path, self.pin)
                with self.assertRaises(ValueError):
                    self.samples()
                path.unlink()

    def test_missing_malformed_and_linked_metadata(self):
        for path in (self.owner/check.OWNER, self.worker/check.PAYER, self.keys/check.local.COMMON[-1]):
            with self.subTest(path=path):
                saved = path.with_suffix(".old")
                path.rename(saved)
                with self.assertRaises(ValueError):
                    self.samples()
                path.symlink_to(saved)
                with self.assertRaises(ValueError):
                    self.samples()
                path.unlink()
                os.link(saved, path)
                with self.assertRaises(ValueError):
                    self.samples()
                path.unlink()
                self.put(path, b"x")
                with self.assertRaises(ValueError):
                    self.samples()
                path.unlink()
                saved.rename(path)

    def test_unexpected_exchange_and_intents_require_reconciliation(self):
        for path in (self.owner/"exchange"/("a"*128+".request"),
                     self.worker/"exchange"/("b"*128+".packet"),
                     self.owner/("resident-duty-key-"+self.pin.hex()+".worker-split"),
                     self.worker/("resident-duty-key-"+self.pin.hex()+"-0.intent"),
                     self.worker/"exchange"/".duty-partial"):
            self.put(path, b"x")
            with self.assertRaisesRegex(ValueError, "reconcile"):
                self.samples()
            path.unlink()

    def test_wrong_mode_and_retained_pin(self):
        for path in (self.owner/"owner-mode", self.worker/"worker-mode",
                     self.worker/"exchange"/"policy-id", self.owner/"exchange"/"policy-id"):
            self.put(path, self.pin[::-1])
            with self.assertRaises(ValueError):
                self.samples()
            self.put(path, self.pin)
        self.put(self.owner/check.AUTHORITY, self.pin)
        check.review(*self.samples(), **self.args)
        self.put(self.worker/check.AUTHORITY, self.pin[::-1])
        with self.assertRaises(ValueError):
            self.samples()

    def test_binary_pins_must_be_full_length_even_when_equal(self):
        for bad in (self.pin[:-1], bytes(64), self.pin.hex().encode()):
            for path in (self.owner/"owner-mode", self.owner/"exchange"/"policy-id"):
                self.put(path, bad)
            with self.assertRaises(ValueError):
                self.samples()

    def test_no_symlinks_or_public_readable_roots(self):
        alias = self.base/"alias"
        alias.symlink_to(self.worker)
        with self.assertRaises(ValueError):
            check.inventory(alias, "worker")
        for path in (self.worker, self.owner, self.owner/"exchange", self.keys):
            path.chmod(0o755)
            with self.assertRaises(ValueError):
                self.samples()
            path.chmod(0o700)
        (self.worker/"exchange"/"policy-id").unlink()
        (self.worker/"exchange").rmdir()
        (self.worker/"exchange").symlink_to(self.owner/"exchange")
        with self.assertRaises(OSError):
            self.samples()

    def test_wrong_version_or_different_document(self):
        for raw in (b'{"terms":{"version":4}}', b'{"terms":{"version":3.0}}',
                    b'{"terms":{"version":4,"version":3}}', self.policy+b" "):
            self.put(self.owner/check.POLICY, raw)
            with self.assertRaises(ValueError):
                check.review(*self.samples(), **self.args)

    def test_forged_or_different_summaries_never_authorize(self):
        w, o = self.samples()
        for change in (dict(role="owner"), dict(signingAuthorized=True), dict(schema=True),
                       dict(version=4), dict(freshExchange=1), dict(unknown=1), dict(modeSha256="00"*32)):
            with self.assertRaises(ValueError):
                check.review(dict(w, **change), o, **self.args)
        with self.assertRaises(ValueError):
            check.review(w, w, **self.args)
        for change in (dict(policy_id="00"*64), dict(policy_id=self.pin.hex().upper()),
                       dict(policy_id=self.pin[::-1].hex()), dict(policy_sha256="11"*32)):
            with self.assertRaises(ValueError):
                check.review(w, o, **dict(self.args, **change))

    def test_replaced_configuration_between_reads(self):
        original = check._snapshot

        def replace(root, role):
            result = original(root, role)
            self.put(self.worker/check.POLICY, self.policy+b" ")
            return result
        with patch.object(check, "_snapshot", replace), self.assertRaisesRegex(ValueError, "changed"):
            check.inventory(self.worker, "worker")

    def test_cli(self):
        paths = []
        for role, root in (("worker", self.worker), ("owner", self.owner)):
            with redirect_stdout(StringIO()) as out:
                check.main(["inventory", role, str(root)])
            path = self.base/(role+".json")
            self.put(path, out.getvalue().encode())
            paths.append(str(path))
        with redirect_stdout(StringIO()) as out:
            check.main(["review", *paths, "--policy-id", self.args["policy_id"],
                        "--policy-sha256", self.args["policy_sha256"]])
        self.assertEqual(json.loads(out.getvalue()), check.review(*self.samples(), **self.args))
