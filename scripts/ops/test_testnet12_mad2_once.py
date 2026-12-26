"""Isolated enrollment with fixture owners and temporary fee records, no network."""
from hashlib import sha256
from io import BytesIO
from unittest import TestCase
from unittest.mock import Mock, patch

import test_testnet12_mad2_dispatch as dispatch
import test_testnet12_mad2_service_reader as reader
import test_testnet12_mad2_transport as fixture
import testnet12_mad2_once_fleet as fleet
from testnet12_mad2_payments import canonical, document

w = fleet.worker
TIP = "12"*64


class Once(TestCase):
    def setUp(self):
        self.pins = {h: dict(prior=dict(profile="30"*32, native="02"*32), preview="03"*32,
                             launcher=f"{i+1:02x}"*32,
                             release={"kaspad": "05"*32, "misaka": "06"*32, "misaka-dnsseeder": "07"*32})
                     for i, h in enumerate(fleet.HOSTS)}
        self.expected = {fleet.UNITS[h]: fixture.service(h, self.pins[h]) for h in fleet.HOSTS}
        self.sessions = {h: ["ssh", "test-"+h] for h in fleet.HOSTS}
        self.key = bytes(range(32))
        self.cfg = self.config("seat7", "owner", 2)
        self.raw = canonical(dict(tip=TIP, slot=2, message=TIP))

    def config(self, host, action, slot):
        return dict(host=host, pins=self.pins[host], action=action, slot=slot, expected=self.expected[fleet.UNITS[host]])

    def serve(self, data):
        policy = dict(route=self.cfg, binding=self.key.hex())
        out = BytesIO()
        w.serve(policy, BytesIO(data), out)
        ready, reply = out.getvalue().split(b"\n", 1)
        self.assertEqual(document(ready), dict(ready=sha256(canonical(policy)).hexdigest()))
        return reply

    def test_unopened_cancel_and_large_reply(self):
        with patch.object(w, "IntegratedReview") as review, patch.object(w.endpoint.issuer, "execute") as run:
            review.return_value.first = self.cfg["expected"]
            self.assertEqual(self.serve(b""), b"")
            run.assert_not_called()
            run.return_value = b"x"*150000
            self.assertEqual(self.serve(w.frame(self.key, self.raw)), run.return_value)
            run.assert_called_once_with("seat7", self.pins["seat7"], self.cfg["expected"], "owner",
                                        self.raw, prepared=review.return_value)

    def test_wrong_binding_slot_service_or_extra_request_never_reaches_issuer(self):
        data = w.frame(self.key, self.raw)
        with patch.object(w, "IntegratedReview") as review, patch.object(w.endpoint.issuer, "execute") as run:
            review.return_value.first = self.cfg["expected"]
            for bad in (data[:-1], data+data, w.frame(bytes(32), self.raw), data+b"x", bytes(w.endpoint.LIMIT+33),
                        w.frame(self.key, b'{"slot":3}'), w.frame(self.key, b'{"slot":true}')):
                with self.assertRaises(ValueError):
                    self.serve(bad)
            review.return_value.first = dict(self.cfg["expected"], changed=True)
            with self.assertRaises(ValueError):
                self.serve(data)
            run.assert_not_called()

    def test_assignment_routes_are_separate_and_issuer_only(self):
        for action in ("assignment", "assignment-submit"):
            w.route(**self.config("IBM", action, None))
            self.assertRaises(ValueError, w.route, **self.config("IBM", action, 0))
            self.assertRaises(ValueError, w.route, **self.config("seat7", action, None))

    def test_fixed_host_and_action(self):
        for key in (("seat7","owner",1), ("IBM","owner",False), ("Host95","issue",None),
                    ("seat5","install",None), ("IBM","ballot",None), ("IBM","review",0)):
            with self.assertRaises(ValueError):
                w.route(**self.config(*key))

    def test_no_retries_out_of_order_actions_or_new_tip(self):
        ibm = self.expected[fleet.UNITS["IBM"]]
        def attempt():
            return fleet.Attempt({k:Mock() for k in fleet.ROUTES}, self.expected)
        a = attempt()
        a.channels["IBM","review",None].send.side_effect = TimeoutError()
        with self.assertRaises(TimeoutError):
            a.invoke("IBM", ibm, "review", canonical(dict(tip=TIP)))
        with self.assertRaisesRegex(ValueError, "interrupted"):
            a.invoke("IBM", ibm, "review", canonical(dict(tip=TIP)))
        for action, req in (("issue",dict(tip=TIP)), ("owner",dict(tip=TIP,slot=0)),
                            ("install",dict(point=dict(block=TIP))), ("review",dict(tip=TIP))):
            a = attempt()
            a.invoke("IBM", ibm, "review", canonical(dict(tip=TIP)))
            with self.assertRaises(ValueError):
                a.invoke("IBM", ibm, action, canonical(req))
        for slot, tip in ((2,"33"*64),(3,TIP)):
            a = attempt()
            for h in fleet.HOSTS:
                a.invoke(h, self.expected[fleet.UNITS[h]], "review", canonical(dict(tip=TIP)))
            with self.assertRaises(ValueError):
                a.invoke("seat7",self.cfg["expected"],"owner",canonical(dict(slot=slot,tip=tip)))

    def test_failed_setup_closes_every_open_command(self):
        opened = []
        def start(session, files, cfg):
            if cfg["action"] == "owner" and cfg["slot"] == 3:
                raise TimeoutError()
            opened.append(Mock())
            return opened[-1]
        with patch.object(fleet.transport,"sources",return_value={}), patch.object(fleet,"Once",side_effect=start):
            with self.assertRaises(TimeoutError), fleet.connect("x",self.sessions,self.pins,self.expected):
                self.fail("incomplete setup")
        self.assertTrue(opened)
        for ch in opened:
            ch.close.assert_called_once()

    def test_prepared_checks_real_files_and_original_pins(self):
        r = reader.ReadService()
        self.addCleanup(r.doCleanups)
        r.setUp()
        pins = document(r.reader.config)
        check = reader.worker.inspect_service
        self.assertEqual(check(r.unit, pins, r.reference, r.reader), r.reference)
        for bad in (dict(pins,preview="11"*32), dict(pins,prior={})):
            self.assertRaises(ValueError, check, r.unit, bad, r.reference, r.reader)
        self.assertRaises(ValueError, check, r.unit, pins, dict(r.reference, changed=True), r.reader)
        r.env.write_bytes(b"")
        self.assertRaises(ValueError, check, r.unit, pins, r.reference, r.reader)

    def test_enroll_uses_all_ten_routes_with_original_order_and_one_handoff(self):
        f = dispatch.Dispatch()
        self.addCleanup(f.doCleanups)
        f.setUp()
        f.fresh()
        for u, row in f.live["serviceObservations"].items():
            row.update(self.expected[u])
        self.expected = f.live["serviceObservations"]
        def start(session, files, cfg):
            def send(raw):
                args = cfg["host"], cfg["expected"]
                if cfg["action"] == "install":
                    return f.invoke(*args, raw)
                return f.route(*args, cfg["action"], raw)
            return Mock(send=send)
        with patch.object(fleet.transport,"sources",return_value={}), patch.object(fleet,"Once",side_effect=start), \
                fleet.connect("x",self.sessions,self.pins,self.expected) as a:
            observe = Mock(return_value=f.live)
            result = dispatch.enroll.enroll(f.db, f.stage, peer=f.rpc, seats={}, observe=observe,
                                            invoke=a.invoke, install=a.install)
            self.assertEqual(observe.call_count, 9)
            self.assertTrue(result["inboxInstalled"])
            self.assertFalse(result["submissionConfirmed"] or result["acceptanceConfirmed"])
            self.assertEqual(a.done, fleet.ROUTES)
            self.assertEqual((len(f.requests),len(f.calls)), (9,1))
