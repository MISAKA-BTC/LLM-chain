"""Synthetic checks of saved first-Job observations. No keys or nodes."""
from copy import deepcopy
from unittest import TestCase

import testnet12_tb1_post_final as post


def ident(n):
    return f'{n:0128x}'


class FinalRecovery(TestCase):
    def setUp(self):
        claim = bytes.fromhex(ident(10))
        approval = bytes.fromhex(ident(11))
        duty, actor, subject = (bytes.fromhex(ident(i)) for i in (12, 13, 14))
        miner = bytes.fromhex(ident(15)) + bytes(4)
        lot = bytearray(12522)
        lot[:8] = b'G14LOT01'
        lot[136:200] = claim
        lot[200:264] = bytes.fromhex(ident(16))
        lot[456:584] = duty + actor
        self.proof = dict(claim=claim.hex(), daa=89, accepted={
            'G14': dict(parent=approval.hex()), 'Original': dict(parent=ident(16))})
        self.bodies = {approval.hex(): dict(transactions=[{}, dict(payload=lot.hex())]),
                       ident(16): dict(transactions=[{}, dict(payload=(b'FOW1PR01'+miner).hex())])}
        self.key = b'FOW1G14F'+subject
        self.work = b'W'+bytes.fromhex(ident(17))
        self.rows = {self.key: claim+approval+actor+duty+miner+bytes(64)+(89).to_bytes(8, 'little'),
                     self.work: subject+bytes(8)}

    def receipt(self, rows):
        return post.final_receipt(rows, self.proof, self.bodies)

    def test_receipt_is_required_even_if_the_stage_was_accepted(self):
        self.assertEqual(self.receipt(self.rows)['settledAtFinal'], 0)
        for k in self.rows:
            with self.assertRaises(ValueError):
                self.receipt({k: self.rows[k]})

    def test_ambiguous_owner_or_final(self):
        for key in self.rows:
            with self.assertRaises(ValueError):
                self.receipt({**self.rows, key[:-1]+b'x': self.rows[key]})

    def test_changed_claim_approval_actor_duty_producer_daa_or_work(self):
        for key, offsets in ((self.key, (0, 64, 128, 192, 256, 388)), (self.work, (0,))):
            for i in offsets:
                bad = bytearray(self.rows[key])
                bad[i] ^= 1
                with self.subTest(offset=i), self.assertRaises(ValueError):
                    self.receipt({**self.rows, key: bytes(bad)})

    def test_intermediate_batch_and_reorg(self):
        start, middle, tip = [ident(i) for i in (1, 2, 3)]
        one, two = [ident(i) for i in (4, 5)]
        root = post.chained(post.chained(ident(6), [one]), [two])
        blocks = {start: dict(header=dict(acceptedIdMerkleRoot=ident(6)), verboseData=dict(transactionIds=[one])),
                  tip: dict(header=dict(acceptedIdMerkleRoot=root))}
        points = [dict(sink=start, transactions=1), dict(parent=start, sink=middle, transactions=1),
                  dict(parent=middle, sink=tip)]
        page = dict(removedChainBlockHashes=[], addedChainBlockHashes=[middle, tip], acceptedTransactionIds=[
            dict(acceptingBlockHash=middle, acceptedTransactionIds=[one]),
            dict(acceptingBlockHash=tip, acceptedTransactionIds=[two])])
        post.check_chain(page, points, blocks)
        for key in page:
            bad = deepcopy(page)
            bad[key] = [start] if not page[key] else page[key][1:]
            with self.assertRaises(ValueError):
                post.check_chain(bad, points, blocks)
        for ids in ([one], [ident(7)], []):
            bad = deepcopy(page)
            bad['acceptedTransactionIds'][1]['acceptedTransactionIds'] = ids
            with self.assertRaises(ValueError):
                post.check_chain(bad, points, blocks)

    def test_utxo_order_is_irrelevant_but_spend_and_payout_are_not(self):
        claim, sink = ident(1), ident(2)
        end = dict(row=dict(sink=sink, virtual=6, daa=5), view={})
        award = dict(claim=claim, kind='palwMoe3Award', selectedBlock=sink, receipt=None, fundingOutput=None)
        entries = [dict(outpoint=dict(transactionId=ident(i), index=0)) for i in (3, 4)]
        spent = ident(5)+':0'
        state = dict(committee={}, getUtxosByAddresses=dict(entries=entries),
                     getPalwAcceptanceReads=dict(available=True, sink=sink, virtualDaa=6,
                                                outpoints=[dict(outpoint=spent, present=False)]),
                     getPalwSettlement=dict(available=True, sinkDaa=5, daaScore=5, settled=False),
                     getPalwRewardVesting=dict(available=True, lockedSources=0, outstandingSompi='0'))
        state['moe3-award'] = dict(available=True, found=True, nowDaa=6, viewJson=post.canonical(award).decode())

        def check(data):
            return post.financial_state(data, end, claim, {spent})

        original = check(state)
        entries.reverse()
        self.assertEqual(original, check(state))
        for field, values in [('getPalwSettlement', dict(settled=True)),
                              ('getUtxosByAddresses', dict(entries=entries+entries)),
                              ('getPalwAcceptanceReads', dict(outpoints=[])),
                              ('getPalwAcceptanceReads', dict(outpoints=[dict(outpoint=spent, present=True)])),
                              ('getPalwRewardVesting', dict(lockedSources=1)),
                              ('moe3-award', dict(viewJson=post.canonical(dict(award, receipt={})).decode()))]:
            bad = deepcopy(state)
            bad[field].update(values)
            with self.subTest(field=field), self.assertRaises(ValueError):
                check(bad)
