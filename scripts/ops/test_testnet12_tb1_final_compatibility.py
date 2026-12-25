"""Artifact and profile separation when restoring an isolated paid Final."""
from copy import deepcopy
from unittest import TestCase

import testnet12_tb1_final_compatibility as compat


def build(tag):
    return dict(commit=tag*40, outputs={
        compat.NODE: dict(embedded=True, sha256=tag*64),
        'misaka': dict(embedded=True, sha256=(tag+'0')*32)})


class Recovery(TestCase):
    def test_candidate_requires_its_own_pins(self):
        candidate = build('a')
        pins = ['a'*40, 'a'*64, 'a0'*32]
        expected = compat.identity(candidate, *pins)
        self.assertEqual(expected['source'], pins[0])
        self.assertEqual(expected['binaries'][compat.NODE], pins[1])
        for i in range(3):
            for change in ('b'+pins[i][1:], pins[i][:-1]):
                wrong = pins[:]
                wrong[i] = change
                with self.subTest(pin=i, value=change), self.assertRaises(ValueError):
                    compat.identity(candidate, *wrong)
        for name in candidate['outputs']:
            wrong = deepcopy(candidate)
            wrong['outputs'][name]['embedded'] = False
            with self.assertRaises(ValueError):
                compat.identity(wrong, *pins)

    def test_both_builds_and_all_contract_fields_survive(self):
        old, new = build('a'), build('b')
        before = dict(build=old, mode='sync', signers=0, heartbeat=False, origin=11,
                      genesis='1'*128, clock='2'*64, profile={'economics.json': '3'*64})
        after = dict(before, build=new)
        compat.same_session(before, after, old, new)
        for key, value in [('genesis', '2'*128), ('clock', '4'*64), ('profile', {}), ('signers', False),
                           ('heartbeat', 0), ('origin', 12), ('mode', 'restart'), ('build', old)]:
            with self.subTest(field=key), self.assertRaises(ValueError):
                compat.same_session(before, dict(after, **{key: value}), old, new)
        with self.assertRaises(ValueError):
            compat.same_session(before, after, new, new)
