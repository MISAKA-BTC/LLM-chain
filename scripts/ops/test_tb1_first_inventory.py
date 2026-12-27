"""Private setup without worker launch, network or signing."""
from hashlib import sha256
import os
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

import test_tb1_paired_inventory as fixture
import test_tb1_first_funding as first
from test_testnet12_tb1_edge_worker import fixture as worker_fixture
from testnet12_tb1_edge_worker.scope import PAIRED, FIRST_MODE, FIRST_TURNS
from testnet12_tb1_trial_progress import canonical, issue_once, document
import testnet12_tb1_first_inventory as handoff
import testnet12_tb1_paired_inventory as inv
import testnet12_tb1_paired_inputs as inputs

pin = inv.jobs.funding.pin


class Staged(TestCase):
    bind = fixture.Reconstruct.bind
    handoff = fixture.Reconstruct.handoff

    def setUp(self):
        fixture.Reconstruct.setUp(self)
        self.enterContext(patch.dict(os.environ, RETRY_SCOPE=FIRST_MODE))
        root = self.root
        self.dest = root/'job-inputs'
        (self.dest/inputs.REPORT).unlink()
        native = self.native
        inputs.retained(root/'generation.json', first.rules(native))
        self.cfg['profile'].extend([native['manifestSha256'], str(root/'economics.json')])
        self.cfg['extra'] = ['--tb1-generation-rules', str(root/'generation.json'),
                             native['tb1Generation']['inputSha256']]
        issue_once(root/'start.json', self.cfg)
        issue_once(root/'after.json', native)
        assets = inputs.Assets(**{k:root/k for k in inputs.PINS})
        for k in inputs.PINS:
            p = getattr(assets,k)
            p.write_bytes(k.encode())
            p.chmod(0o700)
        self.enterContext(patch.dict(inputs.PINS, {k:sha256(k.encode()).hexdigest() for k in inputs.PINS}))
        self.enterContext(patch.object(inputs,'OPENING',sha256(self.wire[85812:]).hexdigest()))
        for k,raw in inputs._materials(self.wire,assets,inputs.ONE).items():
            inputs.retained(self.dest/k,raw)
        source = inputs._source(self.dest,native,assets,inputs.ONE)
        issue_once(self.dest/'decoded-1.json',source['jobs'][0]['geometry'])
        issue_once(self.dest/inputs.FIRST_REPORT, source)
        self.args = self.watch,self.cfg,self.wire,native,assets,inputs.verify(assets),canonical(source)
        from devnet_verification import create
        self.ledger = root/'verification.json'
        self.data = create('first-fixture')
        self.profile = dict(scope=FIRST_MODE, jobs=1, paid=[1], model='SmolLM2-1.7B', maxRequests=3,
                            limits=[3000,7200,45,5554025], DB=str(root), genesis=native['genesis'],
                            native=inv.jobs.provider.COMMIT, network='devnet-1', public=False)
        if FIRST_TURNS:
            self.profile['sourceTurns'] = True
        self.data['profile'] = canonical(self.profile).decode()
        for row in self.data['cases']:
            row['plan'] = 'offline handoff '+row['id']
        issue_once(self.ledger,self.data)
        self.funding_path = root/'paid-input-plan.json'
        self.review = self.enterContext(patch.object(handoff.funding,'review', side_effect=self.checked))
        self.rebuild = self.enterContext(patch.object(inv.opening,'review_paid',side_effect=self.rebuilt))

    def checked(self,root,native,wire,assets,records,approved,guard,*,funded_sha256,peers,payers):
        guard()
        source,plan=inputs.recheck_first(root,native,wire,assets,records,approved,guard)
        rows=inv.rows(root,wire,native,plan,payers)
        h,_,m,w=rows
        point=dict(transactionId='7'*128,index=0)
        change=dict(outpoint=point,utxoEntry=dict(isCoinbase=False,amount=10**12))
        chain=inv.jobs.t.unsigned_chain(change,{('8'*128,i) for i in range(174)},
                                       h[0]['ownerAddress'],m,w,[6,7])
        self.request=dict(chain=chain,payer=inv.local.dev_address(inv.identities(wire,native)[0][0]))
        return dict(planSha256=pin(plan),sourceSha256=pin(source),fundingSha256=pin(self.request),
                    purposes=handoff.funding.partition(plan,*rows,self.request))

    def rebuilt(self,*args):
        return self.request

    def prepare(self,staged):
        logs=self.root/'runtime'
        if not logs.exists():
            logs.mkdir(mode=0o700)
            issue_once(logs/'active.json',dict(initialScope=FIRST_MODE, **({'sourceTurns':True} if FIRST_TURNS else {}),
                verification=document(self.root/inv.FIRST_RECORD)['verification']))
        return handoff.prepare(*self.args,staged=staged,funded='4'*64,peers=self.peers,ledger=self.ledger)

    def test_round_trip(self):
        staged=handoff.stage(*self.args,ledger=self.ledger)
        item=self.prepare(staged)
        self.assertEqual(item.plan_pin,pin(document(self.funding_path)))
        self.assertEqual(item.plan['observation'],FIRST_MODE)
        self.assertEqual(len(item.plan['jobs']),1)
        self.assertEqual(len(item.worker_rows),40)
        self.assertFalse((self.root/inv.RECORD).exists())
        self.assertFalse((self.dest/'fresh-job-2.txt').exists())
        self.submit.assert_not_called()
        with self.assertRaises(ValueError):
            self.prepare(staged)

    def test_wrong_mode_before_creation(self):
        with patch.dict(os.environ,RETRY_SCOPE=PAIRED),self.assertRaises(ValueError):
            handoff.stage(*self.args,ledger=self.ledger)
        self.assertFalse(inv.payer_path(self.root,0).exists())

    def test_no_repeated_custody(self):
        handoff.stage(*self.args,ledger=self.ledger)
        with self.assertRaises(ValueError):
            handoff.stage(*self.args,ledger=self.ledger)

    def test_reject_paired_before_creation(self):
        for path in (self.root/inv.RECORD, self.dest/inputs.REPORT):
            issue_once(path,self.source)
            with self.subTest(path=path),self.assertRaises(ValueError):
                handoff.stage(*self.args,ledger=self.ledger)
            self.assertFalse(inv.payer_path(self.root,0).exists())
            path.unlink()

    def test_invalid_approval(self):
        with self.assertRaises(ValueError):
            handoff.stage(*self.args[:-1],canonical(self.source),ledger=self.ledger)
        self.assertFalse(inv.payer_path(self.root,0).exists())

    def test_changed_custody(self):
        staged=handoff.stage(*self.args,ledger=self.ledger)
        inv.payer_path(self.root,7).write_bytes(b'x'*32)
        with self.assertRaises(ValueError):
            self.prepare(staged)
        self.review.assert_not_called()

    def test_changed_stage(self):
        staged=handoff.stage(*self.args,ledger=self.ledger)
        with self.assertRaises(ValueError):
            self.prepare(staged+b' ')
        self.review.assert_not_called()

    def test_other_material_on_restart(self):
        staged=handoff.stage(*self.args,ledger=self.ledger)
        inputs.retained(self.dest/'fresh-job-2.txt',b'Green')
        with self.assertRaises(ValueError):
            self.prepare(staged)
        self.review.assert_not_called()

    def test_revoke_on_return(self):
        staged=handoff.stage(*self.args,ledger=self.ledger)
        def stop(*args):
            (self.root/'STOP').touch()
            return self.request
        self.rebuild.side_effect=stop
        with self.assertRaises(ValueError):
            self.prepare(staged)
        self.assertFalse(self.funding_path.exists())

    def test_changed_unsigned_request(self):
        staged=handoff.stage(*self.args,ledger=self.ledger)
        self.rebuild.side_effect=lambda *args:dict(self.request,payer='foreign')
        with self.assertRaises(ValueError):
            self.prepare(staged)
        self.assertFalse(self.funding_path.exists())

    def test_raced_publication(self):
        staged=handoff.stage(*self.args,ledger=self.ledger)
        def race(*args):
            issue_once(self.funding_path,self.request)
            return self.request
        self.rebuild.side_effect=race
        with self.assertRaises(FileExistsError):
            self.prepare(staged)

    def test_pair_ledger_or_missing_row(self):
        for change in [dict(scope=PAIRED,jobs=2,paid=[5,6]),dict(jobs=True),dict(public=True),
                       dict(maxRequests=4),dict(genesis='e'*128),dict(DB='elsewhere'),{}]:
            self.data['profile']=canonical(dict(self.profile,**change)).decode()
            if not change:
                self.data['cases'].pop()
            self.ledger.write_bytes(canonical(self.data))
            with self.subTest(change=change),self.assertRaises(ValueError):
                handoff.stage(*self.args,ledger=self.ledger)
        self.assertFalse(inv.payer_path(self.root,0).exists())

    def test_ledger_changed_after_stage(self):
        staged=handoff.stage(*self.args,ledger=self.ledger)
        self.data['cases'][0]['plan']+=' changed'
        self.ledger.write_bytes(canonical(self.data))
        with self.assertRaises(ValueError):
            self.prepare(staged)
        self.review.assert_not_called()

    def test_ledger_changed_at_handoff(self):
        staged=handoff.stage(*self.args,ledger=self.ledger)
        def change(*args):
            self.data['cases'][-1]['plan']+=' changed'
            self.ledger.write_bytes(canonical(self.data))
            return self.request
        self.rebuild.side_effect=change
        with self.assertRaises(ValueError):
            self.prepare(staged)
        self.assertFalse(self.funding_path.exists())


    def test_refuse_paired_observers(self):
        staged=handoff.stage(*self.args,ledger=self.ledger)
        logs=self.root/'runtime'
        logs.mkdir(mode=0o700)
        issue_once(logs/'active.json',dict(initialScope=FIRST_MODE,**({} if FIRST_TURNS else {'sourceTurns':True}),
            verification=document(self.root/inv.FIRST_RECORD)['verification']))
        with self.assertRaises(ValueError):
            self.prepare(staged)
        self.review.assert_not_called()

    def test_requires_staged_ledger_at_restart(self):
        handoff.stage(*self.args,ledger=self.ledger)
        with self.assertRaises(ValueError):
            handoff.restart_binding(None,self.root,self.native)
        other=self.root/'other.json'
        issue_once(other,self.data)
        with self.assertRaises(ValueError):
            handoff.restart_binding(other,self.root,self.native)

    def test_stopped_during_handoff(self):
        staged=handoff.stage(*self.args,ledger=self.ledger)
        def stop(*args):
            issue_once(self.root/'runtime/stopped.json',dict(exits=[0]*8))
            return self.request
        self.rebuild.side_effect=stop
        with self.assertRaises(ValueError):
            self.prepare(staged)
        self.assertFalse(self.funding_path.exists())


