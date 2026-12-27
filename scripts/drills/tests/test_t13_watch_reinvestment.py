"""Synthetic observations. No node, real worker or signing service is started."""
from contextlib import redirect_stdout
import hashlib
from io import StringIO
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_t13_reinvestment import WorkerFixture, audit, digest, h, key, u32, u64, MODEL, RUN
import t13_watch_reinvestment as monitor


def wait_error(tip, **changes):
    detail = dict(parent=tip, code="NativeUnavailable", retry="AfterStateChange",
                  message="expected one authenticated service income event")
    detail.update(changes)
    return monitor.WsRpcError("getPalwFenceSchedule", {"message": json.dumps({"misakaRpcErrorV1": detail})})


class Watch(WorkerFixture):
    observers = 8

    def setUp(self):
        super().setUp()
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.path = Path(folder.name) / "evidence"
        self.args = SimpleNamespace(output=self.path, stop_ns=20_000_000_000, interval=1, attempts=5,
                                    model=MODEL, claim=h(130), activation=h(2), worker_policy=self.worker,
                                    service_recipient=self.prior["serviceRecipient"], service_custody=self.root,
                                    eight=True, follow_worker="0")
        self.body = b"\x02\x00" + key(771) + key(300)
        message = b"FFJOB002" + u32(len(self.body)) + self.body
        self.offer = hashlib.sha3_512(b"MISAKA/PALW/MinimalGC2/job-offer/id/v2" + self.body).hexdigest()
        self.packet = self.root / self.spent["journal"]["file"]
        self.wire = message + bytes(4627*3)
        self.packet.write_bytes(self.wire)
        self.job_action.write_bytes(self.job_action.read_bytes()[:64] + digest(message) + u64(len(self.wire)) + u64(0))
        self.clock = 0
        self.pending = False
        self.page = dict(addedChainBlockHashes=[h(101)], removedChainBlockHashes=[])
        for peer in self.peers:
            peer.height = 39
            peer.close = lambda: None
            peer.spend.update(offer=self.offer, payloadBytes=len(self.wire), payloadSha256=hashlib.sha256(self.wire).hexdigest())
            peer.spend["acceptedOffer"].update(id=self.offer, signingMessageBytes=str(len(message)),
                                                signingMessageSha256=hashlib.sha256(message).hexdigest())
            original = peer.call
            def call(method, params=None, inner=original, observer=peer):
                if method == "getVirtualChainFromBlock":
                    return self.page
                if method == "getPalwFenceSchedule" and params["view"] == monitor.reuse.SERVICE:
                    if self.pending:
                        raise wait_error(h(observer.height))
                    if observer.height == 101:
                        self.assertTrue(params["key"].endswith("/job/"+self.offer))
                        params = dict(params, key=params["key"].replace(self.offer, h(231)))
                return inner(method, params)
            peer.call = call

    def tick(self, seconds):
        self.clock += int(seconds*1e9)
        if not self.pending:
            for peer in self.peers:
                peer.height = 101

    def observe(self, tick=None):
        with patch.object(monitor.time, "monotonic_ns", side_effect=lambda:self.clock), \
             patch.object(monitor.time, "sleep", side_effect=tick or self.tick):
            return monitor.watch(self.peers, RUN, self.args, dict(session="synthetic", sha256="f"*64))

    def events(self):
        return [json.loads(row) for row in (self.path/"attempts.jsonl").read_text().splitlines()]

    def test_payment_pending_then_real_checkpoints_and_automatic_offer(self):
        self.pending = True
        record = self.receipt.read_bytes()
        self.receipt.unlink()
        def tick(seconds):
            self.tick(seconds)
            self.pending = False
            if self.clock == 3_000_000_000:
                self.receipt.write_bytes(record)
        result = self.observe(tick)
        self.assertEqual(result["offer"], self.offer)
        self.assertEqual([row["status"] for row in self.events()], ["opening","pending","unspent","pending","observed"])
        for field, file in [("previousSha256","unspent.json"),("sha256","follow.json")]:
            self.assertEqual(result[field],hashlib.sha256((self.path/file).read_bytes()).hexdigest())
        report = json.loads((self.path/"follow.json").read_bytes())
        self.assertEqual(report["previousSha256"],result["previousSha256"])
        self.assertEqual(report["unattended"],"not_checked")
        self.assertFalse(report["successorFinalChecked"])
        self.assertEqual(len(report["workerVerification"]["nodes"]),8)
        with self.assertRaises(FileExistsError):
            self.observe()

    def test_limits_do_not_generate_an_unspent_record(self):
        self.pending = True
        self.args.attempts = 2
        with self.assertRaisesRegex(TimeoutError, "attempt limit"):
            self.observe()
        self.assertFalse((self.path/"unspent.json").exists())
        self.assertEqual(self.clock, 1_000_000_000)

    def test_deadline_after_unspent_is_not_success(self):
        self.args.stop_ns = 100
        with self.assertRaisesRegex(TimeoutError, "deadline"):
            self.observe()
        self.assertTrue((self.path/"unspent.json").exists())
        self.assertFalse((self.path/"follow.json").exists())

    def test_eighth_observer_reorg(self):
        self.peers[-1].orphan = h(40)
        with self.assertRaisesRegex(ValueError,"not selected"):
            self.observe()
        self.assertEqual(self.events()[-1]["status"], "failed")
        self.assertFalse((self.path/"follow.json").exists())

    def test_prior_replacement_even_if_identical(self):
        def replace(seconds):
            self.tick(seconds)
            first = self.path/"unspent.json"
            second = self.path/"copy"
            second.write_bytes(first.read_bytes())
            second.replace(first)
        with self.assertRaisesRegex(ValueError,"checkpoint replaced"):
            self.observe(replace)

    def test_identity_drift_while_pending(self):
        self.pending = True
        def change(seconds):
            self.tick(seconds)
            self.pending = False
            self.peers[7].epoch += 1
        with self.assertRaisesRegex(ValueError,"generation changed"):
            self.observe(change)
        self.assertFalse((self.path/"unspent.json").exists())

    def test_no_offer_from_unframed_or_incomplete_packet(self):
        for raw in (self.wire[:-1], self.wire+b"x", self.wire[:12]+b"\x01"+self.wire[13:],
                    b"FFJOB001"+self.wire[8:], self.wire[:8]+u32(16385)+self.wire[12:]):
            self.packet.write_bytes(raw)
            info = audit.resident.read_file(self.packet, 1<<20)
            with self.assertRaises(ValueError):
                audit.packet_offer(self.packet, info)

    def test_opaque_or_corrupt_diagnostics_are_terminal(self):
        for changes in (dict(code="Corrupt"), dict(parent=h(40)), dict(retry="Never"),dict(message="receipt changed")):
            self.assertFalse(monitor.pending_payment(wait_error(h(39), **changes), h(39)))
        self.assertFalse(monitor.pending_payment(monitor.WsRpcError("getPalwFenceSchedule", {"message":"busy"}),h(39)))

    def test_later_corruption_beats_first_peer_pending(self):
        self.pending = True
        original = self.peers[-1].call
        def corrupt(method, params=None):
            if method == "getPalwFenceSchedule" and params["view"] == monitor.reuse.SERVICE:
                raise wait_error(h(39),code="Corrupt")
            return original(method,params)
        self.peers[-1].call = corrupt
        with self.assertRaisesRegex(monitor.WsRpcError, "Corrupt"):
            self.observe()
        self.assertEqual(self.clock, 0)
        self.assertFalse((self.path/"unspent.json").exists())

    def test_partial_income_response_cannot_be_retried_as_absence(self):
        original = self.peers[0].call
        def absent(method, params=None):
            if method == "getPalwFenceSchedule" and params["view"] == monitor.reuse.SERVICE:
                raise wait_error(h(39))
            return original(method,params)
        self.peers[0].call = absent
        with self.assertRaisesRegex(ValueError,"partial service"):
            self.observe()
        self.assertEqual(self.clock, 0)

    def test_expiry_during_rpc_cannot_publish_late_success(self):
        original = self.peers[0].call
        def delay(method, params=None):
            value = original(method,params)
            if method == "getVirtualChainFromBlock":
                self.clock = self.args.stop_ns
            return value
        self.peers[0].call = delay
        with self.assertRaisesRegex(TimeoutError,"deadline"):
            self.observe()
        self.assertEqual(self.events()[-1]["status"],"failed")
        self.assertFalse((self.path/"follow.json").exists())

    def test_pinned_output_cannot_be_overwritten(self):
        def collision(seconds):
            self.tick(seconds)
            (self.path / "follow.json").write_bytes(b"previous")
        with self.assertRaises(FileExistsError):
            self.observe(collision)
        self.assertEqual((self.path/"follow.json").read_bytes(), b"previous")
        self.assertNotIn("observed",[r["status"] for r in self.events()])

    def test_four_peer_cli_uses_a_new_session_plan(self):
        plan = monitor.devnet_verification.create("test-run")
        plan["profile"] = "synthetic"
        for row in plan["cases"]:
            row["plan"] = row["criterion"]
        ledger = self.path.parent / "initial.json"
        ledger.write_text(json.dumps(plan))
        argv = ["watch",str(self.root),MODEL,h(130),h(2),str(self.path),"--session","test-run","--ledger",str(ledger),
                "--stop-ns",str(self.args.stop_ns),"--attempts","2","--service-recipient",self.args.service_recipient,
                "--worker-policy", self.worker,"--service-custody",str(self.root),"--follow-worker","0"]
        with patch.object(sys,"argv",argv), patch.object(monitor.time,"monotonic_ns",side_effect=lambda:self.clock), \
             patch.object(monitor.time,"sleep",side_effect=self.tick), patch.object(monitor,"local_fleet",return_value=(RUN,None,range(4))), \
             patch.object(monitor,"PaidPeerRpc",side_effect=lambda host,port,timeout:self.peers[port]), redirect_stdout(StringIO()) as log:
            monitor.main()
            plan["cases"].pop()
            ledger.write_text(json.dumps(plan))
            with self.assertRaisesRegex(ValueError,"missing, reordered"):
                monitor.main()
        self.assertEqual(json.loads(log.getvalue())["offer"], self.offer)
        self.assertEqual(len(self.events()[0]["nodes"]), 4)


if __name__ == "__main__":
    unittest.main()
