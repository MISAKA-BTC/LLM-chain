"""Offline correlation of IBD observers. All rows are synthetic."""
from copy import deepcopy
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_native_pq_ibd_readback import verify_rows


class IbdReadback(unittest.TestCase):
    def setUp(self):
        tip = dict(block="tip", daa=68, genesis="origin", params="params", schedule="schedule")
        change = dict(transactionId="fee", index=0)
        expected = dict(checkpoint=tip, virtualDaa=68, nativeActivation=64, carriage=dict(bytes=10),
                        treasury=[dict(amount=42)], feeOutput=change, remaining=7, feeDaa=67)
        receipts = [dict(signedHash=op) for op in ("register", "rotate")]
        state = dict(generation=1, dual=True)
        before, rows, nodes, observed = [], [], [], []
        for i in range(4):
            name = str(i)
            before.append(dict(peer=name, links=[], sink="tip" if not i else "origin"))
            rows.append(dict(peer=name, links=["0"] if i else ["1", "2", "3"], sink="tip", synced=True))
            nodes.append(dict(peer=name, virtualDaa=68, selectedDaa=68, sink="tip", genesis="origin",
                              params="params", schedule="schedule", importEpoch=0))
            storage = dict(kind="palwPrunedStorage", version=1, isArchival=i % 2 == 0, utxoIndex=True,
                           pruningPoint="origin", pruningPointDaa=0, nowDaa=68, pruningDepth=74920)
            coin = dict(scriptPublicKey="script", amount=7, isCoinbase=False, blockDaaScore=67)
            observed.append(dict(storage=storage, fence=dict(activationDaa=64, virtualDaa=68, armed=True),
                                 receipts=deepcopy(receipts), carriage=dict(bytes=10), treasury=[dict(amount=42)],
                                 change=dict(outpoint=change.copy(), address="addr", utxoEntry=coin),
                                 ownerPage=dict(entries=[], nextCursor="")))
        report = dict(checkpoint=tip.copy(), observations=observed, nodes=nodes, wallets=[state.copy() for _ in nodes])
        self.arguments = [before, rows, report, expected, state, receipts, "script", "addr", "synced"]

    def test_connected_mutations(self):
        verify_rows(*self.arguments)
        for field, value in [
                (["checkpoint", "block"], "other"), (["wallets", 3, "generation"], 0),
                (["nodes", 1, "peer"], "0"), (["nodes", 0, "importEpoch"], 1),
                (["observations", 2, "storage", "isArchival"], False),
                (["observations", 0, "fence", "armed"], False),
                (["observations", 1, "change", "outpoint", "transactionId"], "other"),
                (["observations", 1, "change", "outpoint", "index"], False),
                (["observations", 2, "change", "address"], "stranger"),
                (["observations", 3, "change", "utxoEntry", "amount"], 6),
                (["observations", 2, "carriage", "bytes"], 0),
                (["observations", 1, "receipts", 1, "signedHash"], "unrelated"),
                (["observations", 1, "treasury", 0, "amount"], 43),
                (["observations", 2, "ownerPage", "nextCursor"], "more")]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                args = deepcopy(self.arguments)
                part = args[2]
                for key in field[:-1]:
                    part = part[key]
                part[field[-1]] = value
                verify_rows(*args)

    def test_disconnected_needs_all_four_persisted_tips(self):
        args = self.arguments
        args[-1] = "disconnected"
        args[0] = args[1]
        with self.assertRaises(ValueError):
            verify_rows(*args)
        for r in args[1]:
            r["links"] = []
        verify_rows(*args)
        args[0][3]["sink"] = "origin"
        with self.assertRaises(ValueError):
            verify_rows(*args)
