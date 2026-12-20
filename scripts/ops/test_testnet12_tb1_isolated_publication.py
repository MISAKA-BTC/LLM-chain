from hashlib import sha3_512
import struct
from unittest import TestCase
from unittest.mock import patch

from testnet12_tb1_isolated_publication import inspect_publication


class PublicationTest(TestCase):
    def setUp(self):
        self.installed = dict(network='devnet-1', genesis='11'*64, build=dict(privateIntegrationConfig=True),
                              shortCourtProfile=False, premineTxid='22'*64, tb1Generation=dict(rules=dict(genesis='11'*64)))
        self.generation = dict(assignment='33'*64, authority='44'*64, keysRegistered=4, generation=1,
                               stage='AwaitingRoleFreeze')
        self.proposal = dict(seats=[dict(index=i, transactionId='22'*64) for i in (3, 2, 1, 0)],
                             rounds=dict(PANEL=dict(vssAndFreezeBlue=[330,394,418,442,466,662], releaseFromDaa=329),
                                         EXEC=dict(releaseFromDaa=321)))
        self.cut = bytes([5])*64
        self.cuts = {418: self.cut.hex(), 442: self.cut.hex()}
        self.ref = sha3_512(b'MISAKA/TB1/testnet12/common-duty-round/v2'+bytes([51])*64+struct.pack('<Q', 1)).digest()
        self.src = dict(outpoint=dict(transactionId='22'*64, index=43),
                        utxoEntry=dict(scriptPublicKey='01', blockDaaScore=0, amount=10000, isCoinbase=False))
        self.tx = dict(subnetworkId='4b'+'00'*19, inputs=[dict(previousOutpoint=self.src['outpoint'])],
                       outputs=[dict(value=9900, scriptPublicKey='01')])
        self.raw = b'TB1VSP03'+self.ref+self.cut+struct.pack('>IIB', 3, 1, 2)+bytes(4627)
        self.tx['payload'] = self.raw.hex()

    def check(self, blue=419, daa=210):
        return inspect_publication(self.installed, self.generation, self.proposal, self.tx, {2: self.src},
                                   self.cuts, blue, daa, 100)

    def test_ready_and_consistency_are_distinct_windows(self):
        self.assertEqual(self.check()['seat'], 1)
        self.assertEqual(self.check(442)['phase'], 2)
        self.tx['payload'] = (b'TB1RDY03'+struct.pack('>I',64)+self.ref+struct.pack('>II',3,1)
                              +bytes(64)+self.cut+bytes(4627)).hex()
        self.assertEqual(self.check(443)['phase'], 3)
        for blue, daa in ((442, 210), (467, 219), (446, 321)):
            with self.assertRaises(ValueError):
                self.check(blue, daa)

    def test_reject_moved_cut_wrong_payment_or_other_profile(self):
        for obj, changes in [(self.installed, dict(network='testnet-12')), (self.generation, dict(keysRegistered=3)),
                             (self.generation, dict(assignment='45'*64)), (self.tx, dict(payload=self.raw.hex()[:-2])),
                             (self.src['outpoint'], dict(index=40)), (self.src['utxoEntry'], dict(isCoinbase=True)),
                             (self.tx['outputs'][0], dict(value=9899)), (self.tx['outputs'][0], dict(scriptPublicKey='02')),
                             (self.cuts, {418:'01'*64})]:
            with patch.dict(obj, changes), self.assertRaises(ValueError):
                self.check()

    def test_recount_per_dealer_before_counting_the_quorum(self):
        from testnet12_tb1_isolated_publication import check_ready_cut
        from copy import deepcopy
        end = dict(anchor=self.cut.hex(), transcriptRoot='67'*64)
        dealers = [dict(dealer=i, readyHolders=list(range(n)), vssEnd=end) for i, n in enumerate((4,3,3,2))]
        view = dict(selectedTip='08'*64, readyCut='07'*64, purpose='PANEL', roundRef=self.ref.hex(),
                    qualifiedDealers=[0,1,2], dealerQuorumMet=True, dealers=dealers)
        cuts = {442:self.cut.hex(), 466:'07'*64}

        def check(last=None):
            return check_ready_cut([deepcopy(view) for _ in range(3)]+[last or view], self.generation, self.proposal,
                                   'PANEL', '08'*64, cuts)
        self.assertFalse(check()['jointPreparationConfirmed'])
        with self.assertRaises(ValueError):
            check(dict(view, selectedTip='09'*64))
        for obj, changes in [(view, dict(qualifiedDealers=[0,1,2,3])), (end, dict(anchor='08'*64)),
                             (dealers[1], dict(readyHolders=[0,0,1])), (dealers[2], dict(vssEnd=None)),
                             (dealers[2], dict(readyHolders=[0,1])), (dealers[3], dict(dealer=True))]:
            with patch.dict(obj, changes), self.assertRaises(ValueError):
                check()
        dealers[2]['readyHolders'] = [0,1]
        view.update(qualifiedDealers=[0,1], dealerQuorumMet=False)
        self.assertFalse(check()['dealerQuorumMet'])