class Wallet(TestCase):
    def setUp(self):
        from testnet12_tb1_edge_worker import worker_connection
        self.wc = worker_connection
        home = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.args = a = worker_fixture(home, b'MSKPDV09')
        self.plan = plan = a['static']['plan']
        self.request = p = a['funding_plan']
        self.report = h = a['report']
        # Use the current model labels. The shared legacy fixture uses plain stage names.
        for i,model in enumerate(a['model_rows'],1):
            label = 'model.' + model['stage']
            p['chain']['purposes'][i] = model['label'] = label
            p['chain']['requirements'][i]['label'] = h['receipts'][i]['label'] = label
            h['confirmed']['outputs'][i].update(label=label,sourceLabel=label)
        h['planSha256'] = pin(p)
        plan.update(observation=FIRST_MODE, jobs=[plan['jobs'][0]],
                    roles=dict(originalWindowBounds={'generation0':{}}))
        self.expected = pin(p)

    def reconcile(self,daa=225):
        return handoff.confirmed(self.plan,self.request,self.report,request_pin=self.expected,
                                 report_pin=pin(self.report),selected_daa=daa)

    def test_original_21(self):
        audit = self.reconcile()
        self.assertEqual((len(audit['held']),len(audit['active'])), (21,21))
        self.assertFalse(set(audit['held']) & set(audit['active']))
        self.assertFalse(audit['reserved'] or audit['signingAuthorized'] or audit['qualification'])

    def test_moved_network(self):
        self.request['identity']['network']='testnet-12'
        self.expected = self.report['planSha256'] = pin(self.request)
        with self.assertRaises(ValueError):
            self.reconcile()

    def test_unrelated_plan(self):
        self.expected='0'*64
        with self.assertRaises(ValueError):
            self.reconcile()

    def test_receipt_order(self):
        self.report['receipts'][2:4] = self.report['receipts'][2:4][::-1]
        with self.assertRaises(ValueError):
            self.reconcile()

    def test_late_held_receipt(self):
        with self.assertRaises(ValueError):
            self.reconcile(207)

    def test_changed_payer(self):
        self.report['confirmed']['outputs'][-1]['address']='other'
        with self.assertRaises(ValueError):
            self.reconcile()

    def test_output_alias(self):
        rows=self.report['confirmed']['outputs']
        rows[-1]['transactionId']=rows[10]['transactionId']
        with self.assertRaises(ValueError):
            self.reconcile()

    def test_duplicate_purpose(self):
        p=self.request
        p['chain']['requirements'][-1]['label']=p['chain']['purposes'][-1]=p['chain']['purposes'][10]
        self.expected=self.report['planSha256']=pin(p)
        with self.assertRaises(ValueError):
            self.reconcile()

    def test_every_protected_assignment(self):
        a=self.args
        coins=self.wc._checkpoint(self.request,self.report,pin(self.report))
        bindings,panel=self.wc._inventory(a['static'],a['manifest'],a['model_rows'],a['verified_public'],
                                            self.request,self.report,coins)
        def check(rows):
            handoff.check_worker(a['static'],self.request,self.report,225,coins,rows,panel)
        check(bindings)
        key,other=list(bindings)[:2]
        swapped=dict(bindings)
        swapped[key],swapped[other]=swapped[other],swapped[key]
        with self.assertRaises(ValueError):
            check(swapped)
        provider=next(iter(panel))
        panel[provider],bindings[key]=bindings[key],panel[provider]
        with self.assertRaises(ValueError):
            check(bindings)
        panel[provider],bindings[key]=bindings[key],panel[provider]
        for held in self.reconcile()['held']:
            swapped=dict(bindings)
            swapped[held]=swapped.pop(key)
            with self.subTest(held=held),self.assertRaises(ValueError):
                check(swapped)
        a['static']['requirements']['protectedOutpoints'].pop()
        with self.assertRaises(ValueError):
            check(bindings)
