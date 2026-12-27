"""Unsigned checkpoint fixtures. No external processes, networking or keys."""
from hashlib import sha256
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import time
import unittest
from unittest.mock import Mock, patch

import testnet12_tb1_paired_opening as opening
import testnet12_tb1_paired_startup as startup
from testnet12_tb1_trial_progress import issue_once, document


class Opening(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.rows = []
        for i in range(8):
            home = self.root/f'holder-{i}'
            home.mkdir(mode=0o700)
            self.rows.append(dict(bond=i,root=str(home)))

    def test_check_last_holder_before_first_key(self):
        opening._fresh(self.root,self.rows)
        issue_once(self.root/'holder-7/public.json',{})
        with self.assertRaisesRegex(ValueError,'existing'):
            opening._fresh(self.root,self.rows)
        self.assertFalse(any((self.root/'holder-0').iterdir()))

    def test_interrupted_stage_never_reused(self):
        issue_once(self.root/'projection-start.json',{})
        with self.assertRaisesRegex(ValueError,'stale'):
            opening._fresh(self.root,self.rows)

    def test_relocated_holder(self):
        self.rows[-1]['root'] = self.rows[0]['root']
        with self.assertRaisesRegex(ValueError,'relocated'):
            opening._fresh(self.root,self.rows)

    def fixture(self):
        root = self.root
        out = root/'unsigned-projection'
        out.mkdir(mode=0o700)
        for i in range(8):
            issue_once(root/f'holder-{i}/public.json',dict(index=i))
            (out/str(i)).mkdir(mode=0o700)
            for name in opening.DOCS:
                issue_once(out/str(i)/name,dict(index=i,kind=name))
        for f in ['start.json','before.json','after.json','trial.json','generation.json','economics.json',
                  'paid-genesis-v2.borsh','predecessor.json','template.json',opening.REPORT]:
            issue_once(root/f,{})
        self.funds = dict(rows=[{'amount':10}],cut=dict(selected='tip'))
        self.point = dict(sink='tip',blue=282,daa=140,virtual=141,transactions=1)
        self.plan = dict(proposal=dict(validFromDaa=141))
        issue_once(root/'projected-plan.json',self.plan)
        issue_once(root/'unspent-0.json',self.funds)
        issue_once(root/'projection.json',opening._pin(root,'release','genesis'))
        self.expected = sha256((root/'projection.json').read_bytes()).hexdigest()
        loaded = (dict(build=dict(directory=str(root))),b'wire',dict(genesis='genesis'))
        self.enterContext(patch.object(opening.local,'load_session',return_value=loaded))
        self.enterContext(patch.object(opening.bundle,'verify_tools'))
        self.assemble = self.enterContext(patch.object(opening.prep,'assemble',return_value=(self.plan,{})))

    def reconcile(self,epochs=(0,0,0,0),**fields):
        return opening.reconcile(self.root,'release',self.expected,dict(self.point,**fields),self.funds,list(epochs))

    def test_exact_clocks_balances_and_epochs(self):
        self.fixture()
        self.assertEqual(self.reconcile(),(self.plan,{}))
        for change in [dict(blue=281),dict(virtual=142),dict(virtual=141.0),dict(sink='other'),
                       dict(epochs=[0,0,0,1]),dict(transactions=True),dict(transactions=2)]:
            with self.subTest(change=change), self.assertRaisesRegex(ValueError,'unconfirmed'):
                self.reconcile(**change)
        self.funds['rows'][0]['amount'] += 1
        with self.assertRaisesRegex(ValueError,'unconfirmed'):
            self.reconcile()

    def test_reject_edited_projection_even_if_local_hash_replaced(self):
        self.fixture()
        (self.root/'holder-7/public.json').write_bytes(b'{}')
        (self.root/'projection.json').write_bytes(opening.canonical(opening._pin(self.root,'release','genesis')))
        with self.assertRaisesRegex(ValueError,'changed opening'):
            self.reconcile()
        self.assemble.assert_not_called()

    def test_recomputed_terms_must_match(self):
        self.fixture()
        self.plan['extra'] = 'different'
        with self.assertRaisesRegex(ValueError,'different selected'):
            self.reconcile()

    def test_two_early_observations(self):
        self.fixture()
        issue_once(self.root/'unspent-1.json',self.funds)
        with self.assertRaises(ValueError):
            self.reconcile()

    def run_startup(self, fault=None, *, award=False):
        self.fixture()
        watch = SimpleNamespace(root=self.root,started=time.monotonic())
        self.reserve = self.enterContext(patch.object(startup,'reservations',return_value={}))
        native = dict(genesis='ab'*64)
        self.policy = dict(genesis=native['genesis'], baseDaa=1, longDaa=600, withoutAnchorDaa=600)
        self.peers = [Mock() for _ in range(4)]
        for i, peer in enumerate(self.peers):
            policy = self.policy
            if fault=='all' or (fault=='one' and i==3):
                policy = dict(policy, baseDaa=10)
            if fault=='old':
                policy = None
            doc = dict(kind='palwFenceSchedule', network='devnet-1', version=1, nowDaa=141, coinbaseSpendPolicy=policy)
            peer.call.return_value = dict(available=True, found=True, nowDaa=141, viewJson=json.dumps(doc))
        if fault=='duplicate':
            self.peers[3] = self.peers[0]
        if fault=='timeout':
            self.peers[3].call.side_effect = TimeoutError()
        ctrl = Mock(cfg={},after=native,epochs=[0]*4,peers=self.peers)
        first = dict(self.point,blue=281,sink='first')
        ctrl.advance.return_value = dict(selected=first)
        ctrl.beat.return_value = dict(self.point,blue=283) if fault=='skip' else self.point
        ctrl.fleet.side_effect = [first,self.point,dict(self.point,sink='moved') if fault=='moved' else self.point]
        miner = Mock()
        miner.poll.return_value = 1 if fault=='lost' else None
        with patch.object(startup,'Startup',return_value=ctrl), \
             patch.object(startup.local,'observe',return_value=dict(selected='first')), \
             patch.object(startup.local,'verify_funds',side_effect=[self.funds,{} if fault=='late' else self.funds]):
            startup.confirm(watch,{},b'wire',native,'release',self.expected,miner,lambda:None,source_turns=award)
        ctrl.beat.assert_called_once_with(first,60)

    def test_pre_funding_stop(self):
        self.run_startup()
        result = document(self.root/'opening.json')
        self.assertNotIn('coinbaseSpendPolicy',result)
        for peer in self.peers:
            peer.call.assert_not_called()
        self.assertEqual((result['signatures'],result['sent']),(0,0))
        self.assertEqual(document(self.root/'plan.json'),self.plan)

    def test_pre_funding_award_policy(self):
        self.run_startup(award=True)
        for peer in self.peers:
            peer.call.assert_called_once_with('getPalwFenceSchedule',dict(view='fence-schedule',key=''))
        self.assertEqual(document(self.root/'opening.json')['coinbaseSpendPolicy'], self.policy)
        self.reserve.assert_called_once()

    def test_pre_funding_failures_never_reserve(self):
        for fault in ('old','all','one','duplicate','timeout','moved'):
            with self.subTest(fault=fault), TemporaryDirectory() as path:
                self.root = Path(path).resolve()
                for i in range(8):
                    (self.root/f'holder-{i}').mkdir(mode=0o700)
                with self.assertRaises((ValueError,TimeoutError)):
                    self.run_startup(fault,award=True)
                self.reserve.assert_not_called()
                self.assertFalse((self.root/'reserved-inputs.json').exists())
                self.assertFalse((self.root/'opening.json').exists())

    def test_final_reread_before_handoff(self):
        with self.assertRaisesRegex(ValueError,'after review'):
            self.run_startup('late')
        self.assertFalse((self.root/'opening.json').exists())

    def test_skipped_blue(self):
        with self.assertRaisesRegex(ValueError,'nonconsecutive'):
            self.run_startup('skip')

    def test_lost_miner(self):
        with self.assertRaisesRegex(ValueError,'heartbeat'):
            self.run_startup('lost')


class Reservations(unittest.TestCase):
    def setUp(self):
        from test_testnet12_tb1_isolated_holders import PremineTest
        h = startup.local.holders
        fixture = PremineTest()
        fixture.setUp()
        self.wire = fixture.wire
        self.native = dict(fixture.profile,capacityPolicy=h.tb.ADOPTED_STAGE_POLICY_ID)
        seats,_ = h.roster(self.wire,self.native,dict.fromkeys(range(4)))
        self.plan = dict(installed=self.native,successors=6,payer=dict(fee_cap=10**6),
                         candidates=[dict(bond=i,material={}) for i in range(8)],
                         proposal=dict(validFromDaa=141,seats=seats))
        self.row = dict(blue=282,virtual=141,sink='selected')
        cut = dict(selected='selected',blue=282,virtualDaa=141,matchingPeers=4,signingAuthorized=False,
                   submitted=False,preparation='absent',recovery='absent',
                   allocation=h.intact_premine(self.wire,self.native,fixture.rows))
        self.verified = dict(rows=fixture.rows[::-1],cut=cut,signingAuthorized=False,submitted=False)

    def check(self):
        return startup.reservations(self.wire,self.native,self.plan,self.row,self.verified)

    def test_separate_inputs_even_when_rows_reversed(self):
        part = self.check()
        self.assertEqual(part['payments']['recovery']['point']['index'],40)
        for i,s in enumerate(part['splits']):
            self.assertEqual(part['payments'][f'bond-{i}']['point']['index'],45+i)
            self.assertEqual((s['owner'],s['source']['index']),(i,41+i))
            self.assertEqual(s['expectedOutputsSompi'],[624937500]*16)
            self.assertEqual(sum(s['expectedOutputsSompi'])+s['feeSompi'],s['inputSompi'])
        self.assertFalse(any(part[k] for k in ('signingAuthorized','liveQuoteConfirmed','submitted')))

    def test_checkpoint_substitution(self):
        for change in [dict(blue=281),dict(virtualDaa=141.0),dict(selected='other'),dict(matchingPeers=3),
                       dict(preparation='started'),dict(submitted=True)]:
            with self.subTest(change=change), patch.dict(self.verified['cut'],change), self.assertRaises(ValueError):
                self.check()

    def test_changed_seat_or_owner_input(self):
        with patch.dict(self.plan['proposal']['seats'][0],operator='changed'), self.assertRaises(ValueError):
            self.check()
        self.verified['rows'][0]['utxoEntry']['amount'] -= 1
        with self.assertRaises(ValueError):
            self.check()
