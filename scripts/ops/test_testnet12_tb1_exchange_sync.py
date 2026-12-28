"""No network, node, signing authority or key material."""
from dataclasses import replace
from hashlib import blake2b
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

import testnet12_tb1_exchange_sync as sync
from test_testnet12_tb1_duty_relay import ACTION, OTHER, POLICY, changed, fixture


class RemoteExchange(TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.worker, self.owner = [Path(tmp.name).resolve()/x/"exchange" for x in ("w", "o")]
        for path in (self.worker, self.owner):
            path.mkdir(parents=True)
            (path/"policy-id").write_bytes(bytes.fromhex(POLICY))
        q, p = fixture()
        self.request, self.packet = q, p
        self.scope = sync.Scope(bytes.fromhex(POLICY), b"n"*64, b"o"*64,
                                b"b"*64 + (3).to_bytes(4, "little"), blake2b(b"s"*2592).digest(),
                                q[sync.relay.BODY_END-192:sync.relay.BODY_END], 2)
        (self.worker/(ACTION+".request")).write_bytes(q)

    def transfer(self, side):
        src, dst = (self.worker, self.owner) if side == "owner" else (self.owner, self.worker)
        return sync.receive(dst, self.scope, sync.snapshot(src, self.scope), side=side)

    def test_exchange_round_trip_and_restart(self):
        self.assertEqual(self.transfer("owner"), 1)
        self.assertEqual(self.transfer("owner"), 0)
        self.assertEqual(self.transfer("worker"), 0)
        (self.owner/(ACTION+".packet")).write_bytes(self.packet)
        self.assertEqual(self.transfer("worker"), 1)
        self.assertEqual(self.transfer("worker"), 0)
        self.assertEqual((self.worker/(ACTION+".packet")).read_bytes(), self.packet)

    def test_scope_boundaries(self):
        for field in ("network", "operator", "bond", "worker", "channels", "policy"):
            with self.subTest(field=field), self.assertRaises(ValueError):
                sync.snapshot(self.worker, replace(self.scope, **{field: changed(getattr(self.scope, field), 0)}))
        with self.assertRaises(ValueError):
            replace(self.scope, limit=True)

    def test_whole_batch_checked_before_first_install(self):
        for name, proof in ((OTHER, changed(self.request, 200)), ("../bad", self.request),
                            ("00"*64, self.request)):
            with self.assertRaises(ValueError):
                sync.receive(self.owner, self.scope,
                             {ACTION: (self.request, None), name: (proof, None)}, side="owner")
            self.assertFalse((self.owner/(ACTION+".request")).exists())

    def test_owner_cannot_create_worker_request(self):
        (self.owner/(OTHER+".request")).write_bytes(self.request)
        for side in ("owner", "worker"):
            with self.assertRaises(ValueError):
                self.transfer(side)

    def test_conflicting_request_and_forged_correspondence(self):
        self.transfer("owner")
        proof = self.owner/(ACTION+".request")
        proof.write_bytes(changed(self.request, 73))
        with self.assertRaises(ValueError):
            self.transfer("worker")
        proof.write_bytes(self.request)
        (self.owner/(ACTION+".packet")).write_bytes(changed(self.packet, 73))
        with self.assertRaises(ValueError):
            self.transfer("worker")
        self.assertFalse((self.worker/(ACTION+".packet")).exists())

    def test_refuse_replacement_and_missing_reply(self):
        self.transfer("owner")
        packet = self.owner/(ACTION+".packet")
        packet.write_bytes(self.packet)
        self.transfer("worker")
        packet.unlink()
        with self.assertRaises(ValueError):
            self.transfer("worker")
        packet.write_bytes(changed(self.packet, sync.relay.POSSESSION_END))
        with self.assertRaises(ValueError):
            self.transfer("worker")

    def test_pin_change_during_copy(self):
        original = sync.relay.publish

        def interfere(*args):
            (self.owner/"policy-id").write_bytes(bytes(64))
            return original(*args)

        with patch.object(sync.relay, "publish", interfere), self.assertRaises(ValueError):
            self.transfer("owner")
        self.assertEqual(list(self.owner.iterdir()), [self.owner/"policy-id"])

    def test_limit_and_stray_file(self):
        (self.worker/"other").write_text("ignored")
        (self.worker/(OTHER+".request")).write_bytes(self.request)
        with self.assertRaises(ValueError):
            sync.snapshot(self.worker, replace(self.scope, limit=1))
        self.assertEqual(set(sync.snapshot(self.worker, self.scope)), {ACTION, OTHER})
