import copy
import json
from pathlib import Path
import tempfile
import unittest

import paired_opening_readback as opening


class Readback(unittest.TestCase):
    def setUp(self):
        genesis = 'a'*128
        self.peers = ['hub', 'one', 'two', 'three']
        self.connected = dict(genesis=genesis, peers=self.peers, originMs=1, signingAuthorized=False, submitted=False)
        self.native = dict(genesis=genesis, build=dict(sourceCommit='a'*40), tb1Generation=dict(id='b'*128))
        self.point = dict(blue=0, virtual=0, daa=0, sink=genesis, timestamp=1)
        self.time = 1
        self.rows = []
        self.intents = {}
        self.record(genesis=genesis, peers=self.peers, commit='a'*40, rulesId='b'*128, originMs=1,
                    targetDaa=41, maxBlocks=100, stepsPerBlock=60, privateClock=True, publicMeasurement=False)
        self.record(initial=self.point, importEpochs=[0]*4)

    def record(self, **row):
        self.rows.append(dict(row, requestedMs=self.time, whenNs=1+len(self.rows)))

    def step(self):
        self.time += opening.HEARTBEAT_INTERVAL_MS
        self.record(permittedParent=self.point['sink'], virtualDaa=self.point['virtual'], clockAcknowledged=4)

    def child(self):
        n = self.point['blue']+1
        return dict(sink=f'{n:0128x}', parent=self.point['sink'], parents=[self.point['sink']], parentRoot='f'*128,
                    virtual=n//2, daa=self.point['virtual'], timestamp=self.time, algo=8, transactions=1, blue=n)

    def repair(self, action='relay', i=1):
        data = dict(genesis=self.native['genesis'], parent=self.point, observed=self.child(),
                    hub='hub', leaf=self.peers[i], action=action)
        self.intents[f"startup-{action}-{self.point['sink']}-{i}.json"] = copy.deepcopy(data)
        self.record(startupAttempt=data)

    def select(self):
        self.point = self.child()
        self.record(child=self.point)

    def replay(self, opening_row=None):
        return opening.replay(self.rows, self.connected, self.native, self.intents, opening_row)

    def test_relay_does_not_advance(self):
        self.step()
        self.repair()
        self.repair('reconnect', 2)
        result = self.replay()
        self.assertEqual(result['selected']['blue'], 0)
        self.assertEqual(result['followedBySelection'], {})
        self.assertEqual(result['pendingAttempts'], dict(relay=1, reconnect=1))
        self.select()
        self.assertEqual(self.replay()['parentsWithRepairAndChild'], 1)
        self.assertEqual(self.replay()['followedBySelection'], dict(relay=1, reconnect=1))

    def test_incomplete_or_repeated_intent(self):
        self.step()
        self.repair()
        row = self.rows.pop()
        self.assertEqual(len(self.replay()['unmatchedIntents']), 1)
        self.rows.extend([row, row])
        with self.assertRaisesRegex(ValueError, 'intent'):
            self.replay()
        self.rows.pop()
        self.intents.clear()
        with self.assertRaisesRegex(ValueError, 'intent'):
            self.replay()

    def test_disagreement_after_relay(self):
        self.step()
        self.repair()
        self.select()
        self.point['sink'] = 'c'*128
        with self.assertRaisesRegex(ValueError, 'unconfirmed child'):
            self.replay()

    def test_wrong_clocks_fork_or_scope(self):
        self.step()
        self.select()
        for i, key, value in [(0, 'genesis', '0'*128), (0, 'publicMeasurement', True),
                              (1, 'importEpochs', [False]*4), (2, 'clockAcknowledged', 3),
                              (2, 'requestedMs', 3), (2, 'permittedParent', '0'*128),
                              (3, 'startupAttempt', {})]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                rows = copy.deepcopy(self.rows)
                rows[i][key] = value
                opening.replay(rows, self.connected, self.native, self.intents)
        for k, v in [('sink', 'a'*128), ('transactions', True), ('blue', 2), ('daa', 1), ('parents', [])]:
            with self.subTest(key=k), self.assertRaises(ValueError):
                rows = copy.deepcopy(self.rows)
                rows[-1]['child'][k] = v
                opening.replay(rows, self.connected, self.native, self.intents)

    def test_stopped_trace(self):
        self.step()
        self.repair()
        self.select()
        with tempfile.TemporaryDirectory() as path:
            root = Path(path).resolve()
            (root/'run').mkdir()
            trace = root/'run/progress-11.jsonl'
            trace.write_text(''.join(json.dumps(r)+'\n' for r in self.rows))
            for name, data in {'connected.json': self.connected, 'after.json': self.native,
                               'stopped.json': dict(connected=True, exits=[0]*4)}.items():
                (root/name).write_text(json.dumps(data))
            for name, data in self.intents.items():
                (trace.parent/name).write_text(json.dumps(data))
            self.assertFalse(opening.readback(root, trace)['openingObserved'])
            trace.write_bytes(trace.read_bytes()+b'{"child":1,"child":2}\n')
            with self.assertRaisesRegex(ValueError, 'duplicate'):
                opening.readback(root, trace)

    def test_full_prefix_requires_both_checkpoints(self):
        for n in range(1, 283):
            self.step()
            self.select()
            if n == 83:
                self.record(final=dict(selected=self.point, blocks=n, matchingSyncedPeers=4,
                                       privateClock=True, publicMeasurement=False))
        stage = dict(point=self.point, sent=0, signatures=0)
        self.assertTrue(self.replay(stage)['openingObserved'])
        self.assertFalse(self.replay()['openingObserved'])
        self.rows[:] = [r for r in self.rows if 'final' not in r]
        with self.assertRaises(ValueError):
            self.replay(stage)

    def test_permit_can_finish_before_the_next_clock_change(self):
        self.step()
        self.step()
        self.select()
        self.select()
        self.assertEqual(self.replay()['childrenWithoutClockChange'], 1)
        self.rows[-1]['requestedMs'] += 1
        with self.assertRaisesRegex(ValueError, 'outside barrier'):
            self.replay()

    def test_different_peer_reports(self):
        self.step()
        self.repair()
        self.repair(i=2)
        other = self.rows[-1]['startupAttempt']
        other['observed']['sink'] = 'd'*128
        self.intents[f"startup-relay-{self.point['sink']}-2.json"] = copy.deepcopy(other)
        with self.assertRaisesRegex(ValueError, 'conflicting'):
            self.replay()

    def test_reconnect_while_still_at_parent(self):
        self.step()
        self.repair('reconnect')
        self.rows[-1]['startupAttempt']['observed'] = self.point
        self.intents[f"startup-reconnect-{self.point['sink']}-1.json"]['observed'] = self.point
        self.assertEqual(self.replay()['pendingAttempts'], dict(reconnect=1))
        self.select()
        self.assertEqual(self.replay()['followedBySelection'], dict(reconnect=1))

    def test_missing_final_or_forged_stop(self):
        self.step()
        self.select()
        with self.assertRaisesRegex(ValueError, 'unconfirmed opening'):
            self.replay(dict(point=self.point, sent=0, signatures=0))
        with tempfile.TemporaryDirectory() as path:
            root = Path(path).resolve()
            (root/'run').mkdir()
            (root/'stopped.json').write_text(json.dumps(dict(connected=True, exits=[0, 1, 0, 0])))
            with self.assertRaisesRegex(ValueError, 'unclean stop'):
                opening.readback(root, root/'run/progress-1.jsonl')
