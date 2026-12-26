"""Selection, acceptance ordering and fee transition without a live connection."""
from copy import deepcopy
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_native_pq_account_reorg as fork


def h(n):
    return f"{n:0128x}"


def extend(point, count, offset, payments=False):
    result = [point]
    for i in range(count):
        parent = result[-1]
        score = parent["blue"]+1
        result.append(dict(sink=h(offset+i), parent=parent["sink"], parents=[parent["sink"]], algo=8,
                           blue=score, daa=parent["virtual"], virtual=score//2,
                           transactions=2 if payments and i in (0, 3) else 1))
    return result


class Switch(unittest.TestCase):
    def setUp(self):
        parent = dict(blue=127, daa=63, virtual=63, sink=h(127))
        self.empty = extend(parent, 4, 1000)
        self.common = extend(parent, 4, 128)
        self.paid = extend(self.common[-1], 6, 132, True)
        self.paths = fork.divergence(self.empty, self.common, self.paid)

    def test_suffixes(self):
        self.assertEqual(self.paths["removed"], list(map(h, range(1003, 999, -1))))
        self.assertEqual(self.paths["added"], list(map(h, range(128, 138))))
        for branch in [self.common, self.empty[:-1], extend(dict(self.empty[0], sink=h(5)), 4, 1000)]:
            with self.assertRaises(ValueError):
                fork.divergence(branch, self.common, self.paid)
        self.empty[3]["transactions"] = 2
        with self.assertRaises(ValueError):
            fork.divergence(self.empty, self.common, self.paid)

    def test_receipts(self):
        groups = [dict(acceptingBlockHash=h(n), acceptedTransactionIds=[h(n+10)]) for n in range(128, 138)]
        page = dict(removedChainBlockHashes=self.paths["removed"], addedChainBlockHashes=self.paths["added"],
                    acceptedTransactionIds=groups)
        receipts = [dict(acceptingBlock=h(n), transactionId=h(n+10)) for n in (133, 136)]
        fork.check_switch(page, self.paths, receipts)
        for k in page:
            with self.assertRaises(ValueError):
                fork.check_switch(dict(page, **{k:page[k][::-1]}), self.paths, receipts)
        for n in (0, 1, 2):
            bad = deepcopy(page)
            bad["acceptedTransactionIds"][5]["acceptedTransactionIds"] = [h(143)]*n
            if n == 1:
                bad["acceptedTransactionIds"][6]["acceptedTransactionIds"].append(h(143))
            with self.assertRaises(ValueError):
                fork.check_switch(bad, self.paths, receipts)

    def test_accepted_root_chain(self):
        path = [dict(root=h(1))]
        groups = []
        for i in (2, 3):
            root = fork.progress.carrier.chained(path[-1]["root"], [h(i+10)])
            path.append(dict(block=h(i), root=root, daa=i))
            groups.append(dict(acceptingBlockHash=h(i), acceptedTransactionIds=[h(i+10)]))
        receipt = dict(acceptingBlock=h(3), acceptedRoot=root, acceptingDaa=3)
        page = dict(acceptedTransactionIds=groups)
        fork.check_roots(page, path, [receipt])
        with self.assertRaises(ValueError):
            fork.check_roots(page, path, [dict(receipt, acceptedRoot=h(8))])
        groups[0]["acceptedTransactionIds"].append(h(22))
        with self.assertRaises(ValueError):
            fork.check_roots(page, path, [receipt])

    def test_coin_spent_once(self):
        names = ["premine:41", "register:0", "rotate:0"]
        for paid in (False, True):
            point = (self.paid if paid else self.empty)[-1]
            rows = [dict(outpoint=name, present=False) for name in names]
            rows[2 if paid else 0].update(present=True, amount=7 if paid else fork.FLOAT, blockDaaScore=67 if paid else 0,
                                         isCoinbase=False, scriptVersion=0, scriptHex="ab")
            page = dict(outpoints=rows, available=True, sink=point["sink"], virtualDaa=point["virtual"], reserveBalances=[])
            args = (point, names, paid, "0000ab", dict(remaining=7, feeDaa=67))
            fork.check_fee(page, *args)
            for index in range(3):
                bad = deepcopy(page)
                bad["outpoints"][index]["present"] = not rows[index]["present"]
                with self.assertRaises(ValueError):
                    fork.check_fee(bad, *args)
