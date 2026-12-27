"""Initial generation boundaries and parent lifecycle. All worker and node records are fixtures."""
from contextlib import contextmanager
from types import SimpleNamespace as NS
from unittest import TestCase
from unittest.mock import patch
import os

import test_tb1_first_authority as fixture
import test_tb1_paired_clock as paired
import test_tb1_first_funding as funding
from testnet12_tb1_edge_worker import paired_clock as clock, paired_parent as shared
from testnet12_tb1_edge_worker import first_parent as first, first_authority as auth
from testnet12_tb1_edge_worker.paired_horizon import FirstHorizon, ParentHorizon
from testnet12_tb1_edge_worker.scope import ONE, SINGLE, PAIRED
from testnet12_tb1_trial_progress import issue_once, document, canonical
from testnet12_tb1_trial_pair import SingleJobSession
import testnet12_tb1_first_trial as trial


def calendar():
    data=paired.case(clock.RECEIPT)
    native=data['native']
    g=native['tb1Generation']
    g.update(firstExecV4Daa=142)
    g['rules'].update(activation_daa=141,edge_commitments=['a','b','c'],follow_plan=True)
    funding.rules(native)
    for name,b,lo,hi in [('EXEC',551,277,284),('PANEL',568,285,293),('ROLE',846,425,457)]:
        data['rounds'][name].update(vssAndFreezeBlue=list(range(b-5,b+1)),releaseFromDaa=lo,deadlineExclusiveDaa=hi)
    data.update(generation=1,point=dict(blue=579,daa=289,virtual=290,sink=paired.block(579),parent=paired.block(578)),
                hard_end=320,draw_deadline=312,reservation_expiry=321)
    data['registration'].update(slot=0,open_daa=275,deadline_exclusive_daa=320)
    data['registration']['post_final']['last_final_daa']=291
    for name,b in zip(clock.STAGES,(551,557,559,568,572,573,574,576,578),strict=True):
        data['history'][name]=dict(blue=b,daa=b//2,sink=paired.block(b))
    return data


class Calendar(TestCase):
    def test_first_only(self):
        data=calendar()
        self.assertEqual(clock.review_first(**data).status,'receipt-clock-fits')
        with self.assertRaises(ValueError):
            clock.review(**data)
        for n in (5,6):
            with self.assertRaises(ValueError):
                clock.review_first(**paired.case(clock.RECEIPT,n))

    def test_foreign_contract(self):
        for change in ('slot','freeze','release','old','claim','role'):
            data=calendar()
            if change=='slot':
                data['registration']['slot']=1
            elif change=='freeze':
                data['rounds']['PANEL']['vssAndFreezeBlue'][5]=567
            elif change=='release':
                data['rounds']['EXEC']['deadlineExclusiveDaa']=285
            elif change=='old':
                data['native']['tb1Generation']['rules']['daa_after_start'][1][0]=163
                funding.rules(data['native'])
            elif change=='claim':
                data['history']['EXEC']['blue']-=1
            else:
                data['rounds']['ROLE']['vssAndFreezeBlue'][5]+=1
            with self.subTest(change=change),self.assertRaises(ValueError):
                clock.review_first(**data)

    def test_no_second_slot(self):
        row=calendar()
        n,p=row['native'],row['point']
        plan=dict(genesis=n['genesis'],observation=SINGLE,jobs=[dict(slot=0,producer=6,supplier=4)],
                  roles=dict(originalWindowBounds={'generation0':{}}))
        f=NS(ids=list(range(8)),epochs=[0]*8,source_turns=False,after=n)
        gen=dict(generation=1)
        rounds=NS(fleet=f,point=p,generation=gen,committee=dict(currentGeneration=gen,selectedTip=p['sink'],
                  selectedTipBlueScore=p['blue'],nowDaa=p['daa']))
        owner=NS(plan=plan,bound=False,failed=False,candidate=dict(sourceCommit=clock.SOURCE,genesis=n['genesis']))
        session=NS(f=f,first=1,owner=owner,shape=ONE,sealed=False,pair=None,initial_window=True)
        static=dict(native=n,clock=row['clock'],post=row['post'],plan=plan)
        rt=NS(peers=f.ids,native=n,approved_plan=plan,owner=owner,shape=ONE,bridge=NS(owner=owner,static=static))
        first_clock=FirstHorizon(rt=rt,session=session,rounds=rounds)
        with self.assertRaisesRegex(ValueError,'unassigned job'):
            first_clock._live(1)
        with self.assertRaises(ValueError):
            ParentHorizon(rt=rt,session=session,rounds=rounds)


class Lifecycle(TestCase):
    @classmethod
    def setUpClass(cls):
        fixture.First.setUpClass()
        cls.addClassCleanup(fixture.First.doClassCleanups)

    def setUp(self):
        self.c=c=fixture.First()
        self.addCleanup(c.doCleanups)
        c.setUp()
        self.a=a=c.arrange()
        self.addCleanup(a.close)
        self.enterContext(patch.object(shared,'time',fixture.auth.time))
        self.enterContext(patch.object(trial,'time',fixture.auth.time))
        self.enterContext(patch.object(os,'getpgid',side_effect=lambda x:x))
        self.enterContext(patch.object(shared.runtime,'group_gone',return_value=True))
        self.w=w=auth.FirstWatch(c.root,a,())
        self.active=active=document(a.logs/'active.json')
        self.hb=NS(pid=c.pid,args=['fixture'],poll=lambda:self.hb.returncode,returncode=None)
        self.point=point=dict(sink='c'*128,daa=224,blue=450)
        path=a.logs/'drive/paid-drive-start.json'
        path.write_bytes(canonical(dict(document(path),initial=point)))
        f=NS(ids=active['peers'],source_turns=False,after=c.b['static']['native'],fleet=lambda synced:point)
        self.drive=d=NS(fleet=f,path=a.logs/'drive',root=c.root,rounds=NS(point=point,generation=dict(generation=1)),
                         permit=c.root/'permit',finished=True,failed=False,horizon=NS(receipts_complete=lambda:True))
        self.parent=d.first_parent=first.FirstParent(d,self.hb,w,a.started+7155,lambda:True,active)

    def inputs(self,prep,point):
        c,a=self.c,self.a
        folder,grant=c.grant(a)
        a.bind(approval_dir=folder,approval_sha256=grant,**c.args)
        return c.b,c.o

    def runtime(self,**kw):
        c,a=self.c,self.a
        owner=NS(rounds=self.drive.rounds,single_job=True,generation=1,requests=lambda:0)
        self.session=self.drive.cuts=object.__new__(SingleJobSession)
        self.session.owner=owner
        self.session.first=1
        case=self
        class Worker:
            def __enter__(self):
                a.worker.mkdir(mode=0o700)
                case.assertEqual(a.consume(),self.scope)
                c.boot()
                case.assertEqual(a.current(),self.scope)
                self.history={p.stem:p.read_bytes() for p in a.worker.glob('*.json')}
                pids=document(a.worker/'started.json')['pids']
                self.records=dict(enumerate(pids))
                self.processes={i:NS(pid=pid,returncode=0) for i,pid in self.records.items()}
                return self
            def guard(self):
                return a.current()==self.scope
            def __exit__(self,kind,value,tb):
                c.record('stopped',abnormal=kind is not None,exits={i:0 for i in ONE.order},issues=[],
                         started=7,bound=True,qualification=False)
                self.history['stopped']=(a.worker/'stopped.json').read_bytes()
                c.now+=.1
        r=Worker()
        r.owner,r.shape,r.scope,r.peers=owner,ONE,a.scope,self.active['peers']
        r.approved_plan=c.b['static']['plan']
        return r

    def execute(self,fault=None):
        with patch.object(self.parent,'_inputs',side_effect=self.inputs), \
                patch.object(shared.runtime,'Runtime',side_effect=self.runtime), \
                patch.object(first.receipts,'finish',side_effect=lambda *args:self.c.observation()):
            with self.parent.attach(self.point,object()) as (_,finish,result):
                if fault!='missing':
                    finish(self.session,self.point,{})
                if fault=='repeat':
                    with self.assertRaises(ValueError):
                        finish(self.session,self.point,{})
                if fault=='interrupt':
                    raise KeyboardInterrupt()
                if fault=='change':
                    result['qualification']=True
                if fault=='replaced':
                    path=self.drive.path/'first-job-Final.json'
                    path.write_bytes(path.read_bytes())
                self.hb.returncode=-15
                issue_once(self.parent.exit,dict(pid=self.hb.pid,runningBeforeStop=True,exitCode=-15))
        return result

    def test_full(self):
        result=self.execute()
        self.assertFalse(self.parent.target.exists())
        self.parent.publish(result)
        self.assertFalse(result['sessionComplete'])
        self.assertTrue(result['firstObservationComplete'])
        trial.terminal(self.c.root,result,self.active['verification'],self.drive.fleet.after,self.a.started)
        self.a.close()
        self.assertEqual(self.a.verify_closed(result),self.a.closure)

    def test_no_publish_on_interruption(self):
        with self.assertRaises(KeyboardInterrupt):
            self.execute('interrupt')
        self.assertTrue(document(self.a.worker/'stopped.json')['abnormal'])
        self.assertIsNone(self.parent.result)

    def test_missing(self):
        with self.assertRaises(ValueError):
            self.execute('missing')
        self.assertFalse(self.parent.target.exists())

    def test_repeat(self):
        with self.assertRaises(ValueError):
            self.execute('repeat')
        self.assertIsNone(self.parent.result)

    def test_mutation(self):
        with self.assertRaises(ValueError):
            self.execute('change')

    def test_changed_checkpoint(self):
        with self.assertRaises(ValueError):
            self.execute('replaced')

    def test_wrong_turns(self):
        self.drive.fleet.source_turns=True
        with self.assertRaises(ValueError):
            first.controller(self.drive)

    def test_switch_after_stop(self):
        result=self.execute()
        with patch.dict(os.environ,RETRY_SCOPE=PAIRED),self.assertRaises(ValueError):
            self.parent.publish(result)
        self.assertFalse(self.parent.target.exists())
