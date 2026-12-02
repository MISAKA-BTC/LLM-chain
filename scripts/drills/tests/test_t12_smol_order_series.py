from pathlib import Path
import sys
import unittest
from unittest.mock import Mock

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from t12_smol_order_series import selected_orders


class SelectedOrdersTests(unittest.TestCase):
    def check(self, blocks, rows):
        rpc = Mock()
        rpc.call.return_value = {'removedChainBlockHashes':[], 'addedChainBlockHashes':blocks,
                                 'acceptedTransactionIds':[
                                     {'acceptingBlockHash':block,'acceptedTransactionIds':ids} for block,ids in rows]}
        return selected_orders(rpc,'final','end',['buy','sell'],4)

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
