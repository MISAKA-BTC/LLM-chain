from hashlib import blake2b
from pathlib import Path
from struct import pack
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from testnet12_exec_carriers import block_carriers, network_domain, read_carriers
from testnet12_tx_observations import capture_latency


A, B, C, ROOT = (bytes([i])*64 for i in range(1, 5))
BOND = B + bytes(4)
PREFIX = b'PXE2\x02' + C + A
TAIL = BOND + pack('<I', 2592) + bytes(2592) + pack('<I', 4627) + bytes(4627)
TX = PREFIX + pack('<BBQHB', 1, 1, 42, 3, 0) + ROOT + TAIL
WORK = A + bytes(4) + B + C + pack('<I', 1) + ROOT + pack('<QQ', 0, 1) + ROOT*6 + BOND
ID = blake2b(WORK, key=b'misaka-palw/exec-v2/slice/id/v1').digest()
SLICE = PREFIX + bytes([2, 0, 1]) + WORK + blake2b(ID+ROOT*2, key=b'misaka-palw/exec-v2/slice/payload/v1').digest() + TAIL


class Peer:
    def __init__(self, heads=(B, C)):
        body = bytes([1, len(heads)]) + b''.join(heads) + pack('<I', 5) + ROOT
        self.payload = b'coinbase' + body + pack('<H', len(body)) + b'PXA2'
        self.tx = TX
        self.algo = 10
        self.slice = SLICE

    def call(self, method, args):
        h = args['hash']
        assert method == 'getBlock' and args['includeTransactions'] == (h == A.hex())
        return dict(block=dict(header=dict(hash=h, powAlgoId=6 if h == A.hex() else self.algo, hashMerkleRoot=ROOT.hex(),
                                           palwCommitment=list(self.tx if h == B.hex() else self.slice)),
                               verboseData=dict(hash=h, isHeaderOnly=False, selectedParentHash=A.hex()),
                               transactions=[dict(payload=self.payload.hex())]))


