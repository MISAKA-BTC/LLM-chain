"""Eight in-memory observers. No daemon, clock mutation, credentials or network."""
from contextlib import ExitStack
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_tb1_trial_progress as fixtures
import testnet12_tb1_trial_fleet as batch

trial = batch.progress


def transaction(index, witness='1234', tag='TB1VSP03'):
    tx = fixtures.transaction(sequence=index, witness=witness)
    tx.update(subnetworkId=batch.LIFECYCLE, payload=tag.encode().hex()+'01', mass=25)
    tx['inputs'][0]['previousOutpoint']['index'] = index
    tx['verboseData'] = dict(transactionId=batch.carrier.transaction_hash(tx, identifier=True),
                             hash=batch.carrier.transaction_hash(tx))
    return tx


def entry(index, **kwargs):
    return dict(is_orphan=False, fee=1, transaction=transaction(index, **kwargs))


class TrialFleet(TestCase):
    def setUp(self):
        self.ids = ['hub', *(f'leaf{i}' for i in range(1, 8))]
        self.enterContext(patch.object(fixtures, 'IDS', self.ids))
        self.after = dict(network='devnet-1', genesis=fixtures.GENESIS, shortCourtProfile=False,
                          consensusParamsId='params', consensusScheduleId='schedule',
                          build=dict(privateIntegrationClock=True, privateIntegrationConfig=True))
        self.synced, self.blue, self.virtual, self.daa = True, 0, 1, 0
        self.parent, self.sink, self.blocks, self.groups = None, fixtures.GENESIS, {}, {}
        self.nodes = [fixtures.Observer(self, i) for i in range(8)]
        directory = Path(self.enterContext(TemporaryDirectory()))
        self.files = [directory/f'node-{i+1}.log' for i in range(8)]
        stack = self.enterContext(ExitStack())
        for path in self.files:
            path.write_text(f'[test-clock] isolated simulated wall clock starts at {fixtures.ORIGIN}; monotonic timers remain real\n')
        self.logs = [trial.ClockLog(stack, path) for path in self.files]
        self.checks = 0
        def check():
            self.checks += 1
            if self.checks > 100:
                raise TimeoutError('fixture limit')
        self.fleet = batch.Fleet(self.nodes, self.after, self.ids, self.logs, fixtures.ORIGIN, check)
        self.store([])
        self.before = self.child([])
        for i, peer in enumerate(self.nodes):
            peer.pool = [entry(3), entry(4)][::1 if i % 2 else -1]

    def store(self, pending):
        txs = [fixtures.transaction(coinbase=True, sequence=self.blue), *deepcopy(pending)]
        for tx in txs:
            tx['verboseData']['blockHash'] = self.sink
        accepted = 'a'*128
        if self.parent:
            parent = self.blocks[self.parent]
            self.groups[self.sink] = parent['verboseData']['transactionIds'][:]
            accepted = batch.carrier.chained(parent['header']['acceptedIdMerkleRoot'], self.groups[self.sink])
        self.blocks[self.sink] = dict(
            header=dict(hash=self.sink, blueScore=self.blue, daaScore=self.daa, timestamp=fixtures.ORIGIN+self.blue,
                        powAlgoId=8, parentsByLevel=[[self.parent]], acceptedIdMerkleRoot=accepted,
                        hashMerkleRoot=batch.carrier.root(
                            [bytes.fromhex(t['verboseData']['hash']) for t in txs], batch.carrier.BODY).hex()),
            verboseData=dict(hash=self.sink, selectedParentHash=self.parent, isChainBlock=True,
                             mergeSetBluesHashes=[], mergeSetRedsHashes=[],
                             transactionIds=[tx['verboseData']['transactionId'] for tx in txs]), transactions=txs)

    def child(self, txs):
        self.blue += 1
        self.parent, self.sink = self.sink, f'{self.blue:0128x}'
        self.daa, self.virtual = self.virtual, self.virtual+1
        self.store(txs)
        return self.fleet.fleet(synced=True)

    def test_clock_needs_all_eight_and_import_epochs_remain_pinned(self):
        self.fleet.barrier(fixtures.ORIGIN)
        for path in self.files[:-1]:
            with path.open('a') as stream:
                stream.write('[private-historical-clock] requested_ms=1000010 observed_ms=1000010\n')
        with patch.object(batch.time, 'monotonic', side_effect=[0, 11]), self.assertRaisesRegex(TimeoutError, 'partial clock'):
            self.fleet.barrier(1000010)
        self.nodes[-1].epoch += 1
        with self.assertRaisesRegex(ValueError, 'import epoch'):
            self.fleet.fleet()

    def test_missing_hub_arrival_and_partial_leaf_propagation(self):
        self.nodes[0].pool.pop()
        with self.assertRaises(batch.PendingPropagation):
            self.fleet.pending(self.before)
        self.nodes[0].pool.append(entry(3))
        self.nodes[-1].pool = []
        request = self.fleet.pending(self.before)
        self.assertEqual(len(request['transactions']), 2)
        for node in self.nodes:
            node.pool = []
        self.assertIsNone(self.fleet.pending(self.before))

    def test_different_witness_has_same_id_but_is_refused(self):
        self.nodes[3].pool[0] = entry(3, witness='abcd')
        self.assertEqual(self.nodes[3].pool[0]['transaction']['verboseData']['transactionId'],
                         transaction(3)['verboseData']['transactionId'])
        with self.assertRaisesRegex(ValueError, 'different signed'):
            self.fleet.pending(self.before)

    def test_orphan_conflicts_unknown_packets_and_unexpected_peer(self):
        leaf = self.nodes[5]
        for bad in (dict(entry(3), is_orphan=True), entry(3, tag='TB1KEY02'), entry(5, tag='OTHER000')):
            with self.subTest(tag=bad['transaction']['payload']), patch.object(leaf, 'pool', [bad]), self.assertRaises(ValueError):
                self.fleet.pending(self.before)
        leaf.links.append(self.ids[4])
        with self.assertRaisesRegex(ValueError, 'unexpected network peer'):
            self.fleet.pending(self.before)

    def test_whole_batch_is_rechecked_before_and_after_acceptance(self):
        expected = {t['verboseData']['transactionId']: t['verboseData']['hash'] for t in (transaction(3), transaction(4))}
        with self.assertRaisesRegex(ValueError, 'unexpected TB1'):
            self.fleet.pending(self.before, {})
        request = self.fleet.pending(self.before, expected)
        child = self.child([transaction(4), transaction(3)])
        included = self.fleet.inclusion(self.before, child, request)
        self.assertEqual(set(included['included']), set(expected))
        first = self.fleet.receipts(self.before, child, request, child)
        self.assertEqual([r['state'] for r in first['transactions']], ['IncludedAcceptanceUnconfirmed']*2)
        accepted = self.child([])
        second = self.fleet.receipts(self.before, child, request, accepted)
        self.assertEqual([r['state'] for r in second['transactions']], ['Accepted']*2)
        for row in second['transactions']:
            self.assertEqual(row['receipt']['acceptingBlock'], accepted['sink'])
            self.assertEqual(row['receipt']['sources'], [child['sink']])
        self.groups[accepted['sink']].pop()
        with self.assertRaisesRegex(ValueError, 'commitment'):
            self.fleet.receipts(self.before, child, request, accepted)

    def test_partial_batch_does_not_authorize_resend(self):
        tx = transaction(4)
        request = self.fleet.pending(self.before, anchor=tx['verboseData']['transactionId'])
        child = self.child([tx])
        later = self.child([])
        result = self.fleet.receipts(self.before, child, request, later)
        self.assertEqual(result['notIncluded'], [transaction(3)['verboseData']['transactionId']])
        self.assertEqual({r['state'] for r in result['transactions']}, {'NotIncluded', 'Accepted'})
        self.assertFalse(result['resendAuthorized'])

    def test_unplanned_body_and_replaced_request_are_refused(self):
        request = self.fleet.pending(self.before)
        child = self.child([transaction(3), transaction(4), transaction(5)])
        with self.assertRaisesRegex(ValueError, 'unexpected or changed'):
            self.fleet.inclusion(self.before, child, request)
        with self.assertRaisesRegex(ValueError, 'different batch parent'):
            self.fleet.receipts(self.before, child, dict(request, peers=list(reversed(self.ids))), child)
