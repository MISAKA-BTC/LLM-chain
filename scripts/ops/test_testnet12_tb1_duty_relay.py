"""Local, synthetic transport fixtures only. No signing or node calls."""
from contextlib import redirect_stdout
from hashlib import sha3_512
from io import StringIO
import json
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

import testnet12_tb1_duty_relay as relay


POLICY = "a2"*64
ACTION = "b1"*64
OTHER = "c3"*64


def fixture():
    channels = [bytes([n])*2592 for n in range(1, 4)]
    body = (b"n"*64 + b"a"*64 + b"o"*64 + b"b"*64 + (3).to_bytes(4, "little") + b"\x02" + b"s"*2592
            + b"".join(sha3_512(b"MISAKA/TB1/common-role/channel-key/v2"+key).digest() for key in channels))
    possession = b"w"*4627
    rows = b"".join(key + b"p"*4627 for key in channels)
    return (b"TB1KPF01"+body+possession+rows, b"TB1KEY02"+body+possession+b"y"*4627+rows)


def changed(raw, i):
    return raw[:i] + bytes([raw[i] ^ 1]) + raw[i+1:]


class Relay(TestCase):
    def setUp(self):
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.base = Path(temporary.name).resolve()
        self.worker, self.owner = (self.base/n/"exchange" for n in ("worker", "owner"))
        for root in (self.worker, self.owner):
            root.mkdir(parents=True)
            (root/"policy-id").write_bytes(bytes.fromhex(POLICY))
        self.request, self.packet = fixture()
        self.src, self.dst = (r/(ACTION+".request") for r in (self.worker, self.owner))
        self.reply, self.returned = (r/(ACTION+".packet") for r in (self.owner, self.worker))
        self.src.write_bytes(self.request)

    def relay(self, limit=relay.MAX_ACTIONS):
        return relay.relay_once(self.worker, self.owner, POLICY, limit)

    def test_two_way_and_restarts_do_not_rewrite_records(self):
        self.assertEqual((len(self.request), len(self.packet)), (29337, 33964))
        result = self.relay()
        self.assertEqual(result, dict(actions=1, requestsCopied=1, packetsCopied=0, waitingForOwner=1,
                                      nativeVerificationRequired=True, signingAuthorized=False))
        self.assertEqual(self.dst.read_bytes(), self.request)
        self.assertFalse(self.returned.exists())
        identity = self.dst.stat().st_ino
        self.assertEqual(self.relay()["requestsCopied"], 0)
        self.reply.write_bytes(self.packet)
        self.assertEqual(self.relay()["packetsCopied"], 1)
        self.assertEqual(self.returned.read_bytes(), self.packet)
        returned = self.returned.stat().st_ino
        self.assertEqual(self.relay()["packetsCopied"], 0)
        self.assertEqual((self.dst.stat().st_ino, self.returned.stat().st_ino), (identity, returned))

    def test_request_extent_tag_channels_and_seat(self):
        for proof in (self.request[:-1], self.request+b"x", changed(self.request, 7),
                      changed(self.request, 2861), changed(self.request, 7680),
                      self.request[:268]+b"\x04"+self.request[269:]):
            self.src.write_bytes(proof)
            with self.assertRaises(ValueError):
                self.relay()
            self.assertFalse(self.dst.exists())

    def test_packet_extent_tag_body_possession_and_channel_rows(self):
        self.relay()
        for packet in (self.packet[:-1], self.packet+b"x", changed(self.packet, 7), changed(self.packet, 72),
                       changed(self.packet, 3053), changed(self.packet, 7679), changed(self.packet, 12307),
                       changed(self.packet, 33963)):
            self.reply.write_bytes(packet)
            with self.assertRaises(ValueError):
                self.relay()
            self.assertFalse(self.returned.exists())

    def test_conflict_on_later_action_stops_before_first_copy(self):
        (self.worker/(OTHER+".request")).write_bytes(self.request)
        (self.owner/(OTHER+".request")).write_bytes(changed(self.request, 72))
        with self.assertRaisesRegex(ValueError, "owner request"):
            self.relay()
        self.assertFalse(self.dst.exists())

    def test_orphans_and_changed_original_stop(self):
        self.reply.write_bytes(self.packet)
        self.src.unlink()
        with self.assertRaises(ValueError):
            self.relay()
        self.src.write_bytes(self.request)
        self.relay()
        self.reply.write_bytes(changed(self.packet, 7680))  # changed owner signature
        with self.assertRaisesRegex(ValueError, "worker packet"):
            self.relay()
        self.assertEqual(self.returned.read_bytes(), self.packet)
        self.reply.unlink()
        with self.assertRaises(ValueError):
            self.relay()

    def test_policy_is_exact_raw_id_on_both_sides(self):
        for root in (self.worker, self.owner):
            path = root/"policy-id"
            path.unlink()
            with self.assertRaises(ValueError):
                self.relay()
            for raw in (POLICY.encode(), bytes.fromhex(POLICY)[:32], bytes(64)):
                path.write_bytes(raw)
                with self.assertRaises(ValueError):
                    self.relay()
            path.write_bytes(bytes.fromhex(POLICY))
        for value in (POLICY.upper(), POLICY[:64], "00"*64, POLICY+"\n"):
            with self.assertRaises(ValueError):
                relay.relay_once(self.worker, self.owner, value)
        self.assertFalse(self.dst.exists())

    def test_reject_links_special_files_and_aliased_roots(self):
        with self.assertRaises(ValueError):
            relay.relay_once(self.worker, self.worker, POLICY)
        alias = self.base/"alias"
        alias.symlink_to(self.worker.parent)
        with self.assertRaises(OSError):
            relay.relay_once(alias/"exchange", self.owner, POLICY)
        for path in (self.dst, self.reply, self.returned, self.worker/"policy-id"):
            path.unlink(missing_ok=True)
            path.symlink_to(self.src)
            with self.assertRaises(ValueError):
                self.relay()
            path.unlink()
        (self.worker/"policy-id").write_bytes(bytes.fromhex(POLICY))
        os.link(self.src, self.base/"alias-request")
        with self.assertRaises(ValueError):
            self.relay()
        self.src.unlink()
        os.mkfifo(self.src)
        with self.assertRaises(ValueError):
            self.relay()
        self.assertFalse(self.dst.exists())

    def test_only_public_records_are_opened(self):
        (self.worker/"private.seed").write_bytes(b"unrelated fixture")
        (self.owner/"config.json").write_bytes(b"{}")
        with patch.object(os, "open", wraps=os.open) as opened:
            self.relay()
        names = {call.args[0] for call in opened.call_args_list}
        self.assertTrue(names.isdisjoint({"private.seed", "config.json"}))

    def test_name_and_action_limits(self):
        for action in (OTHER.upper(), ACTION[:126], "policy-id", ACTION+"0"):
            target = self.worker/(action+".request")
            target.write_bytes(self.request)
            with self.assertRaises(ValueError):
                self.relay()
            target.unlink()
        (self.worker/(OTHER+".request")).write_bytes(self.request)
        for limit in (0, 1, 256, True):
            with self.assertRaises(ValueError):
                self.relay(limit)
        self.assertFalse(self.dst.exists())
        self.assertEqual(self.relay(2)["requestsCopied"], 2)

    def test_exclusive_publish_preserves_a_racing_writer_and_recovers_after_interruption(self):
        with patch.object(relay, "rename_new", side_effect=OSError("interrupted")), self.assertRaises(OSError):
            self.relay()
        self.assertEqual(list(self.owner.iterdir()), [self.owner/"policy-id"])
        rename = relay.rename_new
        conflicting = changed(self.request, 72)

        def race(root, temporary, name):
            self.dst.write_bytes(conflicting)
            rename(root, temporary, name)

        with patch.object(relay, "rename_new", race), self.assertRaises(ValueError):
            self.relay()
        self.assertEqual(self.dst.read_bytes(), conflicting)

    def test_changed_policy_after_preflight_blocks_installation(self):
        publish = relay.publish

        def changed_policy(*args):
            (self.owner/"policy-id").write_bytes(bytes.fromhex(OTHER))
            return publish(*args)

        with patch.object(relay, "publish", changed_policy), self.assertRaisesRegex(ValueError, "policy ID"):
            self.relay()
        self.assertFalse(self.dst.exists())
        self.assertEqual(list(self.owner.iterdir()), [self.owner/"policy-id"])

    def test_identical_concurrent_publication_is_idempotent(self):
        publish = relay.publish

        def concurrent(*args):
            self.dst.write_bytes(self.request)
            return publish(*args)

        with patch.object(relay, "publish", concurrent):
            self.assertEqual(self.relay()["requestsCopied"], 0)
        self.assertEqual(self.dst.read_bytes(), self.request)

    def test_watch_waits_for_owner_without_reopening_private_files(self):
        args = ["relay", "--worker-root", str(self.worker), "--owner-root", str(self.owner),
                "--policy-id", POLICY, "--watch"]

        def tick(_):
            if self.reply.exists():
                raise KeyboardInterrupt()
            self.reply.write_bytes(self.packet)

        output = StringIO()
        with patch.object(sys, "argv", args), patch.object(relay.time, "sleep", tick), redirect_stdout(output), \
                self.assertRaises(KeyboardInterrupt):
            relay.main()
        self.assertEqual([json.loads(line)["waitingForOwner"] for line in output.getvalue().splitlines()], [1, 0])
        self.assertEqual(self.returned.read_bytes(), self.packet)
