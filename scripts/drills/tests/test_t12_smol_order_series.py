from pathlib import Path
import sys
import unittest
from unittest.mock import Mock

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from t12_smol_order_series import order_delta, selected_orders


class SelectedOrdersTests(unittest.TestCase):
    def check(self, blocks, rows):
        rpc = Mock()
        rpc.call.return_value = {'removedChainBlockHashes':[], 'addedChainBlockHashes':blocks,
                                 'acceptedTransactionIds':[
                                     {'acceptingBlockHash':block,'acceptedTransactionIds':ids} for block,ids in rows]}
        return selected_orders(rpc,'final','end',['buy','sell'],4)

    def test_registered_order_deltas_and_refusal(self):
        before = dict(realCash=1000, virtualCash=0, seedFloor=10, inventory=1000,
                      holders=20, minerPosition=5, retired=0, issued=1020)
        buy = dict(side='buy', terms=dict(grossSompi=101, minAtoms='86'))
        after = dict(before, realCash=1095, inventory=914, holders=106, minerPosition=91)
        self.assertEqual(order_delta(before, after, buy),
                         dict(atoms='86', grossSompi=101, netSompi=95, burnSompi=5, creatorSompi=1))
        sell = dict(side='sell', terms=dict(atoms='86', minNetSompi=90))
        sold = dict(before, realCash=1001)
        self.assertEqual(order_delta(after, sold, sell)['netSompi'], 90)
        for prior, following, order in [(before, before, buy), (after, after, sell),
                                        (after, sold, dict(side='sell', terms=dict(atoms='86', minNetSompi=91)))]:
            with self.assertRaises(ValueError):
                order_delta(prior, following, order)

    def test_orders_are_bound_to_accepting_blocks_before_end(self):
        chain, events = self.check(['a','b','end','new'],[('a',['buy']),('b',['sell']),('new',['buy'])])
        self.assertEqual(chain,['final','a','b','end'])
        self.assertEqual(events,{'buy':'a','sell':'b'})

    def test_rejects_repeated_or_late_order(self):
        with self.assertRaises(ValueError):
            self.check(['a','b','end'],[('a',['buy']),('b',['buy','sell'])])
        with self.assertRaises(ValueError):
            self.check(['a','end','new'],[('a',['buy']),('new',['sell'])])


if __name__ == '__main__':
    unittest.main()
