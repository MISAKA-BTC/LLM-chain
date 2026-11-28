import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_model_retirement as retirement


def h(number):
    return f'{number:0128x}'


class RetirementFundingTests(unittest.TestCase):
    def drive(self, *, wrong_close=False, extra_child=False):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        clock, config, trial = root / 'clock', root / 'config', root / 'trial'
        clock.mkdir()
        (config / 'paid').mkdir(parents=True)
        trial.mkdir()
        split = dict(id=h(10), transaction={'outputs': [dict(value=1000, scriptPublicKey='payer')] * 20})
        (config / 'paid/split.json').write_text(json.dumps(split))
        (trial / 'result.json').write_text(json.dumps(dict(genesis=h(1))))
        paid = SimpleNamespace(job=dict(max_blocks=12, fee_cap=10, legacy_retirement=dict(model=h(3), case_id=h(4), max_burn_sompi=10)),
                               work=root, check=lambda: None)
        height = 20
        requests = []
        submissions = []
        bodies = {}

        def rpc(method, args=None):
            if method == 'getBlockDagInfo':
                return dict(sink=h(height))
            self.assertEqual(method, 'submitTransaction')
            txid = h(30 + len(submissions))
            submissions.append((txid, args['transaction']))
            return dict(transactionId=txid)

        def advance(txid):
            nonlocal height
            height += 2 if extra_child and txid is None else 1
            if txid:
                _, tx = submissions[-1]
                bodies[h(height)] = dict(verboseData=dict(selectedParentHash=h(height - 1)),
                                         transactions=[dict(tx, verboseData=dict(transactionId=txid))])

        def publish(path, value):
            path.write_text(json.dumps(value))
            if not path.name.endswith('-request.json'):
                return
            requests.append(value['fee'])
            index = len(requests) - 1
            point = dict(transactionId=split['id'], index=19) if wrong_close and index == 1 else value['fee']
            tx = dict(inputs=[dict(previousOutpoint=point)], outputs=[dict(value=995 - 5 * index, scriptPublicKey='payer')],
                      payload='aa')
            signed = dict(value, id=h(30 + index), transaction=tx)
            path.with_name(path.name.replace('-request', '-packet')).write_text(json.dumps(signed))

        def state(args, peers, block, command, fields):
            opening, terminal = 21, 24 if extra_child else 23
            observed = int(block, 16)
            return None, dict(model=h(3), poolLive=observed <= terminal, quorum=True, burnedSompi=3,
                              opening=h(opening) if observed > opening else None,
                              terminal=h(terminal) if observed > terminal else None)

        def accepted(peer, start, limit, *, tip):
            chain = [h(i) for i in range(int(start, 16) + 1, int(tip, 16) + 1)]
            return dict(addedChainBlockHashes=chain, acceptedTransactionIds=[dict(acceptingBlockHash=chain[0],
                        acceptedTransactionIds=[submissions[-1][0]])])

        peers = [SimpleNamespace(call=rpc) for _ in range(3)]
        with patch.object(retirement, 'publish', publish), patch.object(retirement, 'read_state', state), \
             patch.object(retirement, 'block_read', Mock(side_effect=lambda peer, block, **kwargs: bodies[block])), \
             patch.object(retirement, 'chain_read', accepted):
            retirement.apply(paid, peers, None, config, trial, advance)
        return requests

    def test_ordinary_turn_can_advance_beyond_retirement_acceptance(self):
        requests = self.drive(extra_child=True)
        self.assertEqual(len(requests), 2)

    def test_existing_twenty_output_split_keeps_floor_seat_fee(self):
        self.assertEqual(self.drive(), [dict(transactionId=h(10), index=18), dict(transactionId=h(30), index=0)])

    def test_close_cannot_spend_verifier_input(self):
        with self.assertRaisesRegex(ValueError, 'retirement funding or fee differs'):
            self.drive(wrong_close=True)
