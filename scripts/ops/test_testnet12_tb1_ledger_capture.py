"""Local RPC fixtures. Exercise selected history checks without live inputs."""
from copy import deepcopy
import unittest

import testnet12_selected_carrier as carrier
from testnet12_tb1_ledger_capture import read_prefix


def h(index):
    return f'{index:02x}'*64


class Capture(unittest.TestCase):
    def setUp(self):
        self.install = dict(network='devnet-1', build=dict(privateIntegrationConfig=True), genesis=h(1),
                            consensusParamsId=h(90), consensusScheduleId=h(91))
        self.status = dict(genesisHash=h(1), consensusParamsId=h(90), consensusScheduleId=h(91),
                           importSessionAvailable=True, pruningImportStable=True, importSessionEpoch=1)
        self.blocks = {}
        self.pages = {}
        commitment = h(31)
        for i in range(1, 5):
            if i > 1:
                group = dict(acceptingBlockHash=h(i), acceptedTransactionIds=[h(50+i)])
                commitment = carrier.chained(commitment, group['acceptedTransactionIds'])
                self.pages[h(i-1)] = dict(removedChainBlockHashes=[], addedChainBlockHashes=[h(i)],
                                          acceptedTransactionIds=[group])
            coin = dict(inputs=[], outputs=[], payload=f'{i:02x}', version=0, gas=0, mass=0, lockTime=0,
                        subnetworkId='01'+'00'*19)
            tid = carrier.transaction_hash(coin, identifier=True)
            coin['verboseData'] = dict(transactionId=tid, blockHash=h(i), hash=carrier.transaction_hash(coin))
            head = dict(hash=h(i), hashMerkleRoot=coin['verboseData']['hash'], acceptedIdMerkleRoot=commitment,
                        blueScore=i*2, daaScore=1)
            meta = dict(hash=h(i), selectedParentHash=h(i-1), isChainBlock=True, transactionIds=[tid], difficulty=0.4)
            self.blocks[h(i)] = dict(header=head, verboseData=meta, transactions=[coin])
        self.reads = 0
        self.change_import = False

    def call(self, name, args):
        if name == 'getInfo':
            return dict(isSynced=True, p2pId='private')
        if name == 'getPalwNodeStatus':
            self.reads += 1
            if self.change_import:
                self.status['importSessionEpoch'] += 1
            return deepcopy(self.status)
        if name == 'getBlock':
            self.assertTrue(args['includeTransactions'])
            return dict(block=deepcopy(self.blocks[args['hash']]))
        self.assertEqual(name, 'getVirtualChainFromBlock')
        self.assertTrue(args['includeAcceptedTransactionIds'])
        return deepcopy(self.pages[args['startHash']])

    def capture(self, **kw):
        return read_prefix(self, self.install, h(1), h(3), **kw)

    def test_paged_history_can_end_behind_the_live_tip(self):
        page, following = self.pages[h(2)], self.pages[h(3)]
        for key in ('addedChainBlockHashes', 'acceptedTransactionIds'):
            page[key].extend(following[key])
        who, ledger = self.capture()
        self.assertEqual(who, 'private')
        self.assertEqual(len(ledger['acceptedTransactionIds']), 2)
        self.assertEqual([b['header']['hash'] for b in ledger['blocks']], [h(1), h(2), h(3)])
        self.assertTrue(all('difficulty' not in b['verboseData'] for b in ledger['blocks']))

    def test_public_or_changed_import_rejected(self):
        self.install['network'] = 'testnet-12'
        with self.assertRaises(ValueError):
            self.capture()
        self.assertEqual(self.reads, 0)
        self.install['network'] = 'devnet-1'
        self.change_import = True
        with self.assertRaises(ValueError):
            self.capture()

    def test_acceptance_rewrite(self):
        self.pages[h(1)]['acceptedTransactionIds'][0]['acceptedTransactionIds'] = [h(72)]
        with self.assertRaises(ValueError):
            self.capture()

    def test_body_rewrite(self):
        self.blocks[h(2)]['transactions'][0]['payload'] = 'ab'
        with self.assertRaises(ValueError):
            self.capture()

    def test_partial_page_and_reorg(self):
        with self.assertRaises(ValueError):
            self.capture(page_limit=1)
        self.pages[h(2)]['removedChainBlockHashes'] = [h(81)]
        with self.assertRaises(ValueError):
            self.capture()
