import copy
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_live_launch as launch
from paid_moe3_source import publish


def digest(n):
    return f'{n:0128x}'


def carrier(n, payload):
    return dict(version=0, lockTime=0, subnetworkId='00' * 20, gas=0, payload=payload.hex(), mass=1,
                inputs=[dict(previousOutpoint=dict(transactionId=digest(n + 100), index=0),
                             signatureScript='22', sequence=0, sigOpCount=1)],
                outputs=[dict(value=3, scriptPublicKey='03')], verboseData=dict(transactionId=digest(n)))


def block(n, txs):
    return dict(header=dict(hash=digest(n), blueScore=n, daaScore=n, hashMerkleRoot=digest(n + 1000)),
                verboseData=dict(hash=digest(n), isChainBlock=True, isHeaderOnly=False, selectedParentHash=digest(n - 1)),
                transactions=txs)


class PostRelayRecovery(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.trial = root / 'old/paid-final'
        self.trial.mkdir(parents=True)
        (self.trial.parent / 'clock').mkdir()
        self.paid = SimpleNamespace(work=root / 'new', data_root=root / 'ledgers', check=Mock(), job=dict(max_blocks=20),
                                    checkpoint=dict(state=dict(relayTrial=str(self.trial), relayReports=[str(self.trial)])))
        self.final = dict(genesis=digest(50), claim=digest(51), work=digest(52), close=digest(53), attempt='ab' * 32,
                          finalBlock=digest(1), selectedChild=digest(2), slot=0)
        self.expected = dict(genesisHash=self.final['genesis'], consensusParamsId='0f' * 32)
        self.ports = [1001, 1002, 1003]
        self.nodes = ['first', 'second', 'third']
        txs = [carrier(n, tag) for n, tag in enumerate((b'MOE3PAY1', b'MOE2REF2', b'TB1QFW01'), 10)]
        self.blocks = {digest(n): block(n, tx) for n, tx in enumerate(
            ([carrier(20, b'final')], [], [], [], txs, []), 1)}
        self.relay = dict(genesis=self.final['genesis'], consensusParamsId=self.expected['consensusParamsId'],
                          source=digest(4), awardBlock=digest(5), report=dict(type='success'), nodeIds=self.nodes,
                          ports=self.ports, submittedPort=self.ports[0], selectedAfterMs={str(p): 5 for p in self.ports})
        for index in range(3):
            meta = self.paid.data_root / f'db-{index}/testnet/datadir/meta'
            meta.mkdir(parents=True)
            (meta / 'CURRENT').touch()
        (self.paid.data_root / 'paid-freeprompt').mkdir()
        directories = launch.data_directories(self.paid)
        publish(self.trial / 'storage-at-final.json', dict(tip=digest(2), nodes=[
            dict(peer=peer, dataDirectory=d) for peer, d in zip(self.nodes, directories)]))
        self.reservation = digest(54)
        award = dict(claim=self.final['claim'], work=self.final['work'], source=digest(4), sourceParent=digest(3),
                     transactions=txs, transactionIds=[tx['verboseData']['transactionId'] for tx in txs])
        records = {'result.json': self.final, 'relay.json': self.relay,
                   'service-plan.json': dict(selectedParent=digest(3), firstDaa=3, lastDaa=12),
                   'funding-block.json': self.blocks[digest(4)], 'final-block.json': self.blocks[digest(1)],
                   'final-submitted.json': dict(packet=dict(attempt=self.final['attempt'], close=self.final['close'],
                                                           reservation=self.reservation, result=dict(claim=self.final['claim'],
                                                           work=self.final['work'], transactions=self.blocks[digest(1)]['transactions'])),
                                                transactionIds=[digest(20)]),
                   'award-packet.json': dict(result=award, attempt=self.final['attempt'], close=self.final['close'],
                                             reservation=self.reservation),
                   'award-staged.json': dict(source=award['source'], claim=award['claim'], attempt=self.final['attempt'],
                                             transactionIds=award['transactionIds'])}
        for name, data in records.items():
            publish(self.trial / name, data)
        publish(self.trial.parent / 'clock/signed-award.json', self.blocks[digest(5)])
        self.peers = [Mock() for _ in self.nodes]
        self.views = [copy.deepcopy(self.blocks) for _ in self.nodes]
        for index, peer in enumerate(self.peers):
            peer.call.side_effect = lambda method, args=None, i=index: self.rpc(i, method, args)

    def rpc(self, index, method, args):
        if method == 'getInfo':
            return dict(p2pId=self.nodes[index])
        if method == 'getPalwNodeStatus':
            return dict(self.expected, pruningImportStable=True)
        if method == 'getBlockDagInfo':
            return dict(sink=digest(6))
        if method == 'getVirtualChainFromBlock':
            self.assertEqual(args['startHash'], self.final['finalBlock'])
            return dict(addedChainBlockHashes=[digest(i) for i in range(2, 7)], removedChainBlockHashes=[], acceptedTransactionIds=[])
        if method == 'getMetrics':
            return dict(consensusMetrics=dict(nodeBodiesProcessedCount=6, nodeTransactionsProcessedCount=5),
                        storageMetrics=dict(storageSizeBytes=100))
        if method == 'getBlock':
            return dict(block=self.views[index][args['hash']])
        self.fail(f'unexpected RPC {method}')

    def recover(self):
        return launch.recover_relay(self.paid, self.peers, self.expected, self.final, self.trial)

    def test_storage_cut_requires_a_complete_cached_sample(self):
        self.paid.work.mkdir(exist_ok=True)
        sample = {}

        def first(method, args=None):
            if method == 'getMetrics':
                return dict(consensusMetrics=self.rpc(0, method, args)['consensusMetrics'], **sample)
            return self.rpc(0, method, args)

        self.peers[0].call.side_effect = first
        for missing in ({}, dict(storageMetrics=None), dict(storageMetrics={})):
            sample = missing
            with self.assertRaises(launch.StorageSampleUnavailable):
                launch.storage_cut(self.paid, self.peers, digest(6))
        sample = dict(storageMetrics=dict(storageSizeBytes=0))
        cut = launch.storage_cut(self.paid, self.peers, digest(6))
        self.assertEqual([row['managedAllocatedBytes'] for row in cut['nodes']], [0, 100, 100])

    def test_selected_award_recovered_on_three_peers(self):
        self.assertEqual(self.recover(), (digest(4), self.relay))

    def mark_header_only(self, peer, height):
        block = self.views[peer][digest(height)]
        block['verboseData']['isHeaderOnly'] = True
        block['transactions'] = []

    def test_two_pruned_peers_recover_from_selected_headers(self):
        for peer in (1, 2):
            for height in (1, 4, 5):  # Final carrier, funding source, award.
                self.mark_header_only(peer, height)
        self.assertEqual(self.recover(), (digest(4), self.relay))

    def test_pruned_header_must_preserve_entire_signed_header(self):
        self.mark_header_only(2, 5)
        self.views[2][digest(5)]['header']['hashMerkleRoot'] = digest(90)
        with self.assertRaises(ValueError):
            self.recover()

    def test_archive_must_have_each_retained_body(self):
        for height in (1, 4, 5):
            with self.subTest(height=height):
                self.views[0] = copy.deepcopy(self.blocks)
                self.mark_header_only(0, height)
                with self.assertRaisesRegex(ValueError, 'archival body unavailable'):
                    self.recover()

    def test_one_peer_changed_signed_award(self):
        self.views[2][digest(5)]['transactions'][0]['inputs'][0]['signatureScript'] = 'ff'
        with self.assertRaises(ValueError):
            self.recover()

    def test_retained_final_to_first_relay_and_refuse_changed_work(self):
        from paid_mature_checkpoint import retained_relay
        from paid_qf1_run import publication_record

        claim, work, close = (self.final[k] for k in ('claim', 'work', 'close'))
        certificate = digest(60)
        stages = {}
        for existing in ('result.json', 'final-submitted.json', 'final-block.json'):
            (self.trial / existing).unlink()
        for number, stage in enumerate(('original', 'replay', 'final')):
            selected = digest(2) if stage == 'final' else digest(70 + number)
            tip = digest(61 + number)
            state = dict(daa=number, point=tip, stateRoot=digest(65 + number), carriageSha256='aa' * 32,
                         certificate=certificate, workOwner=claim, attemptOwner=claim)
            opening = dict(execClose=close, sink=selected, point=tip, certificates=dict(execCertificate=certificate),
                           carriage=dict(parent=tip, root=state['stateRoot'], sha256=state['carriageSha256']))
            row = dict(point=tip, claim=claim, work=work, workOwner=None, attemptOwner=None)
            row.update(dict.fromkeys(('gateCertified', 'certifiedPayment', 'roundFinal', 'execCredited', 'workPaid',
                                      'execSettled', 'fundingTemplate', 'marketAward', 'replayVerified'), False))
            if stage == 'final':
                row.update(workOwner=claim, attemptOwner=claim, replayVerified=True)
                self.final['state'] = state
                publish(self.trial / 'result.json', self.final)
                publish(self.trial / 'certificates.json', opening)
            cut = dict(selectedChild=selected, opening=opening, consumers=row)
            tx = carrier(20, b'final') if stage == 'final' else carrier(80 + number, stage.encode())
            built = dict(close=close, attempt=self.final['attempt'], certificate=certificate,
                         reservation=self.reservation, result=dict(work=work, claim=claim, transactions=[tx]))
            publish(self.trial / (stage + '-submitted.json'), dict(packet=built, transactionIds=[tx['verboseData']['transactionId']]))
            publish(self.trial / (stage + '-block.json'), block(1 if stage == 'final' else 71 + number, [tx]))
            if stage == 'original':
                original = built
                continue
            journal = publication_record(stage, self.final['genesis'], close, selected, state,
                                         dict(operation=dict(stage=stage)), built, cut if stage == 'replay' else None)
            stages[stage] = self.trial / (stage + '-publication.json')
            publish(stages[stage], journal)
            publish(self.trial / ('pending-consumers.json' if stage == 'replay' else 'final-consumers.json'), cut)
            if stage == 'replay':
                publish(self.trial / 'replay-before.json', state)
        args = self.trial, self.final['genesis'], close, 0, original, stages
        self.assertEqual(retained_relay(*args), self.final)
        (self.trial / 'result.json').write_text(json.dumps(dict(self.final, work=digest(99))))
        with self.assertRaises(ValueError):
            retained_relay(*args)

    def test_saved_payments_go_directly_to_settlement(self):
        fresh = self.paid.work / 'paid-final'
        fresh.mkdir(parents=True)
        publish(fresh / 'close-submitted.json', dict(packet={'class': digest(55)}))
        publish(fresh / 'final-submitted.json', json.loads((self.trial / 'final-submitted.json').read_bytes()))
        early = dict(award=dict(source=digest(4), awardBlock=digest(5)), dataDirectories=launch.data_directories(self.paid))
        publish(self.trial / 'payment-acceptance.json', early)
        settlement = dict(selectedTip=digest(6), award=early['award'])
        with patch.object(launch, 'first_relay', side_effect=AssertionError('repeat award relay')), \
             patch.object(launch, 'paid_capture_cut', return_value=dict(tip=digest(6))), \
             patch.object(launch, 'observe', return_value=settlement) as observe:
            advance = Mock()
            result = launch.finish(self.paid, self.peers, 'reader', self.trial, self.trial, self.ports, self.expected,
                                   advance, self.final)
        observe.assert_called_once()
        self.assertEqual(observe.call_args.kwargs['early'], early)
        self.assertEqual(result, dict(source=digest(4), awardBlock=digest(5), selectedTip=digest(6)))
        self.assertEqual(json.loads((fresh / 'settlement.json').read_bytes()), settlement)

    def test_previously_started_duty_cannot_be_applied_again(self):
        self.paid.job['legacy_retirement'] = dict(model=digest(42))
        publish(self.trial / 'settlement-duty-policy.json', launch.duty_policy(self.paid))
        publish(self.trial / 'settlement-duties-started.json', {k: self.final[k] for k in ('claim', 'attempt', 'work')})
        with patch.object(launch, 'apply_retirement') as submit_duty:
            with self.assertRaisesRegex(ValueError, 'no durable completion'):
                launch.settlement_duties(self.paid, self.peers, 'reader', self.trial, self.paid.work,
                                         [self.trial], Mock(), self.final, True)
            submit_duty.assert_not_called()
