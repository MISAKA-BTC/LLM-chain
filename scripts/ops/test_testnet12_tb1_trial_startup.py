"""Offline startup observations. All RPCs, times and blocks are fixtures."""
from contextlib import ExitStack
from copy import deepcopy
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_tb1_trial_progress as fixtures
import testnet12_tb1_trial_startup as startup


class StartupTests(TestCase):
    def setUp(self):
        s = self.s = fixtures.ProgressTests()
        self.addCleanup(s.doCleanups)
        s.setUp()
        s.HOST = '127.0.0.1'
        original_load = s.load_session
        s.load_session = lambda root, launch=False: original_load(root)
        self.calls, self.lag = [], set()
        self.attempt_times = []
        self.bad_body = self.no_adoption = False
        for peer in s.peers:
            peer.epoch = 0
            peer.call = self.observer(peer)
        self.ctrl = startup.Startup(s, s.root, self.enterContext(ExitStack()), 60)

    def observer(self, peer):
        original, s, i = peer.call, self.s, peer.i

        def call(method, params=None):
            if method == 'getBlockDagInfo' and i in self.lag:
                return dict(network='devnet-1', sink=fixtures.GENESIS,
                            virtualParentHashes=[fixtures.GENESIS], virtualDaaScore=0)
            if method == 'getBlock' and params['includeTransactions'] and self.bad_body:
                response = deepcopy(original(method, params))
                response['block']['transactions'][0]['payload'] = 'ffff'
                return response
            if method == 'submitBlock':
                self.calls.append((method, i))
                self.attempt_times.append(s.now)
                self.assertIn(i, self.lag)
                self.assertEqual(params, dict(block=s.blocks[s.sink], allowNonDAABlocks=False))
                if not self.no_adoption:
                    self.lag.remove(i)
                return dict(report=dict(type='success'))
            if method == 'addPeer':
                self.calls.append((method, i))
                self.attempt_times.append(s.now)
                self.assertFalse(peer.links)
                self.assertEqual(params, dict(peerAddress=dict(ip='127.0.0.1', port=41000), isPermanent=True))
                peer.links = fixtures.IDS[:1]
                s.peers[0].links.append(fixtures.IDS[i])
                return {}
            return original(method, params)
        return call

    def test_healthy_startup_needs_no_repair(self):
        self.assertEqual(self.ctrl.advance(1, 4, 2)['matchingSyncedPeers'], 4)
        self.assertEqual(self.calls, [])

    def test_relay_only_the_original_selected_coinbase_child_once_per_leaf(self):
        self.lag.update([1, 2, 3])
        result = self.ctrl.advance(1, 4, 2)
        self.assertEqual(result['blocks'], 2)
        self.assertEqual(self.calls, [('submitBlock', i) for i in (1, 2, 3)])
        self.assertEqual(len(list(self.s.directory.glob('startup-relay-*.json'))), 3)
        self.assertFalse(self.s.permit.exists())

    def test_dropped_links_reconnect_only_to_the_pinned_local_hub(self):
        sleep = self.s.sleep

        def drop(sec):
            sleep(sec)
            if self.s.blue == 1 and fixtures.IDS[2] in self.s.peers[0].links and not self.calls:
                self.s.peers[0].links.remove(fixtures.IDS[2])
                self.s.peers[2].links = []

        with patch.object(self.s, 'sleep', drop):
            self.ctrl.advance(1, 4, 2)
        self.assertEqual(self.calls, [('addPeer', 2)])
        self.assertGreaterEqual(self.attempt_times[0], 1)
        self.assertLess(self.attempt_times[0], 5)

    def test_early_reconnect_does_not_relay_a_slow_link(self):
        self.lag.add(1)
        sleep = self.s.sleep
        def drop(sec):
            sleep(sec)
            if self.s.blue == 1 and not self.calls and fixtures.IDS[2] in self.s.peers[0].links:
                self.s.peers[0].links.remove(fixtures.IDS[2])
                self.s.peers[2].links = []
        with patch.object(self.s, 'sleep', drop):
            self.ctrl.advance(1, 4, 2)
        self.assertEqual(self.calls, [('addPeer', 2), ('submitBlock', 1)])
        self.assertLess(self.attempt_times[0], 5)
        self.assertGreaterEqual(self.attempt_times[1], 5)

    def test_rpc_success_does_not_prove_selection_or_allow_another_attempt(self):
        self.lag.add(2)
        self.no_adoption = True
        self.ctrl.deadline = 8
        with self.assertRaises(TimeoutError):
            self.ctrl.advance(1, 4, 2)
        self.assertEqual(self.calls, [('submitBlock', 2)])
        self.assertEqual(self.s.blue, 1)

    def test_wrong_body_is_not_relayed(self):
        self.lag.add(1)
        self.bad_body = True
        with self.assertRaises(ValueError):
            self.ctrl.advance(1, 4, 2)
        self.assertEqual(self.calls, [])

    def test_wrong_child_is_not_relayed(self):
        self.s.wrong_journal = True
        self.lag.add(1)
        with self.assertRaises(ValueError):
            self.ctrl.advance(1, 4, 2)
        self.assertEqual(self.calls, [])

    def test_moving_view_after_recording_the_attempt_prevents_send(self):
        self.lag.add(3)
        issue = startup.progress.issue_once

        def move(path, row):
            issue(path, row)
            self.lag.clear()

        with patch.object(startup.progress, 'issue_once', move):
            self.ctrl.advance(1, 4, 2)
        self.assertEqual(self.calls, [])
        self.assertEqual(len(list(self.s.directory.glob('startup-relay-*.json'))), 1)

    def test_wrong_epoch_unexpected_peer_and_funded_session_stop(self):
        self.ctrl.fleet()
        self.s.peers[2].epoch = 1
        with self.assertRaises(ValueError):
            self.ctrl.fleet()
        self.s.peers[2].epoch = 0
        self.s.peers[1].links = ['foreign']
        with self.assertRaises(ValueError):
            self.ctrl.fleet()
        self.s.peers[1].links = fixtures.IDS[:1]
        with self.assertRaises(ValueError):
            self.ctrl.transaction('irrelevant')
        (self.s.root/'opening.json').touch()
        with self.assertRaises(ValueError):
            self.ctrl.advance(1, 4, 2)
        self.assertEqual(self.calls, [])

    def test_resume_self_split_binds_signed_original_payment_and_selection(self):
        s = self.s
        before = self.ctrl.advance(1, 4, 2)['selected']
        trial = startup.progress
        for amount in (10**10, 10**10-652062):
            tx = fixtures.transaction()
            per, extra = divmod(amount - 1_000_000, 16)
            tx.update(payload='', outputs=[dict(value=n, scriptPublicKey='0002ac') for n in [per+extra]+[per]*15])
            src = dict(outpoint=tx['inputs'][0]['previousOutpoint'], utxoEntry=dict(amount=amount, scriptPublicKey='0002ac'))
            txid = trial.carrier.transaction_hash(tx, identifier=True)
            signed = trial.carrier.transaction_hash(tx)
            tx['verboseData'] = dict(transactionId=txid, hash=signed)
            packet = trial.canonical(dict(transaction=tx, transactionId=txid, feeSompi=1_000_000))
            sent = dict(parent=before, sha256=startup.sha256(packet).hexdigest(), txid=txid, signed=signed)
            for peer in s.peers:
                peer.pool = [dict(is_orphan=False, transaction=deepcopy(tx))]
            self.assertEqual(startup.pending_split(self.ctrl, src, packet, sent),
                             dict(parent=before['sink'], virtual=before['virtual'], txid=txid, signed_hash=signed))
            for bad in (dict(sent, signed='a'*128), dict(sent, parent={}), dict(sent, sha256='a'*64)):
                with self.assertRaises(ValueError):
                    startup.pending_split(self.ctrl, src, packet, bad)
            s.peers[1].pool[0]['transaction']['inputs'][0]['signatureScript'] = '8888'
            with self.assertRaises(ValueError):
                startup.pending_split(self.ctrl, src, packet, sent)
        self.assertEqual(self.calls, [])
