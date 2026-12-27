"""Offline fixtures only. No node processes, PoW, network or credentials."""
from contextlib import ExitStack
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import testnet12_tb1_trial_progress as trial


GENESIS = '1'*128
ORIGIN = 1_000_000
IDS = ['hub', 'leaf1', 'leaf2', 'leaf3']
ROLE_PAYLOAD = (b'TB1KEY02' + bytes(64 * 3 + 68 + 1 + 2592 + 3 * 64 + 2 * 4627 + 3 * (2592 + 4627))).hex()
READY_PAYLOAD = (b'TB1RDY03' + (64).to_bytes(4, 'big') + bytes(200 + 4627)).hex()


def save(path, value):
    path.write_bytes(trial.canonical(value))
    path.chmod(0o600)


def transaction(*, coinbase=False, sequence=3, witness='1234'):
    tx = dict(version=0, inputs=[] if coinbase else [
        dict(previousOutpoint=dict(transactionId='3'*128, index=1), signatureScript=witness,
             sigOpCount=1, sequence=sequence)], outputs=[dict(value=20, scriptPublicKey='0002ac')],
        lockTime=0, subnetworkId=('01' if coinbase else '00')+'00'*19, gas=0,
        payload=f'{sequence:02x}', mass=0)
    tx['verboseData'] = dict(transactionId=trial.carrier.transaction_hash(tx, identifier=True),
                             hash=trial.carrier.transaction_hash(tx))
    return tx


class Observer:
    def __init__(self, session, i):
        self.session, self.i, self.epoch = session, i, 1
        self.links = IDS[1:] if not i else IDS[:1]
        self.network = 'devnet-1'
        self.pool = []

    def close(self):
        pass

    def call(self, method, params=None):
        s = self.session
        sink = s.sink
        if method == 'getInfo':
            return dict(p2pId=IDS[self.i], isSynced=s.synced and sink != GENESIS, isUtxoIndexed=True)
        if method == 'getPalwNodeStatus':
            return dict(genesisHash=GENESIS, consensusParamsId='params', consensusScheduleId='schedule',
                        importSessionAvailable=True, pruningImportStable=True, importSessionPhase='idle',
                        importSessionEpoch=self.epoch)
        if method == 'getConnectedPeerInfo':
            return dict(peerInfo=[dict(id=key) for key in self.links])
        if method == 'getBlockDagInfo':
            return dict(network=self.network, sink=sink, virtualParentHashes=[sink], virtualDaaScore=s.virtual)
        if method == 'getMempoolEntries':
            assert params == dict(includeOrphanPool=True, filterTransactionPool=False)
            return dict(mempoolEntries=self.pool)
        if method == 'getBlock':
            return dict(block=s.blocks[params['hash']])
        if method == 'getVirtualChainFromBlock':
            chain = list(s.blocks)
            added = chain[chain.index(params['startHash'])+1:]
            return dict(removedChainBlockHashes=[], addedChainBlockHashes=added,
                        acceptedTransactionIds=[dict(acceptingBlockHash=h, acceptedTransactionIds=s.groups[h])
                                                for h in added])
        if method == 'getPalwStateCarriage':
            assert params['blockHash'] == sink
            return dict(available=True, totalBytes=20, offset=0, stateRoot='e'*128,
                        header=dict(hash=sink), parentHeader=dict(hash=s.parent))
        raise AssertionError(method)


