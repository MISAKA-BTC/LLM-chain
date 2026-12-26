"""Negative cases for offline account observations. No RPC or wallet files."""
from copy import deepcopy
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_native_pq_account_readback as audit


class Timeline(unittest.TestCase):
    def setUp(self):
        self.events = []
        stamp = 10
        for i in range(7):
            if i == 1:
                stamp += audit.progress.HEARTBEAT_INTERVAL_MS
                self.events.append(dict(whenNs=10**15, requestedMs=stamp, clockAcknowledged=4,
                                        virtualDaa=66, permittedParent="1"*128))
            parent = str(i)*128
            point = dict(blue=131+i, daa=65+i, virtual=66+i, parent=parent, parents=[parent],
                         parentRoot="a"*128, algo=8, sink=str(i+1)*128, transactions=2 if i in (1, 4) else 1)
            fence = dict(virtualDaa=66+i, activationDaa=64, armed=True)
            self.events.append(dict(whenNs=10**15, requestedMs=stamp, point=point, fences=[fence]*4, importEpochs=[0]*4))
            if i in (2, 5):
                receipt = dict(sources=[parent], parent=parent, acceptingBlock=point["sink"],
                               acceptingDaa=point["daa"], acceptedCount=2, acceptedRoot="b"*128)
                self.events.append(dict(whenNs=10**15, requestedMs=stamp, receipt=receipt))
        self.events.append(dict(whenNs=10**15, requestedMs=stamp, stoppedAt=point, privateClock=True,
                                publicMeasurement=False))

    def check(self, events):
        return audit.timeline(events, 10, 10, 64)

    def test_two_carriers(self):
        points, receipts, ticks, repairs = self.check(self.events)
        self.assertEqual(repairs, {})
        self.assertEqual((len(points), len(receipts), ticks), (7, 2, 1))

    def test_missing_or_surplus_rows(self):
        for index, row in enumerate(self.events):
            with self.subTest(index=index):
                head, tail = self.events[:index], self.events[index+1:]
                with self.assertRaises(ValueError):
                    self.check(head+tail)
                with self.assertRaises(ValueError):
                    self.check(head+[row, row]+tail)

    def test_wrong_epoch_fence_or_receipt(self):
        for idx, extra in [(0, dict(importEpochs=[False]*4)), (0, dict(fences=[])),
                           (1, dict(clockAcknowledged=3)), (1, dict(permittedParent="2"*128)),
                           (2, dict(receipt={})), (8, dict(receipt=self.events[4]["receipt"])),
                           (-1, dict(publicMeasurement=True))]:
            with self.subTest(idx=idx, fields=list(extra)), self.assertRaises(ValueError):
                events = deepcopy(self.events)
                events[idx].update(extra)
                self.check(events)

    def test_repair_needs_a_selected_coinbase_child_and_one_intent(self):
        peers = ["hub", "first", "second", "third"]
        def repair(index, child):
            parent = self.events[index-1]["point"]
            attempt = dict(action="relay", genesis="scope", parent=parent, observed=child,
                           hub=peers[0], leaf=peers[1])
            return dict(startupAttempt=attempt, whenNs=10**15, requestedMs=self.events[index]["requestedMs"])

        def check(index, extra):
            return audit.timeline(self.events[:index]+extra+self.events[index:], 10, 10, 64,
                                  peers=peers, genesis="scope")
        event = repair(3, self.events[3]["point"])
        repairs = check(3, [event])[-1]
        self.assertEqual(list(repairs.values()), [event["startupAttempt"]])
        with self.assertRaises(ValueError):
            check(3, [event]*2)
        with self.assertRaises(ValueError):
            check(3, [repair(3, self.events[2]["point"])])
        with self.assertRaises(ValueError):
            check(6, [repair(6, self.events[6]["point"])])

    def test_successor_key_and_policy(self):
        keys = [b"x"*2656, b"y"*2656]
        owner = "a"*128
        wire = b"LMCAUTH1\x01"+bytes.fromhex(owner)+b"\x01"+keys[0]+bytes(34419)+keys[1]+bytes(34419)
        self.assertTrue(audit.management(1, keys, owner, wire)["require_both_for_spend"])
        for bad in [wire[:73]+b"\x00"+wire[74:], wire[:-1], wire.replace(keys[1], keys[0])]:
            with self.assertRaises(ValueError):
                audit.management(1, keys, owner, bad)


class WorkerOutputs(unittest.TestCase):
    def test_fees_round_each_validator_share_before_subtraction(self):
        def output(txid, value, daa):
            return dict(outpoint=dict(transactionId=txid*128, index=0), address="treasury",
                        utxoEntry=dict(isCoinbase=True, amount=value, blockDaaScore=daa, scriptPublicKey="owner"))
        original = output("9", 9, 0)
        first, second = output("1", 622688, 66), output("a", 1039781, 68)
        prior = audit.worker_change([first, original], [original], [], 691875, 66)
        self.assertEqual(prior, [first])
        self.assertEqual(audit.worker_change([first, original, second], [original], prior, 1155312, 68), [first, second])
        for wrong in ([first, first], [second], [first, output("a", 1039780, 68)],
                      [first, output("a", 1039781, 67)], [first, dict(second, address="other")]):
            with self.subTest(rows=wrong), self.assertRaises(ValueError):
                audit.worker_change([original]+wrong, [original], prior, 1155312, 68)
