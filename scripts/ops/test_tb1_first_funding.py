"""G1 has exactly one source. Exercise the original split without signing."""
from copy import deepcopy
from hashlib import sha256
from pathlib import Path
from unittest import TestCase
from unittest.mock import patch

import test_tb1_paired_inputs as materials
import test_tb1_paired_inventory as fixture
import testnet12_tb1_first_funding as first
import testnet12_tb1_paired_inputs as inputs
import testnet12_tb1_paired_inventory as inv


def rules(n):
    g = n['tb1Generation']
    g['rules']['restart'] = True
    encoded = inputs.generation_bytes(g)
    g['inputSha256'] = sha256(encoded).hexdigest()
    return encoded


class FirstInputs(TestCase):
    def setUp(self):
        materials.Material.setUp(self)
        inputs.retained(self.root/'generation.json', rules(self.n))
        self.args = self.root, self.n, self.wire, self.assets, self.records

    decoder = materials.Material.decoder

    def first(self, guard=lambda:None):
        return inputs.prepare_first(*self.args, guard)

    def check(self, raw):
        return inputs.recheck_first(*self.args, raw, lambda:None)

    def test_no_other_slot(self):
        with patch.object(inputs,'TEXT',None):
            raw = self.first()
            source, plan = self.check(raw)
        self.assertEqual(len(source['jobs']), 1)
        self.assertEqual(self.decode.call_count, 1)
        self.assertEqual(Path(self.decode.call_args.args[0][-1]).name, 'fresh-job-1.txt')
        self.assertEqual(plan['observation'], inputs.FIRST_MODE)
        self.assertEqual(plan['jobs'][0]['watchWindow'],
                         dict(latestExecCloseDaa=276,panelReleaseDaa=285,latestPossibleFinalDaa=292))
        self.assertEqual(len(list(self.dest.iterdir())), 7)
        self.assertFalse((self.dest/'fresh-job-2.txt').exists())
        with self.assertRaises(FileExistsError):
            self.first()
        self.assertEqual(self.decode.call_count, 1)
        with self.assertRaises(ValueError):
            inputs.recheck(*self.args,raw)

    def test_pair_does_not_authorize_first(self):
        raw = inputs.prepare(*self.args,lambda:None)
        with self.assertRaises(ValueError):
            self.check(raw)

    def test_foreign_file(self):
        raw = self.first()
        for name in ('fresh-job-2.txt', 'decoded-2.json', inputs.REPORT, 'unknown'):
            path = self.dest/name
            inputs.retained(path,b'other')
            with self.assertRaisesRegex(ValueError,'inventory'):
                self.check(raw)
            path.unlink()

    def test_mutated_documents(self):
        raw = self.first()
        for path in [*self.dest.iterdir(),self.root/'generation.json',self.root/'economics.json']:
            original = path.read_bytes()
            path.write_bytes(original+b' ')
            with self.subTest(path=path.name),self.assertRaises(ValueError):
                self.check(raw)
            path.write_bytes(original)

    def test_generation_before_files(self):
        self.n['tb1Generation']['firstExecV4Daa'] = 143
        with self.assertRaises(ValueError):
            self.first()
        self.assertFalse(self.dest.exists())
        self.decode.assert_not_called()

    def test_expired_before_call(self):
        with self.assertRaises(TimeoutError):
            self.first(lambda: self.expire())
        self.decode.assert_not_called()

    def expire(self):
        raise TimeoutError

    def test_expired_decoder_output_not_installed(self):
        def guard():
            if self.decode.called:
                self.expire()
        with self.assertRaises(TimeoutError):
            self.first(guard)
        self.assertFalse((self.dest/'decoded-1.json').exists())
        self.assertFalse((self.dest/inputs.FIRST_REPORT).exists())

    def test_sealed_after_replacement(self):
        raw = self.first()
        tok = self.assets.tokenizer
        new = tok.with_suffix('.new')
        new.write_bytes(tok.read_bytes())
        new.replace(tok)
        with self.assertRaises(ValueError):
            self.check(raw)