class ProgressTests(unittest.TestCase):
    def setUp(self):
        stack = self.enterContext(ExitStack())
        self.root = Path(stack.enter_context(TemporaryDirectory())).resolve()
        self.directory = self.root/'run'
        self.directory.mkdir(mode=0o700)
        self.permit = self.directory/'heartbeat-permit.json'
        self.clock = self.directory/'clock'
        self.stamp, self.now, self.ns = ORIGIN, 0, 0
        self.daa, self.virtual, self.blue = 0, 0, 0
        self.parent, self.sink = None, GENESIS
        self.synced = self.mining = True
        self.ack = 4
        self.wrong_journal = self.journal_only = False
        self.blocks, self.groups = {}, {}
        self.pending_tx = None
        self.store_block()
        self.peers = [Observer(self, i) for i in range(4)]
        self.connected = dict(originMs=ORIGIN, heartbeatNode=0, genesis=GENESIS, peers=IDS, pids=[1, 2, 3, 4],
                              ports=[[41000+10*i+j for j in range(5)] for i in range(4)])
        save(self.root/'connected.json', self.connected)
        save(self.clock, dict(version=1, timestampMs=ORIGIN, genesis=GENESIS))
        for i in range(1, 5):
            save(self.directory/f'node-{i}.json', dict(pid=i, argv=[str(i)]))
            (self.directory/f'node-{i}.log').write_text(
                f'[test-clock] isolated simulated wall clock starts at {ORIGIN}; monotonic timers remain real\n')
        stack.enter_context(patch.object(trial, 'time', self))

    def load_session(self, root):
        cfg = dict(ports=self.connected['ports'], build=dict(commit='c'*40))
        return cfg, None, dict(network='devnet-1', genesis=GENESIS, build=dict(privateIntegrationClock=True),
                               tb1Generation=dict(id='rules'),
                               consensusParamsId='params', consensusScheduleId='schedule')

    def launch_settings(self, root, cfg, i, origin):
        return [str(i+1)], {}

    def space(self, root):
        self.assertEqual(root, self.root)

    def peer(self, cfg, i):
        return self.peers[i]

    def monotonic(self):
        return self.now

    def time_ns(self):
        self.ns += 1
        return int((self.now+1100)*1_000_000_000)+self.ns

    def sleep(self, seconds):
        self.now += seconds
        nxt = trial.document(self.clock)['timestampMs']
        if nxt == self.stamp:
            return
        self.assertEqual(nxt, self.stamp + 120_000)
        if self.pending_tx and trial.is_ready(self.pending_tx):
            row = dict(transactionId=self.txid, signedHash=self.pending_tx['verboseData']['hash'])
            self.assertEqual(trial.document(self.permit), dict(readyBatchSink=self.sink, daa=self.virtual,
                                                              transactionId=self.txid, readyBatch=[row]))
        elif self.pending_tx and trial.is_role_key(self.pending_tx):
            row = dict(transactionId=self.txid, signedHash=self.pending_tx['verboseData']['hash'])
            self.assertEqual(trial.document(self.permit), dict(roleKeyChoiceSink=self.sink, daa=self.virtual,
                                                              roleKeys=[row]))
        elif self.pending_tx:
            self.assertEqual(trial.document(self.permit), dict(sink=self.sink, daa=self.virtual, transactionId=self.txid))
        else:
            self.assertEqual(trial.document(self.permit), dict(coinbaseOnlySink=self.sink, daa=self.virtual))
        self.stamp = nxt
        for i in range(1, self.ack+1):
            with (self.directory/f'node-{i}.log').open('a') as stream:
                stream.write(f'[private-historical-clock] requested_ms={nxt} observed_ms={nxt}\n')
        if self.journal_only:
            journal = self.permit.with_suffix('.submitted-child')
            journal.write_bytes(bytes.fromhex(self.sink+'a'*128))
            journal.chmod(0o600)
        if self.mining:
            self.blue += 1
            self.parent, self.sink = self.sink, f'{self.blue+1:0128x}'
            self.daa, self.virtual = self.virtual, self.virtual+1
            self.store_block()
            journal = self.permit.with_suffix('.submitted-child')
            journal.write_bytes(bytes.fromhex(self.parent+(GENESIS if self.wrong_journal else self.sink)))
            journal.chmod(0o600)

    def store_block(self):
        txs = [transaction(coinbase=True, sequence=self.blue)]
        if self.pending_tx:
            txs.append(deepcopy(self.pending_tx))
            self.pending_tx = None
        for tx in txs:
            tx['verboseData']['blockHash'] = self.sink
        root = trial.carrier.root([bytes.fromhex(tx['verboseData']['hash']) for tx in txs], trial.carrier.BODY).hex()
        accepted = 'a'*128
        if self.parent:
            parent = self.blocks[self.parent]
            self.groups[self.sink] = parent['verboseData']['transactionIds'][:]
            accepted = trial.carrier.chained(parent['header']['acceptedIdMerkleRoot'], self.groups[self.sink])
        self.blocks[self.sink] = dict(
            header=dict(hash=self.sink, blueScore=self.blue, daaScore=self.daa, timestamp=ORIGIN+self.blue,
                        powAlgoId=8, parentsByLevel=[[self.parent]], hashMerkleRoot=root, acceptedIdMerkleRoot=accepted),
            verboseData=dict(hash=self.sink, selectedParentHash=self.parent, isChainBlock=True,
                             mergeSetBluesHashes=[], mergeSetRedsHashes=[],
                             transactionIds=[tx['verboseData']['transactionId'] for tx in txs]),
            transactions=txs)

    def submitted(self):
        self.advance()
        self.origin_parent, self.candidate = self.sink, self.virtual
        self.pending_tx = transaction()
        self.txid = self.pending_tx['verboseData']['transactionId']
        for peer in self.peers:
            peer.pool = [dict(fee=1, is_orphan=False, transaction=deepcopy(self.pending_tx))]

    def carry(self, steps=1, **options):
        with ExitStack() as stack:
            runner = trial.Progress(self, self.root, stack, 20)
            return runner.transaction(self.origin_parent, self.candidate, self.txid, steps=steps, **options)

    def test_consistent_launcher_metadata_including_darwin_stack_wrapper(self):
        cfg, _, doc = self.load_session(self.root)
        for prefix in ([], list(trial.DARWIN_NODE_STACK_PREFIX)):
            for i in range(1, 5):
                save(self.directory/f'node-{i}.json', dict(pid=i, argv=[str(i)], stackPrefix=prefix))
            with patch.object(trial.sys, 'platform', 'darwin'):
                self.assertEqual(trial.binding(self, self.root, cfg, doc), self.connected)
        with patch.object(trial.sys, 'platform', 'linux'), self.assertRaises(ValueError):
            trial.binding(self, self.root, cfg, doc)
        for change in (dict(stackPrefix=[]), dict(stackPrefix=['sh']), dict(argv=['other']), dict(pid=33), dict(extra=[])):
            altered = dict(dict(pid=4, argv=['4'], stackPrefix=prefix), **change)
            save(self.directory/'node-4.json', altered)
            with patch.object(trial.sys, 'platform', 'darwin'), self.assertRaises(ValueError):
                trial.binding(self, self.root, cfg, doc)

    def test_inclusion_and_later_selected_receipt(self):
        self.submitted()
        result = self.carry()
        self.assertEqual(result['state'], 'IncludedAcceptanceUnconfirmed')
        self.assertIsNone(result['receipt'])
        self.assertFalse(result['resendAuthorized'])
        self.assertFalse(self.permit.exists())
        source = self.sink
        self.assertEqual(result['includedBlock'], source)
        self.advance(target=3)
        stamp = self.stamp
        confirmed = self.carry(receipt=True)
        self.assertEqual(confirmed['state'], 'Accepted')
        self.assertEqual(confirmed['receipt']['sources'], [source])
        self.assertEqual(confirmed['receipt']['acceptingBlock'], self.sink)
        self.assertEqual(self.stamp, stamp)
        self.groups[self.sink].remove(self.txid)
        with self.assertRaisesRegex(ValueError, 'commitment'):
            self.carry(receipt=True)

    def test_single_ready_permit_is_exact_and_revalidated_at_receipt(self):
        self.submitted()
        tx = self.pending_tx
        tx.update(subnetworkId=trial.LIFECYCLE, payload=READY_PAYLOAD)
        self.txid = trial.carrier.transaction_hash(tx, identifier=True)
        tx['verboseData'] = dict(transactionId=self.txid, hash=trial.carrier.transaction_hash(tx))
        for peer in self.peers:
            peer.pool[0]['transaction'] = deepcopy(tx)
        result = self.carry()
        self.assertEqual(result['state'], 'IncludedAcceptanceUnconfirmed')
        self.assertFalse(self.permit.exists())
        self.advance(target=3)
        self.assertEqual(self.carry(receipt=True)['state'], 'Accepted')
        attempt = self.directory / f'carry-{self.origin_parent}.json'
        req = trial.document(attempt)
        req['readyBatchPermit']['readyBatch'][0]['signedHash'] = 'a'*128
        save(attempt, req)
        with self.assertRaisesRegex(ValueError, 'different Ready batch permit'):
            self.carry(receipt=True)

    def test_single_role_key_requires_choice_and_legacy_signed_receipt_remains_readable(self):
        self.submitted()
        tx = self.pending_tx
        tx.update(subnetworkId=trial.LIFECYCLE, payload=ROLE_PAYLOAD)
        self.txid = trial.carrier.transaction_hash(tx, identifier=True)
        tx['verboseData'] = dict(transactionId=self.txid, hash=trial.carrier.transaction_hash(tx))
        for peer in self.peers:
            peer.pool[0]['transaction'] = deepcopy(tx)
        self.assertEqual(self.carry()['state'], 'IncludedAcceptanceUnconfirmed')
        self.advance(target=3)
        self.assertEqual(self.carry(receipt=True)['state'], 'Accepted')
        attempt = self.directory / f'carry-{self.origin_parent}.json'
        req = trial.document(attempt)
        req['roleKeyChoice']['roleKeys'][0]['signedHash'] = 'a'*128
        save(attempt, req)
        with self.assertRaisesRegex(ValueError, 'different ROLE key choice'):
            self.carry(receipt=True)
        del req['roleKeyChoice']
        save(attempt, req)
        with self.assertRaisesRegex(ValueError, 'different ROLE key choice'):
            self.carry(receipt=True)
        del req['tag']
        save(attempt, req)
        self.assertEqual(self.carry(receipt=True)['state'], 'Accepted')
        save(attempt, dict(req, signedHash='b'*128))
        with self.assertRaisesRegex(ValueError, 'signed carrier'):
            self.carry(receipt=True)

    def test_wrong_signed_body_even_with_expected_txid(self):
        self.submitted()
        self.pending_tx = transaction(witness='5678')
        self.assertEqual(self.pending_tx['verboseData']['transactionId'], self.txid)
        with self.assertRaisesRegex(ValueError, 'signed carrier'):
            self.carry()
        self.assertFalse(self.permit.exists())

    def test_transaction_explicit_parent_and_hash(self):
        self.submitted()
        stamp = self.stamp
        self.candidate += 1
        with self.assertRaisesRegex(ValueError, 'parent'):
            self.carry()
        self.candidate -= 1
        with self.assertRaisesRegex(ValueError, 'signed hash'):
            self.carry(signed_hash='3'*128)
        self.origin_parent = GENESIS
        with self.assertRaisesRegex(ValueError, 'parent'):
            self.carry()
        self.assertEqual(self.stamp, stamp)

    def test_native_pool_entry_requires_explicit_snake_case_false(self):
        self.submitted()
        for i in (0, 3):
            entry = self.peers[i].pool[0]
            self.assertEqual(set(entry), {'fee', 'is_orphan', 'transaction'})
            entry.pop('is_orphan')
            for flags in ({}, {'isOrphan': False}, {'is_orphan': 0}, {'is_orphan': True},
                          {'is_orphan': False, 'isOrphan': True}):
                with self.subTest(peer=i, flags=flags), self.assertRaisesRegex(ValueError, 'orphan'):
                    self.peers[i].pool[0] = {**entry, **flags}
                    self.carry()
            self.peers[i].pool[0] = {**entry, 'is_orphan': False}
        self.assertFalse(list(self.directory.glob('carry-*.json')))
        self.assertEqual(self.carry()['state'], 'IncludedAcceptanceUnconfirmed')

    def test_conflict_or_orphan_before_permit(self):
        self.submitted()
        self.peers[2].pool.append(dict(fee=1, is_orphan=True, transaction=transaction(sequence=7)))
        with self.assertRaisesRegex(ValueError, 'conflicting pool'):
            self.carry()
        self.peers[2].pool.clear()
        self.peers[3].pool[0]['transaction'] = transaction(witness='0000')
        with self.assertRaisesRegex(ValueError, 'signed transaction'):
            self.carry()
        self.peers[0].pool[0]['is_orphan'] = True
        with self.assertRaisesRegex(ValueError, 'non-orphan'):
            self.carry()
        self.peers[0].pool.clear()
        with self.assertRaisesRegex(ValueError, 'absent'):
            self.carry()
        self.assertFalse(list(self.directory.glob('carry-*.json')))

    def test_native_submission_closes_permit_before_waiting(self):
        self.submitted()
        stamp = self.stamp
        self.mining, self.journal_only = False, True
        with self.assertRaisesRegex(TimeoutError, 'deadline'):
            self.carry(steps=4)
        self.assertFalse(self.permit.exists())
        self.assertEqual(self.stamp, stamp+120_000)
        self.assertEqual(self.sink, self.origin_parent)

    def test_previous_source_conflict_or_partial_attempt(self):
        self.submitted()
        self.carry()
        self.origin_parent, self.candidate = self.sink, self.virtual
        self.pending_tx = transaction(sequence=6)
        self.txid = self.pending_tx['verboseData']['transactionId']
        for peer in self.peers:
            peer.pool = [dict(fee=1, is_orphan=False, transaction=deepcopy(self.pending_tx))]
        with self.assertRaisesRegex(ValueError, 'selected parent already contains'):
            self.carry()
        (self.directory/f'carry-{self.sink}.json').touch()
        with self.assertRaisesRegex(ValueError, 'already attempted'):
            self.carry()

    def test_read_only_recovery_rechecks_body_and_observer_session(self):
        self.submitted()
        self.carry()
        (self.directory/f'included-{self.origin_parent}.json').unlink()
        self.assertEqual(self.carry(receipt=True)['state'], 'IncludedAcceptanceUnconfirmed')
        self.peers[1].epoch += 1
        with self.assertRaisesRegex(ValueError, 'different transaction attempt'):
            self.carry(receipt=True)

    def test_no_new_permit_after_timeout(self):
        self.submitted()
        self.mining = False
        with self.assertRaisesRegex(TimeoutError, 'clock step'):
            self.carry()
        self.assertFalse(self.permit.exists())
        stamp = self.stamp
        with self.assertRaisesRegex(ValueError, 'already attempted'):
            self.carry()
        with self.assertRaisesRegex(ValueError, 'reconciliation'):
            self.advance(target=3)
        self.assertEqual(self.stamp, stamp)

    def advance(self, target=1, blocks=4, steps=2):
        with ExitStack() as stack:
            return trial.Progress(self, self.root, stack, 20).advance(target, blocks, steps)

    def test_repeated_pin_requires_a_fresh_bounded_page(self):
        self.advance()
        _, _, profile = self.load_session(self.root)
        peer = self.peers[0]
        original, calls, change = peer.call, [], {}

        def observe(method, params):
            reply = original(method, params)
            if method == 'getPalwStateCarriage':
                calls.append(params)
                reply.update(change)
            return reply

        with patch.object(peer, 'call', observe):
            self.assertTrue(trial.sample(peer, profile, IDS, 0)[3])
            bad = [dict(available=False), dict(totalBytes=True), dict(totalBytes=(512 << 20) + 1),
                   dict(offset=False), dict(offset=1), dict(parentHeader=dict(hash=self.sink)),
                   dict(header=dict(hash=self.parent)), dict(stateRoot='0'*128)]
            for row in bad:
                change.clear()
                change.update(row)
                with self.subTest(row=row), self.assertRaisesRegex(ValueError, 'selected parent state'):
                    trial.sample(peer, profile, IDS, 0)
            self.assertEqual(calls, [dict(blockHash=self.sink, offset=0, limitBytes=1024)] * (1 + len(bad)))

    def test_epoch_switch_during_repeated_prefix_read_refuses_clock_step(self):
        self.advance()
        _, _, profile = self.load_session(self.root)
        peer = self.peers[0]
        original = peer.call
        self.assertTrue(trial.sample(peer, profile, IDS, 0)[3])

        def observe(method, params):
            reply = original(method, params)
            if method == 'getPalwStateCarriage':
                peer.epoch += 1
            return reply

        with patch.object(peer, 'call', observe), self.assertRaisesRegex(ValueError, 'import epoch changed'):
            trial.sample(peer, profile, IDS, 0)

    def test_repeated_daa_and_resume(self):
        first = self.advance()
        self.assertEqual((first['blocks'], first['selected']['daa']), (2, 1))
        self.assertFalse(first['publicMeasurement'])
        self.assertTrue(Path(first['output']).exists())
        self.assertFalse(self.permit.exists())
        self.assertEqual(self.advance(2)['blocks'], 1)
        self.assertEqual(self.advance(2)['blocks'], 0)
        self.assertEqual(self.stamp, ORIGIN+360_000)

    def test_partial_clock_cannot_resume_or_advance(self):
        self.ack = 3
        for _ in range(2):
            with self.assertRaisesRegex(TimeoutError, 'partial clock'):
                self.advance()
            self.assertFalse(self.permit.exists())
            self.assertEqual(self.stamp, ORIGIN+120_000)

    def test_heartbeat_bound_and_unsynced_target(self):
        self.mining = False
        with self.assertRaisesRegex(TimeoutError, 'clock step limit'):
            self.advance()
        self.assertEqual(self.stamp, ORIGIN+240_000)
        self.assertFalse(self.permit.exists())
        self.mining, self.synced = True, False
        with self.assertRaisesRegex(TimeoutError, 'deadline'):
            self.advance()
        self.assertEqual(self.daa, 1)
        self.assertFalse(self.permit.exists())

    def test_target_would_be_crossed(self):
        self.virtual = 2
        with self.assertRaisesRegex(ValueError, 'target'):
            self.advance()
        self.assertEqual(self.stamp, ORIGIN)
        with self.assertRaisesRegex(ValueError, 'block limit'):
            self.advance(3, blocks=1)
        self.assertEqual(self.daa, 2)
        self.assertFalse(self.permit.exists())

    def test_identity_stop_and_peer_guards(self):
        self.peers[1].network = 'testnet-12'
        with self.assertRaisesRegex(ValueError, 'profile'):
            self.advance()
        self.peers[1].network = 'devnet-1'
        self.peers[1].links = ['external']
        with self.assertRaisesRegex(ValueError, 'network peer'):
            self.advance()
        self.connected['heartbeatNode'] = False
        save(self.root/'connected.json', self.connected)
        with self.assertRaisesRegex(ValueError, 'heartbeat session'):
            self.advance()
        self.connected['heartbeatNode'] = 0
        save(self.root/'connected.json', self.connected)
        (self.root/'STOP').touch()
        with self.assertRaises(InterruptedError):
            self.advance()
        self.assertEqual(self.stamp, ORIGIN)
        self.assertFalse(self.permit.exists())

    def test_native_submission_must_match_selected_child(self):
        self.wrong_journal = True
        with self.assertRaisesRegex(ValueError, 'submission journal'):
            self.advance()
        self.assertEqual(self.blue, 1)
        self.assertFalse(self.permit.exists())

    def test_stale_permit_preserved(self):
        save(self.permit, {'other': 1})
        with self.assertRaisesRegex(ValueError, 'outstanding'):
            self.advance()
        self.assertEqual(trial.document(self.permit), {'other': 1})

    def test_one_controller_and_pinned_epoch(self):
        with ExitStack() as stack:
            runner = trial.Progress(self, self.root, stack, 20)
            with self.assertRaises(BlockingIOError):
                self.advance()
            runner.fleet()
            self.peers[0].epoch += 1
            with self.assertRaisesRegex(ValueError, 'import epoch'):
                runner.fleet()

    def test_malformed_ack_or_refusal(self):
        with (self.directory/'node-1.log').open('a') as f:
            f.write('[private-historical-clock] update refused: invalid genesis\n')
        with self.assertRaisesRegex(ValueError, 'refused'):
            self.advance()
        self.assertFalse(self.permit.exists())

    def test_child_must_be_single_parent_native_heartbeat(self):
        before = dict(sink=GENESIS, daa=1, virtual=2, blue=4)
        child = dict(parent=GENESIS, parents=[GENESIS], algo=8, blue=5, transactions=1, daa=2)
        trial.verify_child(before, child)
        for key, value in [('parent', 'f'*128), ('parents', [GENESIS, 'f'*128]), ('algo', 7),
                           ('blue', 4), ('transactions', 2), ('daa', 3)]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                trial.verify_child(before, {**child, key: value})


if __name__ == '__main__':
    unittest.main()
