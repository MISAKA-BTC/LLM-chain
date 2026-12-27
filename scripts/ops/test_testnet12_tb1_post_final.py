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
        self.proof = dict(claim=claim.hex(), daa=89, acceptingBlock=ident(19), accepted={
            'Final': dict(parent=ident(18), acceptingDaa=89, acceptingBlock=ident(19)),
            'G14': dict(parent=approval.hex()), 'Original': dict(parent=ident(16))})
        self.bodies = {ident(18): dict(header=dict(hash=ident(18), daaScore=89)),
                       approval.hex(): dict(transactions=[{}, dict(payload=lot.hex())]),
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

    def test_child_advances_after_final_inclusion(self):
        self.proof['daa'] = self.proof['accepted']['Final']['acceptingDaa'] = 90
        self.assertEqual(self.receipt(self.rows)['settledAtFinal'], 0)
        incorrect = self.rows[self.key][:-8] + (90).to_bytes(8, 'little')
        with self.assertRaisesRegex(ValueError, 'Final DAA'):
            self.receipt({**self.rows, self.key: incorrect})

    def test_unbound_or_backward_child(self):
        for field, value in [('acceptingDaa', 90), ('acceptingBlock', ident(20))]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                proof = deepcopy(self.proof)
                proof['accepted']['Final'][field] = value
                post.final_receipt(self.rows, proof, self.bodies)
        self.proof['daa'] = self.proof['accepted']['Final']['acceptingDaa'] = 88
        with self.assertRaises(ValueError):
            self.receipt(self.rows)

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

    def test_next_read_daa_uses_the_selected_floor_and_does_not_wrap(self):
        limit = (1 << 64)-1
        for tip, virtual, expected in [(0, 0, 1), (290, 290, 291), (290, 295, 295), (limit, limit, limit)]:
            self.assertEqual(post.next_read_daa(dict(daa=tip, virtual=virtual)), expected)
        for tip, virtual in [(False, 1), (19, 18), (limit+1, limit+1), (1, 2.0)]:
            with self.assertRaises(ValueError):
                post.next_read_daa(dict(daa=tip, virtual=virtual))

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
        # A stationary virtual DAA still evaluates user views at tip+1.
        end['row']['virtual'] = state['getPalwAcceptanceReads']['virtualDaa'] = 5
        check(state)
        stale = deepcopy(state)
        stale['moe3-award']['nowDaa'] = 5
        with self.assertRaises(ValueError):
            check(stale)
        end['row']['virtual'] = state['getPalwAcceptanceReads']['virtualDaa'] = 6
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
