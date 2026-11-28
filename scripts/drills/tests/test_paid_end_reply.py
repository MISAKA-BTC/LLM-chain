import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_qf1_run as run


class PublicEndReplyTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.out = self.root / 'reply.json'
        self.actor = 'ab' * 64
        self.peers = [Mock() for _ in range(3)]
        self.header = {'hash': 'cd' * 64}
        self.tx = dict(version=0, lockTime=0, subnetworkId='00', gas=0, mass=10, inputs=[], outputs=[],
                       payload=b'TB1MREP1'.hex() + self.actor)
        for idx, peer in enumerate(self.peers):
            peer.call.return_value = {'block': {'header': self.header, 'verboseData': {'isChainBlock': True, 'childrenHashes': [idx]}}}

    def collect(self, output, prior=()):
        return run.paid_end_reply(self.peers, 'tip', 'request', self.actor, 10, output, prior)

    def test_capture_two_times_and_resume_with_selected_header(self):
        def read(peer, h, transactions):
            tx = dict(self.tx, verboseData={'blockTime': self.peers.index(peer)})
            return dict(**peer.call.return_value['block'], transactions=[tx])

        with patch.object(run, 'chain_read', return_value={'addedChainBlockHashes': [self.header['hash']]}) as scan, \
                patch.object(run, 'block_read', side_effect=read) as bodies:
            self.collect(self.out)
            original = self.out.read_bytes()
            self.collect(self.out)
            resume = self.root / 'resume'
            resume.mkdir()
            copied = self.collect(resume / self.out.name, [self.root])
            self.assertEqual(json.loads(copied.read_bytes()), json.loads(original))
            self.assertEqual(self.out.read_bytes(), original)
            self.assertEqual(scan.call_count, 3)
            self.assertEqual(bodies.call_count, 3)
        self.peers[1].call.return_value['block']['verboseData']['isChainBlock'] = False
        with self.assertRaisesRegex(ValueError, 'left the selected branch'):
            self.collect(copied)

    def test_other_actor_or_different_peer_transaction_fails(self):
        self.out.write_text(json.dumps(dict(header=self.header, transactions=[dict(self.tx, payload='')])))
        with self.assertRaisesRegex(ValueError, 'another request'):
            self.collect(self.out)
        self.out.unlink()
        def read(peer, h, transactions):
            return dict(**peer.call.return_value['block'], transactions=[dict(self.tx, gas=int(peer is self.peers[2]))])
        with patch.object(run, 'chain_read', return_value={'addedChainBlockHashes': [self.header['hash']]}), \
                patch.object(run, 'block_read', side_effect=read), self.assertRaisesRegex(ValueError, 'same paid End reply'):
            self.collect(self.out)
        self.assertFalse(self.out.exists())
