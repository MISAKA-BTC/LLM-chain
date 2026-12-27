"""Fail closed when a converged tip has no corresponding reorg or the evidence changes."""
import copy
import unittest

from testnet12_tb1_fork_fleet import stable_values, verified_block, verify_switch


class ForkTest(unittest.TestCase):
    def setUp(self):
        self.change = dict(removedChainBlockHashes=['x'], addedChainBlockHashes=['a','b','c'])
        self.parent = dict(sink='a', blue=20, virtual=12, timestamp=123)
        self.block = dict(header=dict(hash='b', parentsByLevel=[['a']], powAlgoId=8, blueScore=21,
                                     daaScore=12, timestamp=124),
                          verboseData=dict(hash='b', selectedParentHash='a', isChainBlock=True, transactionIds=['tx']),
                          transactions=[dict(inputs=[], subnetworkId='01'+'00'*19)])

    def test_change_requires_both_paths(self):
        verify_switch(self.change, 'x', list('abc'))
        for short, long in [('y','abc'), ('x','bac'), ('x','bc'), ('x','axc')]:
            with self.assertRaises(ValueError):
                verify_switch(self.change, short, list(long))

    def test_selected_parent_clock_and_body(self):
        self.assertEqual(verified_block(self.block, self.parent), 'b')
        for key, field, value in [('header','parentsByLevel',[['a','x']]), ('header','timestamp',123),
                                  ('header','daaScore',13), ('header','powAlgoId',1),
                                  ('verboseData','isChainBlock',False), ('verboseData','selectedParentHash','x'),
                                  ('transactions','inputs',[{}]), ('transactions','subnetworkId','00'*20)]:
            bad = copy.deepcopy(self.block)
            row = bad[key][0] if key=='transactions' else bad[key]
            row[field] = value
            with self.assertRaises(ValueError, msg=field):
                verified_block(bad, self.parent)

    def test_keep_contract_receipt_and_spend(self):
        a = dict(reads=dict(outpoints=[dict(outpoint='b',amount=4),dict(outpoint='a',amount=2)]),
                 court=dict(nowDaa=12,winnerCourtContract=dict(until=90,paidSplitFilingUsage=dict(evaluatedAtDaa=12,openSlots=0))), award=dict(selectedBlock='x',root='r',receipt=None))
        b = copy.deepcopy(a)
        b['reads']['outpoints'].reverse()
        b['award'].update(selectedBlock='c',root='s')
        b['court']['nowDaa'] = 13
        with self.assertRaises(ValueError):
            stable_values(b)
        b['court']['winnerCourtContract']['paidSplitFilingUsage']['evaluatedAtDaa'] = 13
        self.assertEqual(stable_values(a), stable_values(b))
        for row, key in [('award','receipt'), ('reads','outpoints')]:
            c = copy.deepcopy(b)
            c[row][key] = [] if row=='reads' else 1
            self.assertNotEqual(stable_values(a), stable_values(c))

        b['court']['winnerCourtContract']['until'] += 1
        self.assertNotEqual(stable_values(a), stable_values(b))
        b['court']['winnerCourtContract']['until'] -= 1
        b['court']['winnerCourtContract']['paidSplitFilingUsage']['openSlots'] = 1
        self.assertNotEqual(stable_values(a), stable_values(b))


class SyncTest(unittest.TestCase):
    def test_both_requires_complete_views(self):
        from testnet12_tb1_fork_sync import both
        dag = dict(sink='b', tipHashes=['a', 'b'], virtualParentHashes=['b', 'a'])
        self.assertTrue(both(dag, 'b', 'a'))
        for k, v in (('sink','a'), ('tipHashes',['a']), ('virtualParentHashes',['b']),
                     ('tipHashes',['a','a']), ('virtualParentHashes',['b','a','c'])):
            self.assertFalse(both(dict(dag, **{k:v}), 'b', 'a'))

    def test_fork_plan_has_no_inherited_results(self):
        from testnet12_tb1_fork_plan import plan
        ledger = plan('fork-fixture', dict(genesis='fixture'))
        self.assertEqual(len(ledger['cases']), 46)
        self.assertTrue(all(r['plan'] and r['status']=='NOT_RUN' and not r['evidence']
                            for r in ledger['cases']))

    def test_seal_ignores_only_own_index(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory
        from testnet12_tb1_fork_plan import seal
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root/'nested').mkdir()
            original = seal(root)
            (root/'files.sha256').write_text('index')
            self.assertEqual(seal(root), original)
            (root/'nested/files.sha256').write_text('nested')
            self.assertNotEqual(seal(root), original)
            (root/'alias').symlink_to(root/'nested')
            with self.assertRaises(ValueError):
                seal(root)

    def test_relay_is_explicit_and_separate(self):
        from testnet12_tb1_fork_plan import plan
        for relay in (True, False):
            ledger = plan('sync', dict(forkSession='source', relaySingleHeartbeat=relay))
            self.assertTrue(all(('再搬送' in r['plan']) == relay for r in ledger['cases']))
