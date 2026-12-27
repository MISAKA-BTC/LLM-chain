"""Synthetic G1 admissions. Never launch a process, contact peers, or use key material."""
from contextlib import nullcontext
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock, patch

import test_testnet12_tb1_trial_progress as fixtures
import testnet12_tb1_paired_admission as adm
import testnet12_tb1_paired_recovery as recovery
from testnet12_tb1_trial_progress import issue_once, document


class Payments(TestCase):
    def setUp(self):
        tx = fixtures.transaction()
        tx.update(payload='',outputs=[dict(value=624937500,scriptPublicKey='0002ac') for _ in range(16)])
        self.src = dict(outpoint=tx['inputs'][0]['previousOutpoint'],
                        utxoEntry=dict(amount=10**10,scriptPublicKey='0002ac'))
        self.reserved = dict(source=self.src['outpoint'],feeSompi=10**6,expectedOutputsSompi=[624937500]*16)
        self.packet = dict(transaction=tx,transactionId=adm.carrier.transaction_hash(tx,identifier=True),
                           feeSompi=10**6,mass=102000)

    def test_exact_sixteen(self):
        self.assertEqual(adm.split_packet(self.packet,self.src,self.reserved),
                         adm.carrier.transaction_hash(self.packet['transaction']))

    def test_balanced_substitution_with_new_transaction_id(self):
        for key in ['amount','script','source','count','fee','mass']:
            packet = deepcopy(self.packet)
            tx = packet['transaction']
            if key=='amount':
                tx['outputs'][0]['value'] += 1
                tx['outputs'][1]['value'] -= 1
            if key=='script':
                tx['outputs'][-1]['scriptPublicKey']='0002af'
            if key=='source':
                tx['inputs'][0]['previousOutpoint']['index']+=1
            if key=='count':
                tx['outputs'].pop()
            if key=='fee':
                packet['feeSompi']+=1
            if key=='mass':
                packet['mass']+=1
            packet['transactionId'] = adm.carrier.transaction_hash(tx,identifier=True)
            with self.subTest(key=key),self.assertRaises(ValueError):
                adm.split_packet(packet,self.src,self.reserved)

    def test_real_net_debit_and_single_change(self):
        tx = fixtures.transaction()
        tx.update(subnetworkId='4b'+'00'*19,outputs=[dict(value=1000,scriptPublicKey='0002ac')])
        packet = dict(transactions=[tx],genesis='g',pinned_block='p',source_parent='ancestor')
        payment = dict(point=self.src['outpoint'],output=dict(value=555025,scriptPublicKey='0002ac'),fee_cap=10**6)
        row = dict(sink='p',parent='ancestor')
        def check():
            result = dict(transactionId=adm.carrier.transaction_hash(tx,identifier=True),feeSompi=554025,
                          fundingOutpoint=payment['point'])
            return recovery.funded_tx(packet,result,payment,row,'g',554025)
        self.assertEqual(check(),tx)
        for change in [dict(value=999),dict(value=1000.0),dict(scriptPublicKey='0002aa')]:
            with patch.dict(tx['outputs'][0],change),self.assertRaises(ValueError):
                check()
        with patch.dict(packet,pinned_block='other'),self.assertRaises(ValueError):
            check()

    def test_nonacceptance_is_not_a_receipt(self):
        row = dict(sink='p',virtual=141)
        child = dict(parent='inc',sink='c',daa=141,virtual=142)
        for fault in ['early','lost','sibling','block','stop',None]:
            ctrl = Mock(peers=[Mock()])
            ctrl.transaction.side_effect = [
                dict(state='Accepted' if fault=='early' else 'IncludedAcceptanceUnconfirmed',
                     selected=dict(sink='inc'),includedBlock='inc'),
                dict(state='Pending' if fault=='lost' else 'Accepted',selected=child,
                     receipt=dict(acceptingBlock='s' if fault=='sibling' else 'c'))]
            ctrl.beat.return_value = child
            ctrl.peers[0].call.return_value = dict(block=dict(header=dict(hash='s' if fault=='block' else 'c')))
            guard = Mock(side_effect=[None,ValueError('revoked') if fault=='stop' else None])
            with self.subTest(fault=fault), self.assertRaises(ValueError) if fault else nullcontext():
                result = adm.selected(ctrl,row,self.packet['transaction'],guard)
                self.assertEqual(result[0],child)
            self.assertEqual(ctrl.transaction.call_count,1 if fault in ('early','stop') else 2)
            if ctrl.transaction.call_count==2:
                self.assertIs(ctrl.transaction.call_args.kwargs['receipt'],True)


