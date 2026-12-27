from copy import deepcopy
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"drills"))
from testnet12_tb1_first_miss import COMMIT, attempt_path, check_journals, DOMAIN, blob, check_registration, match, sha3_512


def h(i):
    return f"{i:0128x}"


class FirstMiss(unittest.TestCase):
    def setUp(self):
        ticket = f"{2**255:064x}"
        target = f"{2**255:066x}"
        self.worker = dict(ticketQualifiedPanel=True, slot=0, close=h(1), certificate=h(2),
                           registrationKey=h(3), point=h(4), targetHex=target,
                           result=dict(transactions=[], ticket=ticket, target=target, outcome="ticket_misses_target"))
        self.receipt = dict(parent=h(1), signedHash=h(5))
        self.guard = blob(b"MISAKA/miner/certified-registration-key/v1" + bytes.fromhex(h(3)))
        self.markers = {tx: dict(genesis=h(6), certificate=h(2), registration_tx=tx, close=h(1), slot=0)
                        for tx in (h(5), self.guard)}
        self.miss = dict(self.markers[h(5)], ticket=list(bytes.fromhex(ticket)))

    def check(self):
        match(self.worker, self.miss, self.markers, h(6), self.receipt)

    def test_slot_outcome_is_not_a_third_attempt(self):
        directory = Path("outbox")
        records = {attempt_path(directory,h(6),tx,0): marker for tx,marker in self.markers.items()}
        slot = attempt_path(directory,h(6),self.guard,0).with_suffix(".outcome.json")
        wrong = attempt_path(directory,h(6),self.receipt["signedHash"],0).with_suffix(".outcome.json")
        def check(items, source=COMMIT):
            check_journals(self.worker,self.miss,items,h(6),self.receipt,directory,source)
        check(records, "legacy")
        with self.assertRaisesRegex(ValueError,"slot outcome"):
            check(records)
        check({**records,slot:self.miss})
        for items in ({**records,slot:dict(self.miss,slot=1)}, {**records,wrong:self.miss},
                      {**records,slot:self.miss,wrong:self.miss}, {slot:self.miss}):
            with self.subTest(paths=list(items)), self.assertRaises(ValueError):
                check(items)

    def test_registration_from_a_different_job_or_target(self):
        body = bytearray(4318)
        body[64:128] = bytes.fromhex(h(7))
        body[576:640] = bytes.fromhex(h(8))
        body[832:896] = bytes.fromhex(h(9))
        body[3584:3617] = bytes.fromhex(self.worker["targetHex"])
        context = DOMAIN + body
        prefix = bytearray(637)
        prefix[:8] = b"TB1EXC01"
        prefix[562] = 1
        prefix[635:] = len(context).to_bytes(2, "big")
        payload = bytes(prefix) + context + bytes(9255)
        packet = dict(self.worker, descriptor=h(7), difficultySnapshot=h(9),
                      registrationKey=sha3_512(b"MISAKA/private/FOW1/reg-key/v1"+context).hexdigest())
        check_registration(packet, h(8), payload)
        with self.assertRaises(ValueError):
            check_registration(packet, h(10), payload)
        for key in ("descriptor", "registrationKey", "difficultySnapshot", "targetHex"):
            with self.subTest(key=key), self.assertRaises(ValueError):
                check_registration(dict(packet, **{key: "0"*len(packet[key])}), h(8), payload)

    def test_boundary_is_miss(self):
        self.check()

    def test_qualifying_ticket_is_not_miss(self):
        self.worker["result"]["ticket"] = f"{2**255-1:064x}"
        self.miss["ticket"] = list(bytes.fromhex(self.worker["result"]["ticket"]))
        with self.assertRaises(ValueError):
            self.check()

    def test_both_guards_match(self):
        for key in (self.guard, h(5)):
            marker = self.markers.pop(key)
            with self.assertRaises(ValueError):
                self.check()
            self.markers[key] = dict(marker, certificate=h(8))
            with self.assertRaises(ValueError):
                self.check()
            self.markers[key] = marker

    def test_mixed_or_ambiguous_attempt(self):
        for row, name, value in ((self.miss, "ticket", [0]*32), (self.miss, "genesis", h(3)),
                                 (self.worker, "slot", False), (self.receipt, "parent", h(4)),
                                 (self.worker["result"], "transactions", [h(1)]),
                                 (self.worker["result"], "outcome", "original_included")):
            with self.subTest(name=name):
                previous = deepcopy(row[name])
                row[name] = value
                with self.assertRaises(ValueError):
                    self.check()
                row[name] = previous

    def test_no_target_substitution(self):
        self.worker["targetHex"] = self.worker["result"]["target"] = f"{1:066x}"
        with self.assertRaises(ValueError):
            self.check()
