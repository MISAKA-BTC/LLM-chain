from copy import deepcopy
from unittest import TestCase

from testnet12_tb1_first_balances import compare


class FirstBalances(TestCase):
    def setUp(self):
        self.point = dict(sink='ab'*64, daa=289, virtual=290, blue=580)
        self.peers = [f'peer{i}' for i in range(4)]
        self.labels = {f'{n:0128x}:0': f'fee{n}' for n in range(21)}
        self.spent = set(list(self.labels)[:16])
        self.original = {k: dict(amount=100+n, scriptPublicKey='0000abcd', blockDaaScore=80, isCoinbase=False)
                         for n, k in enumerate(self.labels)}
        outs = [dict(outpoint=k, present=k not in self.spent, amount=0 if k in self.spent else coin['amount'],
                     blockDaaScore=0 if k in self.spent else 80, isCoinbase=False,
                     scriptVersion=0, scriptHex='' if k in self.spent else 'abcd') for k, coin in self.original.items()]
        self.samples = [dict(peer=p, mark=[0, True, deepcopy(self.point), True],
                             reads=dict(available=True, sink=self.point['sink'], virtualDaa=290, reserveBalances=[],
                                        outpoints=deepcopy(outs))) for p in self.peers]

    def verify(self):
        return compare(self.point, self.labels, self.original, self.spent, self.peers, self.samples)

    def test_all_four_same_selection_unordered_and_no_authority(self):
        self.samples[1]['reads']['outpoints'].reverse()
        result = self.verify()
        self.assertEqual(result['unspentSompi'], sum(range(116, 121)))
        self.assertEqual(result['spentInputCount'], 16)
        for key in ('signingAuthorized', 'qualification', 'publicFinalVerified'):
            self.assertIs(result[key], False)

    def test_changed_coin_spend_and_script(self):
        for index, changes in ((0, {'present': True}), (16, {'amount': 0, 'scriptHex': '00',
                                      'scriptVersion': 1, 'isCoinbase': True, 'blockDaaScore': 81, 'present': False})):
            for key, value in changes.items():
                row = self.samples[-1]['reads']['outpoints'][index]
                old = row[key]
                row[key] = value
                with self.subTest(key=key), self.assertRaisesRegex(ValueError, 'changed first-Job'):
                    self.verify()
                row[key] = old

    def test_all_missing_or_repeated_still_fails(self):
        for sample in self.samples:
            rows = sample['reads']['outpoints']
            rows[-1] = rows[-2]
        with self.assertRaisesRegex(ValueError, 'repeated'):
            self.verify()

    def test_rejects_moved_parent_unstable_import_or_duplicate_observer(self):
        pristine = deepcopy(self.samples)
        for change in (lambda d: d.update(peer=self.peers[0]), lambda d: d['mark'].__setitem__(3, False),
                       lambda d: d['mark'][2].update(blue=581), lambda d: d['reads'].update(virtualDaa=291),
                       lambda d: d['reads'].update(available=1), lambda d: d['reads'].update(sink='cd'*64)):
            self.samples = deepcopy(pristine)
            change(self.samples[3])
            with self.assertRaises(ValueError):
                self.verify()