class Funding(TestCase):
    # Reuse the eight synthetic holders. Never run live dispatch.
    bind = fixture.Reconstruct.bind
    handoff = fixture.Reconstruct.handoff

    def setUp(self):
        fixture.Reconstruct.setUp(self)
        inputs.retained(self.root/'generation.json',rules(self.native))
        self.source['jobs'] = [self.source['jobs'][0]]
        self.plan = inputs._derive(self.root,self.native,self.source,inputs.ONE)
        self.payers = {i:inv.local.dev_address(fixture.public(bytes([40+i]))) for i in inv.PAYERS}
        self.rows = inv.rows(self.root,self.wire,self.native,self.plan,self.payers)
        h,_,m,w = self.rows
        self.payer = inv.local.dev_address(inv.identities(self.wire,self.native)[0][0])
        point = dict(transactionId='7'*128,index=0)
        change = dict(outpoint=point,utxoEntry=dict(isCoinbase=False,amount=10**12))
        chain = inv.jobs.t.unsigned_chain(change,{('8'*128,i) for i in range(174)},h[0]['ownerAddress'],m,w,[6,7])
        self.request = dict(chain=chain,payer=self.payer)

    def test_active_and_preserved(self):
        parts = first.partition(self.plan,*self.rows,self.request)
        self.assertEqual({k:len(v) for k,v in parts.items()},dict(bootstrap=7,initial=21,protected=21))
        self.assertIn('model.providerCloseBlue',parts['initial'])
        self.assertIn('model.providerCloseGreen',parts['protected'])
        self.assertTrue(set(parts['protected']).isdisjoint(parts['initial']))
        self.assertFalse(any(k.startswith('owner7.') for k in parts['initial']))
        self.submit.assert_not_called()

    def test_unexpected_chain(self):
        for key,value in [('maximumSplitFeeSompi',1),('signingEnabled',True),('liveFundingConfirmed',True)]:
            changed = deepcopy(self.request)
            changed['chain'][key] = value
            with self.subTest(key=key),self.assertRaises(ValueError):
                first.partition(self.plan,*self.rows,changed)

    def test_inactive_purpose_changed(self):
        self.request['chain']['requirements'][-1]['address'] = self.payer
        with self.assertRaises(ValueError):
            first.partition(self.plan,*self.rows,self.request)

    def test_foreign_slot(self):
        self.plan['jobs'][0]['producer'] = 7
        with self.assertRaises(ValueError):
            first.partition(self.plan,*self.rows,self.request)


class Restart(TestCase):
    def setUp(self):
        self.before = dict(peers=list('abcdefgh'),epochs=[0]*8,row=dict(sink='a',virtual=154),
                           view=dict(selectedTip='a',initialRecovery=dict(state='authorized'),
                                     currentGeneration=dict(generation=1,keysRegistered=4)),
                           coins=[],splits=list(range(175)),initial={},origin=1)
        self.report = dict(self.before,peers=list('ABCDEFGH'))
        self.active = dict(peers=self.report['peers'],verified=sha256(inputs.canonical(self.report)).hexdigest())

    def test_use_restarted_ids(self):
        first.check_restart(self.before,self.report,self.report['peers'],self.active)
        with self.assertRaises(ValueError):
            first.check_restart(self.before,self.report,self.before['peers'],self.active)

    def test_changed_state(self):
        self.report['coins'] = [1]
        self.active['verified'] = sha256(inputs.canonical(self.report)).hexdigest()
        with self.assertRaises(ValueError):
            first.check_restart(self.before,self.report,self.report['peers'],self.active)

    def test_foreign_attestation(self):
        self.active['verified'] = '0'*64
        with self.assertRaises(ValueError):
            first.check_restart(self.before,self.report,self.report['peers'],self.active)


class SelectedCoins(TestCase):
    def setUp(self):
        self.expected = {f'id:{i}':(100, '0000aa') for i in range(175)}
        splits = [dict(outpoint=p, present=True, isCoinbase=False, blockDaaScore=141,
                       amount=100, scriptVersion=0, scriptHex='aa') for p in self.expected]
        self.request = dict(protected=[('id',i) for i in range(174)],payer='payer',
                            root=dict(outpoint=dict(transactionId='root',index=0),utxoEntry=dict(amount=100)))
        self.report = dict(splits=splits,row=dict(virtual=154),
                           coins=[dict(deepcopy(self.request['root']),address='payer')])

    def test_exact_inventory(self):
        first.check_coins(self.report,self.expected,self.request)

    def test_missing_or_aliased_change(self):
        for coins in ([], self.report['coins']*2, [dict(self.report['coins'][0],address='foreign')]):
            with self.assertRaises(ValueError):
                first.check_coins(dict(self.report,coins=coins),self.expected,self.request)
        self.request['root']['outpoint']['transactionId'] = 'id'
        self.report['coins'][0]['outpoint']['transactionId'] = 'id'
        with self.assertRaises(ValueError):
            first.check_coins(self.report,self.expected,self.request)

    def test_wrong_split(self):
        for k,v in [('present',False),('amount',99),('blockDaaScore',155),('scriptVersion',False),
                    ('scriptHex','ab'),('isCoinbase',True),('outpoint','id:10')]:
            changed = deepcopy(self.report)
            changed['splits'][0][k] = v
            with self.subTest(k=k),self.assertRaises(ValueError):
                first.check_coins(changed,self.expected,self.request)

    def test_missing_protected(self):
        self.request['protected'].pop()
        with self.assertRaises(ValueError):
            first.check_coins(self.report,self.expected,self.request)