class Duties(TestCase):
    def setUp(self):
        s = self.s = object.__new__(adm.Admission)
        s.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        s.row,s.native,s.plan,s.wire,s.pins = dict(sink='p'),dict(genesis='g'),{},b'wire',{}
        s.original_state = Mock()
        s.authority = lambda: nullcontext(None)
        self.report = dict(authorities={i:{adm.setup.DUTY:str(i)} for i in range(8)})
        drafts = {}
        self.keys = {}
        for i in range(8):
            home = s.root/f'holder-{i}'
            home.mkdir(mode=0o700)
            issue_once(home/'public.json',{})
            self.keys[adm.bond_path(s.root,i,'owner')] = str(i)
            self.keys[home/'common-87-keys/common-signing-87.seed'] = str(i+8)
            folder = s.root/'unsigned-projection'/str(i)
            folder.mkdir(mode=0o700,parents=True)
            req = dict(authority_id=str(i))
            drafts[i] = {name:adm.canonical(req if name.endswith('prepared.json') else {'i':i})
                         for name in adm.opening.DOCS}
            for name,raw in drafts[i].items():
                adm.retained(folder/name,raw)
        issue_once(s.root/adm.opening.REPORT,self.report)
        self.enterContext(patch.object(adm.setup,'review',return_value=(drafts,self.report)))
        self.identities = self.enterContext(patch.object(adm,'signed_identity'))
        self.enterContext(patch.object(adm,'sponsor_public',side_effect=self.keys.__getitem__))
        self.commands = []
        def cli(*args):
            self.assertEqual(self.identities.call_count,8)
            target = args[args.index('--out')+1]
            i = len(self.commands)
            self.assertEqual(document(s.root/f'duty-intent-{i}.json')['bond'],i)
            self.commands.append(i)
            issue_once(target,dict(i=i))
            return dict(signaturesVerified=True,authorityId=str(i))
        s.cli = cli

    def test_all_pairs_before_first_intent(self):
        self.s.duties(Mock())
        self.assertEqual(self.commands,list(range(8)))
        self.assertTrue((self.s.root/'duty-checked.json').exists())

    def test_last_missing_or_changed_material_has_no_side_effect(self):
        last = self.s.root/'unsigned-projection/7/duty-keys.prepared.json'
        last.write_bytes(b'{}')
        with self.assertRaises(ValueError):
            self.s.duties(Mock())
        self.assertFalse(list(self.s.root.glob('duty-intent-*')))

    def test_repeated_key_rejected_before_first_signature(self):
        self.keys[adm.bond_path(self.s.root,7,'owner')]='0'
        with self.assertRaisesRegex(ValueError,'shared'):
            self.s.duties(Mock())
        self.assertEqual(self.commands,[])

    def test_crash_after_third_intent_is_not_retried(self):
        def crash(path,row):
            issue_once(path,row)
            if path.name=='duty-intent-2.json':
                raise OSError('simulated crash')
        with patch.object(adm,'issue_once',side_effect=crash),self.assertRaises(OSError):
            self.s.duties(Mock())
        self.assertEqual(len(list(self.s.root.glob('duty-intent-*'))),3)
        with self.assertRaisesRegex(ValueError,'stale'):
            self.s.duties(Mock())
        self.assertEqual(self.commands,[0,1])
        self.assertFalse((self.s.root/'duty-checked.json').exists())

    def test_stop_during_review(self):
        self.s.original_state.side_effect = [None,None,ValueError('lost selection')]
        with self.assertRaisesRegex(ValueError,'lost selection'):
            self.s.duties(Mock())
        self.assertEqual(self.commands,[0])


class ColdObservers(TestCase):
    def setUp(self):
        import testnet12_tb1_paired_readback as cold
        self.cold = cold
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()

    def test_changed_delegation(self):
        ids = {}
        for i in range(8):
            home = self.root/f'holder-{i}'
            home.mkdir(mode=0o700)
            ids[i] = {}
            for kind in (adm.setup.DUTY,adm.setup.POLICY,adm.setup.CONTINUE):
                target = home/adm.setup.FILES[kind]
                issue_once(target,dict(profile='fixture',kind=kind,index=i))
                ids[i][kind] = kind+str(i)
                name = f'duty-proof-{i}.json' if kind==adm.setup.DUTY else f'{kind}-receipt-{i}.json'
                issue_once(self.root/name,dict(genesis='g',bond=i,plan='f',authority=ids[i][kind],
                                             signed=adm.digest(target)))
        (self.root/'verify').mkdir(mode=0o700)
        issue_once(self.root/'verify/verify.json',dict(genesis='g',network='devnet-1',phase='verify',
                                                      allSignaturesVerified=True,successors=6,authorities=ids))
        self.assertEqual(len(self.cold.approvals(self.root,'g','f')),24)
        with self.assertRaises(ValueError):
            self.cold.approvals(self.root,'g','other')
        target.write_bytes(b'{}')
        with self.assertRaises(ValueError):
            self.cold.approvals(self.root,'g','f')

    def test_restart_is_observer_only(self):
        for i in range(8):
            home = self.root/f'node-{i+1}'
            home.mkdir(mode=0o700)
            (home/'db').mkdir(mode=0o700)
            issue_once(home/'db/fixture.json',{})
            cfg = dict(build=dict(directory=str(self.root)),profile=['devnet-1'],extra=[],ports=[range(len(adm.local.LISTENERS))]*8)
            argv,env = self.cold.settings(self.root,cfg,i,100)
            self.assertIn('--devnet',argv)
            self.assertEqual('--archival' in argv,i%2==0)
            self.assertFalse(any(a.startswith('--palw') for a in argv))
            self.assertFalse(any('PRODUCER' in k or 'HEARTBEAT' in k for k in env))
        with patch.object(self.cold.local,'command',return_value=['--palw-produce']),self.assertRaises(ValueError):
            self.cold.settings(self.root,cfg,0,100)

    def test_epoch_and_id_rotation_does_not_hide_changed_balances(self):
        view = dict(selectedTip='tip',initialRecovery=dict(state='authorized'),
                    currentGeneration=dict(generation=1,keysRegistered=4))
        prior = dict(peers=list(range(8)),epochs=[0]*8,row=dict(sink='tip'),view=view,origin=100,
                     coins=[{'v':100}],splits=list(range(175)),initial={'stamp':99})
        restored = dict(prior,peers=list(range(8,16)),epochs=[2]*8)
        self.cold.compare(prior,restored)
        for change in [dict(origin=101),dict(peers=[0]*8),dict(coins=[{'v':100.0}]),dict(splits=list(range(174))),
                       dict(view=dict(view,currentGeneration=dict(generation=1,keysRegistered=3))),
                       dict(row=dict(sink='changed'))]:
            with self.subTest(change=change),self.assertRaises(ValueError):
                self.cold.compare(prior,dict(restored,**change))
