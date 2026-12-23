"""Offline 316 DAA roll-over checks without keys or live services."""
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch

import testnet12_tb1_trial_handover as h


def digest(n):
    return f'{n:0128x}'


class TrialHandover(TestCase):
    def setUp(self):
        self.policies = [dict(authorized_sources=[dict(transactionId=digest(1+i*16+j), index=0) for j in range(16)],
                              maximum_fee_per_action_sompi=20, maximum_total_fees_sompi=30, maximum_actions=2)
                         for i in range(8)]
        self.coins = [dict(outpoint=p, utxoEntry=dict(isCoinbase=False, amount=90, scriptPublicKey='owner'))
                      for policy in self.policies for p in policy['authorized_sources']]
        self.first, self.next = digest(201), digest(202)
        def payment(amount):
            return dict(outputs=[dict(value=amount, scriptPublicKey='owner')])
        self.chain = SimpleNamespace(
            transactions={self.first: (30, payment(80)), self.next: (32, payment(65))},
            rows={self.first: dict(bond=0, fee=10, inputs=[digest(1)+':0']),
                  self.next: dict(bond=0, fee=15, inputs=[self.first+':0'])},
            accepted={self.first: 31, self.next: 33}, blue=lambda n: n)
        self.tail = dict(fees=[25]+[0]*7, counts=[2]+[0]*7)

    def review(self):
        return h.accounting(self.chain, self.policies, self.coins, self.tail)

    def test_confirmed_change(self):
        self.assertEqual(self.review(), dict(feesSompi=25, payments=2, confirmedChangeUses=1))
        self.chain.accepted[self.first] = 32
        with self.assertRaisesRegex(ValueError, 'unconfirmed'):
            self.review()

    def test_repeated_or_unreserved(self):
        for key in (digest(1)+':0', digest(17)+':0'):
            self.chain.rows[self.next]['inputs'] = [key]
            with self.assertRaisesRegex(ValueError, 'unreserved'):
                self.review()

    def test_overlapping_grants(self):
        self.policies[1]['authorized_sources'][0] = self.policies[0]['authorized_sources'][0]
        with self.assertRaisesRegex(ValueError, 'overlapping'):
            self.review()

    def test_nonmatching_amount_recipient_and_ceiling(self):
        output = self.chain.transactions[self.next][1]['outputs'][0]
        for key, value in [('scriptPublicKey','another'), ('value',66)]:
            with patch.dict(output, {key:value}), self.assertRaisesRegex(ValueError, 'change or fee'):
                self.review()
        self.policies[0]['maximum_total_fees_sompi'] = 24
        with self.assertRaisesRegex(ValueError, 'exhausted'):
            self.review()

    def test_tail_must_equal_totals_with_exact_types(self):
        self.tail['fees'][3] = False
        with self.assertRaisesRegex(ValueError, 'accounting'):
            self.review()

    def test_no_mixed_or_omitted_parent(self):
        first = dict(sink=digest(1), blue=308, daa=100, virtual=101, transactions=1)
        end = dict(sink=digest(2), blue=309, daa=101, transactions=1,
                   parent=first['sink'], parents=[first['sink']], algo=8)
        with TemporaryDirectory() as root, patch.object(h, 'document', return_value={'before':first}):
            points, packets = h.selected_path(Path(root), first, end)
            self.assertEqual(points, {308:first, 309:end})
            self.assertFalse(packets)
            jumped = dict(end, blue=6051)
            self.assertEqual(h.selected_path(Path(root),first,jumped)[0],{308:first,6051:jumped})
            with self.assertRaisesRegex(ValueError, 'different initial'):
                h.selected_path(Path(root), dict(first, daa=99), end)
            with self.assertRaisesRegex(ValueError, 'different parent'):
                h.selected_path(Path(root), first, dict(end, parent=digest(3)))

    def test_joint_window_binds_only_on_selection(self):
        proposal = dict(rounds=dict(EXEC=dict(vssAndFreezeBlue=[1,2,3,4,5,6],releaseFromDaa=15)))
        current = dict(execWindow=dict(freezeBlue=6,releaseFromDaa=15,jointReadyBlock=None))
        self.assertEqual(h.ready_committee(current,proposal,digest(8),20,19),current)
        self.assertEqual(h.ready_committee(current,proposal,digest(8),20,20)['execWindow']['jointReadyBlock'],digest(8))
        current['execWindow']['jointReadyBlock']=digest(9)
        with self.assertRaises(ValueError):
            h.ready_committee(current,proposal,digest(8),20,18)

    def test_no_partial_six_generation_result(self):
        for n in (True, 0, 7):
            with self.assertRaises(ValueError):
                h.review(None, n)
