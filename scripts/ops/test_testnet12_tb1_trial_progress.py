"""Offline fixtures only. No node processes, PoW, network or credentials."""
from contextlib import ExitStack
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import testnet12_tb1_trial_progress as trial


GENESIS = '1'*128
ORIGIN = 1_000_000
IDS = ['hub', 'leaf1', 'leaf2', 'leaf3']


def save(path, value):
    path.write_bytes(trial.canonical(value))
    path.chmod(0o600)


class Observer:
    def __init__(self, session, i):
        self.session, self.i, self.epoch = session, i, 1
        self.links = IDS[1:] if not i else IDS[:1]
        self.network = 'devnet-1'

    def close(self):
        pass

    def call(self, method, params):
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
        if method == 'getBlock':
            assert params['hash'] == sink
            return dict(block=dict(header=dict(hash=sink, blueScore=s.blue, daaScore=s.daa, timestamp=ORIGIN+s.blue,
                                               powAlgoId=8, parentsByLevel=[[s.parent]]),
                                   verboseData=dict(hash=sink, selectedParentHash=s.parent, isChainBlock=True,
                                                    transactionIds=['a'*128])))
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
        self.wrong_journal = False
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
        self.assertEqual(trial.document(self.permit), dict(coinbaseOnlySink=self.sink, daa=self.virtual))
        self.stamp = nxt
        for i in range(1, self.ack+1):
            with (self.directory/f'node-{i}.log').open('a') as stream:
                stream.write(f'[private-historical-clock] requested_ms={nxt} observed_ms={nxt}\n')
        if self.mining:
            self.blue += 1
            self.parent, self.sink = self.sink, f'{self.blue+1:0128x}'
            self.daa, self.virtual = self.virtual, self.virtual+1
            journal = self.permit.with_suffix('.submitted-child')
            journal.write_bytes(bytes.fromhex(self.parent+(GENESIS if self.wrong_journal else self.sink)))
            journal.chmod(0o600)

    def advance(self, target=1, blocks=4, steps=2):
        with ExitStack() as stack:
            return trial.Progress(self, self.root, stack, 20).advance(target, blocks, steps)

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