class CarrierTests(unittest.TestCase):
    def test_direct_heads_only(self):
        self.assertEqual(read_carriers(Peer(), A.hex()), [
            dict(block=B.hex(), kind='execTx', round=42, permitIndex=3),
            dict(block=C.hex(), kind='slice', round=None, permitIndex=None)])

    def test_bound_direct_coverage(self):
        peer = Peer((B,))
        leaf = blake2b(B + pack('<BQH', 1, 42, 3), key=b'misaka-palw/exec-v2/anchor/leaf/v1').digest()
        root = blake2b(pack('<Q', 1)+leaf, key=b'misaka-palw/exec-v2/anchor/root/v1').digest()
        peer.payload = peer.payload[:-74]+pack('<I', 1)+root+peer.payload[-6:]
        self.assertEqual(read_carriers(peer, A.hex(), direct_only=True)[0]['kind'], 'execTx')
        peer.payload = peer.payload.replace(root, ROOT)
        with self.assertRaisesRegex(ValueError, 'root mismatch'):
            read_carriers(peer, A.hex(), direct_only=True)

    def test_capture_accepted_order_outside_stored_mergeset(self):
        baseline, tip, head, txid = C.hex(), A.hex(), B.hex(), ROOT.hex()
        last = dict(node='observer', epoch=1, genesis=baseline, params='a'*64)
        peer = Peer((B,))
        leaf = blake2b(B + pack('<BQH', 1, 42, 3), key=b'misaka-palw/exec-v2/anchor/leaf/v1').digest()
        root = blake2b(pack('<Q', 1)+leaf, key=b'misaka-palw/exec-v2/anchor/root/v1').digest()
        peer.payload = peer.payload[:-74]+pack('<I', 1)+root+peer.payload[-6:]
        peer.tx = TX[:5] + network_domain('testnet-12', baseline) + C + TX[133:]
        order = b'MOE3AM01'.hex()
        body = [dict(verboseData=dict(transactionId=txid), payload=order,
                     inputs=[dict(previousOutpoint=dict(transactionId=baseline, index=2))],
                     outputs=[dict(value=10, verboseData=dict(scriptPublicKeyAddress='dedicated'))])]
        original = peer.call

        def read(method, args=None):
            if method == 'getBlockDagInfo':
                return dict(network='testnet-12', sink=tip, virtualDaaScore=2, pruningPointHash=baseline)
            if method == 'getInfo':
                return dict(p2pId='observer')
            if method == 'getPalwNodeStatus':
                return dict(importSessionAvailable=True, importSessionEpoch=1, importSessionPoint=baseline,
                            importSessionPhase='idle', pruningImportStable=True, genesisHash=baseline,
                            consensusParamsId=last['params'])
            if method == 'getVirtualChainFromBlock':
                return dict(removedChainBlockHashes=[], addedChainBlockHashes=[tip],
                            acceptedTransactionIds=[dict(acceptingBlockHash=tip, acceptedTransactionIds=[txid])])
            h = args['hash']
            reply = original(method, dict(hash=h, includeTransactions=h == tip))
            block = reply['block']
            block['header'].update(daaScore=2, timestamp=3)
            block['verboseData'].update(selectedParentHash=baseline, mergeSetBluesHashes=[baseline], mergeSetRedsHashes=[])
            if h != tip:
                block['transactions'] = body if h == head and args['includeTransactions'] else []
            return reply

        peer.call = read
        rows = [dict(block=baseline), dict(block=tip)]
        result = capture_latency(peer, txid, rows, dict(last, destinations={'dedicated': []}), 1, f'{baseline}:2')
        self.assertEqual(result['conflictSpends'], [dict(tx=txid, block=tip)])
        self.assertEqual(result['destinationOutputs'], {'dedicated': [dict(tx=txid, block=tip, index=0, sompi=10)]})
        self.assertEqual(result['orders'], {txid: order})
        self.assertEqual(result['orderSources'], {txid: head})
        self.assertEqual(result['heads'][tip][0]['block'], head)
        with self.assertRaisesRegex(ValueError, 'session changed'):
            capture_latency(peer, txid, rows, dict(last, epoch=2), 1)
        body.clear()
        with self.assertRaisesRegex(ValueError, 'transaction body'):
            capture_latency(peer, txid, rows, last, 1)

    def test_domain_and_lane_anchoring(self):
        peer = Peer()
        block = peer.call('getBlock', dict(hash=A.hex(), includeTransactions=True))['block']
        domain = network_domain('testnet-12', A.hex())
        peer.tx = TX[:5] + domain + TX[69:]
        rows = block_carriers(peer, block, direct_only=False, domain=domain)
        self.assertEqual([r['kind'] for r in rows], ['execTx', 'unknown'])
        self.assertEqual(block_carriers(peer, block, direct_only=False,
                                       domain=network_domain('testnet-12', B.hex()))[0]['kind'], 'unknown')
        block['header']['powAlgoId'] = 10
        with self.assertRaisesRegex(ValueError, 'lane block'):
            block_carriers(peer, block, direct_only=False)

    def test_slice_shape_even_with_recomputed_payload(self):
        peer = Peer((C,))
        for offset, invalid in ((64, pack('<I', 128)), (264, pack('<QQ', 1, 1)), (600, bytes(64))):
            work = WORK[:offset] + invalid + WORK[offset+len(invalid):]
            identity = blake2b(work, key=b'misaka-palw/exec-v2/slice/id/v1').digest()
            payload = blake2b(identity + work[-196:-68], key=b'misaka-palw/exec-v2/slice/payload/v1').digest()
            peer.slice = PREFIX + bytes([2, 0, 1]) + work + payload + TAIL
            self.assertEqual(read_carriers(peer, A.hex())[0]['kind'], 'unknown')

    def test_bad_carriage(self):
        peer = Peer((B,))
        for peer.tx in (TX[:-1], TX+b'x', TX[:145]+b'\x01'+TX[146:], TX.replace(ROOT, A), b'PXR1'):
            self.assertEqual(read_carriers(peer, A.hex())[0]['kind'], 'unknown')
        peer.tx, peer.algo = TX, 9
        self.assertEqual(read_carriers(peer, A.hex())[0]['kind'], 'unknown')

    def test_bad_trailer(self):
        for heads in ((B, B), (C, B), (), (B,)*9):
            with self.assertRaises(ValueError):
                read_carriers(Peer(heads), A.hex())
        peer = Peer()
        with self.assertRaisesRegex(ValueError, 'closure'):
            read_carriers(peer, A.hex(), direct_only=True)
        peer.payload = b'PXA2'
        with self.assertRaises(ValueError):
            read_carriers(peer, A.hex())
        peer.payload = b'coinbase'
        self.assertEqual(read_carriers(peer, A.hex()), [])
