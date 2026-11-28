import copy
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_mature_checkpoint import retained_publications
from paid_moe3_source import publish
from paid_qf1_run import publication_record, publish_carriers, selected_publication


class PaidReplayPublicationRecovery(unittest.TestCase):
    def replay_fixture(self):
        genesis, close, parent, tip, child, claim, certificate, txid, fee = (
            f'{n:0128x}' for n in range(1, 10)
        )
        attempt = 'a1' * 32
        original = dict(attempt=attempt, close=close, result=dict(claim=claim))
        signed = dict(version=0, lockTime=0, subnetworkId='00' * 20, gas=0, payload='aabb', mass=1,
                      inputs=[dict(previousOutpoint=dict(transactionId=fee, index=1),
                                   signatureScript='22', sequence=0, sigOpCount=1)],
                      outputs=[dict(value=3, scriptPublicKey='03')])
        signed_packet = dict(close=close, certificate=certificate, attempt=attempt,
                             result=dict(claim=claim, transactions=[signed]))
        audit = dict(point=parent, daa=301000, draw=[1], drawDeadline=301100, approval=None,
                     replayVerified=False, certificate=certificate)
        pending = dict(selectedChild=tip, opening=dict(sink=tip, point=parent, execClose=close),
                       consumers=dict(point=parent, claim=claim, replayVerified=False))
        request = dict(slot=0, operation=dict(stage='replay'))
        return genesis, close, tip, child, txid, original, audit, request, signed_packet, pending

    def test_reopen_after_replay_relay_but_before_submission_receipt(self):
        genesis, close, tip, child, txid, original, audit, request, signed_packet, pending = self.replay_fixture()
        signed = signed_packet['result']['transactions'][0]
        with tempfile.TemporaryDirectory() as tmp:
            trial = Path(tmp)
            publish(trial / 'publication-version.json', dict(version=1, genesis=genesis, close=close))
            record = publication_record('replay', genesis, close, tip, audit, request, signed_packet, pending)
            publish(trial / 'replay-publication.json', record)
            recovered = retained_publications(trial, genesis, close, original)
            self.assertEqual(set(recovered), {'replay'})
            journal = json.loads(Path(recovered['replay']).read_text())
            self.assertEqual(journal['pendingConsumers'], pending)

            observed = dict(copy.deepcopy(signed), verboseData=dict(transactionId=txid))
            block = dict(header=dict(hash=child), verboseData=dict(hash=child, isHeaderOnly=False),
                         transactions=[observed])

            def rpc(method, args):
                if method == 'getVirtualChainFromBlock':
                    self.assertEqual(args['startHash'], tip)
                    return dict(addedChainBlockHashes=[child], removedChainBlockHashes=[], acceptedTransactionIds=[])
                self.assertEqual(method, 'getBlock')
                self.assertEqual(args, dict(hash=child, includeTransactions=True))
                return dict(block=block)

            peers = [Mock() for _ in range(3)]
            for peer in peers:
                peer.call.side_effect = rpc
            selected = selected_publication(peers, journal, child, 1, lambda: None)
            self.assertEqual(selected, (child, block, [txid]))
            self.assertFalse((trial / 'replay-submitted.json').exists())
            with self.assertRaises(ValueError):
                retained_publications(trial, genesis, close, dict(original, attempt='b2' * 32))

            observed['inputs'][0]['signatureScript'] = '33'
            with self.assertRaisesRegex(ValueError, 'fee input spent by a different transaction'):
                selected_publication(peers, journal, child, 1, lambda: None)

    def test_recovered_final_reuses_local_carrier_and_relays_remote_only_carrier(self):
        genesis, close, tip, child, txid, original, audit, request, replay, pending = self.replay_fixture()
        final = copy.deepcopy(replay)
        first = final['result']['transactions'][0]
        first['inputs'][0]['previousOutpoint']['transactionId'] = '55' * 64
        second = copy.deepcopy(first)
        second['inputs'][0]['previousOutpoint']['index'] += 1
        final['result'].update(work='77' * 64, transactions=[first, second])
        final_tip = '66' * 64
        final_audit = dict(audit, point=child, replayVerified=True, daa=audit['drawDeadline'])
        observed = [dict(copy.deepcopy(tx), verboseData=dict(transactionId=tid))
                    for tx, tid in zip([first, second], [txid, '88' * 64])]
        with tempfile.TemporaryDirectory() as temp:
            trial = Path(temp)
            publish(trial / 'publication-version.json', dict(version=1, genesis=genesis, close=close))
            publish(trial / 'replay-publication.json',
                    publication_record('replay', genesis, close, tip, audit, request, replay, pending))
            publish(trial / 'final-publication.json',
                    publication_record('final', genesis, close, final_tip, final_audit,
                                       dict(slot=0, operation=dict(stage='final')), final))
            stages = retained_publications(trial, genesis, close, original)
            journal = json.loads(Path(stages['final']).read_text())
            self.assertEqual(journal['packet']['result']['work'], final['result']['work'])
            txs = journal['packet']['result']['transactions']
            peers = [Mock() for _ in range(3)]
            pools = [[observed[0]], [observed[1]], []]
            sent = []

            def rpc(index, method, args):
                if method == 'getMempoolEntries':
                    return dict(mempoolEntries=[dict(transaction=row) for row in pools[index]])
                self.assertEqual((index, method, args), (0, 'submitTransaction', dict(transaction=second, allowOrphan=False)))
                sent.append(args)
                return observed[1]['verboseData']

            for index, peer in enumerate(peers):
                peer.call.side_effect = lambda method, args, index=index: rpc(index, method, args)
            # A conflicting partial copy at the last peer stops all submissions.
            conflict = copy.deepcopy(observed[1])
            conflict['inputs'][0]['signatureScript'] = '44'
            pools[2].append(conflict)
            with self.assertRaisesRegex(ValueError, 'fee input spent by a different transaction'):
                publish_carriers(peers[0], txs, journal_peers=peers)
            self.assertEqual(sent, [])
            pools[2].clear()
            expected_ids = [row['verboseData']['transactionId'] for row in observed]
            self.assertEqual(publish_carriers(peers[0], txs, journal_peers=peers), expected_ids)
            self.assertEqual(len(sent), 1)

            # On the next reopen both exact Final carriers are already selected.
            carrying = '99' * 64
            block = dict(header=dict(hash=carrying), verboseData=dict(hash=carrying, isHeaderOnly=False),
                         transactions=observed)
            def selected_rpc(method, args):
                if method == 'getVirtualChainFromBlock':
                    self.assertEqual(args['startHash'], final_tip)
                    return dict(addedChainBlockHashes=[carrying], removedChainBlockHashes=[], acceptedTransactionIds=[])
                self.assertEqual((method, args), ('getBlock', dict(hash=carrying, includeTransactions=True)))
                return dict(block=block)
            for peer in peers:
                peer.call.side_effect = selected_rpc
            self.assertEqual(selected_publication(peers, journal, carrying, 1, lambda: None),
                             (carrying, block, expected_ids))
