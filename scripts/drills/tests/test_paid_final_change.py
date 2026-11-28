from copy import deepcopy
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_legacy_duty as duty
from rfc12_acceptance_observe import ACCEPTANCE_READS_METHOD


def h(n):
    return f'{n:0128x}'


class PaidFinalChange(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.config = self.root / 'config'
        (self.config / 'paid').mkdir(parents=True)
        self.paid = SimpleNamespace(job=dict(fee_cap=50), check=Mock())
        self.claim, self.work, self.split_id, self.final, self.tip = (h(n) for n in range(1, 6))
        self.script = '0000aabb'
        self.split = dict(id=self.split_id, transaction=dict(outputs=[dict(value=10000, scriptPublicKey=self.script)
                                                                     for _ in range(14)]))
        self.ids = [h(i) for i in range(11, 14)]
        self.signed = []
        self.seen = []
        for index, txid in enumerate(self.ids, start=11):
            tx = dict(version=0, subnetworkId='00'*20, gas=0, mass=1, lockTime=0, payload=f'{index:02x}',
                      inputs=[dict(previousOutpoint=dict(transactionId=self.split_id, index=index),
                                   signatureScript='ab', sequence=0, sigOpCount=1)],
                      outputs=[dict(value=10000-index, scriptPublicKey=self.script)])
            self.signed.append(tx)
            self.seen.append(dict(deepcopy(tx), verboseData=dict(transactionId=txid)))
        self.block = dict(header=dict(hash=self.final, daaScore=555),
                          verboseData=dict(hash=self.final, isHeaderOnly=False, isChainBlock=True),
                          transactions=self.seen)
        self.records = {
            'final-submitted.json': dict(packet=dict(result=dict(claim=self.claim, work=self.work,
                                                                 transactions=self.signed)), transactionIds=self.ids),
            'final-block.json': self.block,
            'result.json': dict(finalBlock=self.final, claim=self.claim, work=self.work),
        }
        self.write_records()
        self.live_block = deepcopy(self.block)
        self.peers = [Mock() for _ in range(3)]
        self.requested_index = 12
        self.utxos = [dict(present=True, amount=9988, scriptVersion=0, scriptHex='aabb',
                           isCoinbase=False, blockDaaScore=555) for _ in self.peers]
        self.sinks = [self.tip]*3
        for i, peer in enumerate(self.peers):
            peer.call.side_effect = lambda method, params=None, i=i: self.rpc(i, method, params)

    def write_records(self):
        (self.config / 'paid/split.json').write_text(json.dumps(self.split))
        for name, record in self.records.items():
            (self.root / name).write_text(json.dumps(record))

    def rpc(self, i, method, params):
        if method == 'getBlockDagInfo':
            return dict(sink=self.sinks[i])
        if method == 'getBlock':
            self.assertEqual((i, params), (0, dict(hash=self.final, includeTransactions=True)))
            return dict(block=self.live_block)
        self.assertEqual(method, ACCEPTANCE_READS_METHOD)
        point = self.ids[self.requested_index - 11] + ':0'
        self.assertEqual(params, dict(outpoints=[point], reserveBlocks=[]))
        return dict(available=True, reserveBalances=[], sink=self.sinks[i], virtualDaa=600,
                    outpoints=[dict(self.utxos[i], outpoint=point)])

    def resolve(self, request, index=12):
        duty.resolve_final_change(self.paid, self.peers, self.config, self.root, self.claim, index, request)

    def test_current_change_from_signed_final_on_three_peers(self):
        request = {}
        self.resolve(request)
        self.assertEqual(request['fee_point'], dict(transactionId=self.ids[1], index=0))
        self.assertEqual(request['fee_entry'], self.signed[1]['outputs'][0])
        self.assertEqual(request['fee_daa'], 555)
        self.assertEqual(request['fee_cap'], 50)
        self.assertEqual(request['fee_card'], 4)
        for peer in self.peers:
            self.assertEqual(sum(call.args[0] == ACCEPTANCE_READS_METHOD for call in peer.call.call_args_list), 1)

    def test_first_and_last_allocations_preserve_lower_explicit_cap(self):
        for index in (11, 13):
            self.requested_index = index
            for entry in self.utxos:
                entry['amount'] = 10000 - index
            request = dict(fee_cap=20)
            self.resolve(request, index)
            self.assertEqual(request['fee_point'], dict(transactionId=self.ids[index - 11], index=0))
            self.assertEqual(request['fee_cap'], 20)

    def test_other_peer_spent_or_changed_the_utxo(self):
        original = self.utxos[2]
        for field, different in [('present', False), ('amount', 999), ('scriptHex', 'bbcc'),
                                 ('blockDaaScore', 556), ('isCoinbase', True)]:
            self.utxos[2] = dict(original, **{field: different})
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.resolve({})

    def test_reject_even_an_unrequested_changed_final_carrier(self):
        self.seen[0]['inputs'][0]['signatureScript'] = 'cd'
        self.write_records()
        with self.assertRaises(ValueError):
            self.resolve({})
        self.seen[0]['inputs'][0]['signatureScript'] = 'ab'
        self.write_records()
        self.live_block['transactions'][2]['inputs'][0]['signatureScript'] = 'de'
        with self.assertRaises(ValueError):
            self.resolve({})

    def test_reject_inconsistent_tip_or_stale_final(self):
        self.sinks[1] = h(67)
        with self.assertRaises(ValueError):
            self.resolve({})
        self.sinks[1] = self.tip
        self.live_block['verboseData']['isChainBlock'] = False
        with self.assertRaises(ValueError):
            self.resolve({})

    def test_no_conflicting_funding_or_unauthorized_fee_cap(self):
        for request in [dict(fee_card=0), dict(fee_point={}), dict(fee_entry={}), dict(fee_daa=555),
                        dict(fee_cap=0), dict(fee_cap=51)]:
            with self.subTest(request=request), self.assertRaises(ValueError):
                self.resolve(request)
        for index in [10, 14, True]:
            with self.subTest(index=index), self.assertRaises(ValueError):
                self.resolve({}, index)

    def test_duplicate_final_change_rejected_before_any_submission(self):
        phase = 'before_settlement_observation'
        self.paid.job['legacy_duties'] = [dict(name=name, phase=phase, request=dict(stage=dict(type='attest')),
                                               final_change=12) for name in ('first', 'second')]
        with patch.object(duty, 'run') as submit:
            with self.assertRaises(ValueError):
                duty.run_configured(self.paid, self.peers, self.root, self.config, self.root, None, phase, self.claim)
            submit.assert_not_called()
