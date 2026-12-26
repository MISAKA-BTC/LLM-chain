import unittest
from unittest.mock import Mock, patch

import t13_selected_clocks as clocks


def sample(blue, daa, subsidy=0, algo=8):
    tip, parent = f'{blue:0128x}', f'{blue-1:0128x}'
    payload = b''.join(n.to_bytes(8, 'little') for n in (blue, subsidy)) + bytes(3)
    return dict(header=dict(hash=tip, parentsByLevel=[[parent]], daaScore=daa, timestamp=blue*120000,
                            powAlgoId=algo, blueScore=blue),
                verboseData=dict(hash=tip, selectedParentHash=parent, isChainBlock=True, isHeaderOnly=False),
                transactions=[dict(payload=payload.hex())])


def read(block):
    peer = Mock()
    peer.call.return_value = dict(block=block)
    return clocks.selected(peer, block['header']['hash'])


class SelectedClocks(unittest.TestCase):
    def test_same_daa_and_jump_neither_imply_work_nor_elapsed_time(self):
        rows = [read(sample(1, 7, 11, 6)), read(sample(2, 7)), read(sample(3, 10))]
        result = clocks.summarize(rows)
        self.assertEqual((result['selected_edges'], result['unchanged_daa_edges'], result['daa_delta']), (2, 1, 3))
        self.assertEqual(result['heartbeat_children'], 2)
        self.assertEqual(result['heartbeat_declared_subsidy'], 0)
        for key in ('schedule_elapsed_ms', 'authenticated_work', 'actual_issuance'):
            self.assertIsNone(result[key])
        with self.assertRaisesRegex(ValueError, 'disconnected'):
            clocks.summarize(rows[::2])
        with self.assertRaisesRegex(ValueError, 'regressing'):
            clocks.summarize(rows + [read(sample(4, 9))])

    def test_coinbase_must_match_selected_header(self):
        for bad in [sample(4, 10, 1), sample(4, 10, 2**63)]:
            with self.assertRaisesRegex(ValueError, 'nonzero'):
                read(bad)
        for table, key, value in [('header', 'blueScore', 5), ('verboseData', 'isChainBlock', False),
                                  ('header', 'parentsByLevel', [[]]), ('verboseData', 'isHeaderOnly', True)]:
            bad = sample(4, 10)
            bad[table][key] = value
            with self.assertRaises(ValueError):
                read(bad)

    @patch('t13_selected_clocks.WsRpc')
    def test_refuse_public_before_reading_blocks(self, client):
        client.return_value.call.return_value = dict(network='testnet-12')
        with self.assertRaisesRegex(ValueError, 'Devnet'):
            clocks.interval(1, 2)
        client.return_value.call.assert_called_once_with('getBlockDagInfo')

    @patch('t13_selected_clocks.interval')
    def test_require_two_matching_peer_views(self, interval):
        rows = [read(sample(2, 7)), read(sample(3, 7))]
        interval.side_effect = [('devnet-1', rows), ('devnet-1', rows[:1])]
        with self.assertRaisesRegex(ValueError, 'disagreement'):
            clocks.audit([1, 2], 1)
        with self.assertRaisesRegex(ValueError, 'ports'):
            clocks.audit([1, 1], 1)


if __name__ == '__main__':
    unittest.main()
