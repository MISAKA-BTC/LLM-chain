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
from paid_qf1_run import publication_record, selected_publication


class PaidReplayPublicationRecovery(unittest.TestCase):
    def test_reopen_after_replay_relay_but_before_submission_receipt(self):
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
