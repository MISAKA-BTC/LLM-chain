"""Disposable local records only. No node, signing key, socket or worker."""
import os
from unittest.mock import patch
from contextlib import contextmanager
import test_tb1_paired_authority as paired
import test_tb1_first_funding as funding
import test_tb1_first_inventory as wallet
from testnet12_tb1_edge_worker import first_authority as first
from testnet12_tb1_edge_worker import paired_authority as auth
from testnet12_tb1_edge_worker import paired_watch
from testnet12_tb1_edge_worker.scope import ONE, SINGLE, PAIRED
from testnet12_tb1_trial_progress import issue_once, document, canonical


class First(paired.AuthorityFixture):
    mode = SINGLE
    kind = first.FirstAuthority
    files = staticmethod(first.review_paths)
    name = 'first'
    report = first.FIRST_REPORT
    extra = dict(scope=SINGLE,jobs=1,paid=[1],network='devnet-1',public=False,model='SmolLM2-1.7B')

    @classmethod
    def setUpClass(cls):
        case = wallet.Wallet()
        cls.addClassCleanup(case.doCleanups)
        case.setUp()
        a = case.args
        a['report_pin'] = wallet.pin(case.report)
        s = a['static']
        coins = case.wc._checkpoint(case.request,case.report,a['report_pin'])
        bindings,panel = case.wc._inventory(s,a['manifest'],a['model_rows'],a['verified_public'],
                                             case.request,case.report,coins)
        cls.bridge = dict(static=s,report=case.report,report_pin=a['report_pin'],funding_plan=case.request,
                          launch_base=a['launch_base'],final_node=0)
        cls.owner = dict(bindings=bindings,panel=panel,protected=s['protected'])

    def setUp(self):
        super().setUp()
        auth.time.time_ns = lambda: int(self.now*1e9)
        self.enterContext(patch.object(paired_watch,'time',auth.time))
        self.enterContext(patch.object(paired_watch,'space'))

    def derive(self,n,src):
        funding.rules(n)
        src['jobs'] = src['jobs'][:1]
        native = self.bridge['static']['native']
        for k in ('manifestSha256','consensusParamsId','consensusScheduleId','premineTxid'):
            n[k] = native[k]
        return paired.jp.derive(n,src,paired.ECONOMICS.read_bytes(),first_window=True,single_final=True)[0]

    def active(self,a,g):
        self.binding = first.inventory.binding(a.target,self.root,dict(genesis=g))
        issue_once(self.root/wallet.inv.FIRST_RECORD,dict(scope=SINGLE,genesis=g,verification=self.binding))
        return dict(initialScope=SINGLE)

    def grant(self,a):
        return a.approve_first(**self.args)

    def record(self,name,**data):
        self.now += .001
        auth.runtime.exclusive(self.a.worker/(name+'.json'),auth.encode(dict(data,monotonicNs=int(self.now*1e9))))

    def boot(self,order=ONE.order):
        a = self.a
        pids = list(range(self.pid+20,self.pid+27))
        self.record('claim',scope=a.header['scope'],source=self.commit,genesis=a.header['genesis'],
                    plan=auth.digest(self.o['plan_bytes']))
        for i in order:
            argv = ['dummy',str(i)]
            self.record(f'intent-{i}',index=i,commandSha256=auth.digest(auth.encode(argv)))
            self.record(f'launch-{i}',index=i,pid=pids[i],point='f'*128,argv=argv,scope=a.header['scope'])
        self.record('started',pids=pids,qualification=False)

    def observation(self):
        from test_testnet12_tb1_first_receipt import FirstReceipt
        from testnet12_tb1_edge_worker.receipts import STAGES
        source=FirstReceipt()
        self.addCleanup(source.doCleanups)
        source.setUp()
        a=self.a
        g=a.header['genesis']
        rows=source.rows
        drive=source.drive
        rows[source.session/'after.json'].update(genesis=g,shortCourtProfile=False,deferredAwardProfile=False)
        rows[drive/'generation-1-joint.json'].update(genesis=g,peers=self.b['funding_plan']['peers'])
        source.proof['genesis']=g
        for path,row in rows.items():
            if path.name!='active.json':
                issue_once(self.root/path.relative_to(source.session),row)
        steps=[]
        for stage in STAGES:
            block=source.stages[stage]
            blue=int(block,16)
            record=rows[drive/f'receipts-{blue}.json']
            child=rows[drive/f'view-{blue+1}.json']['row']
            steps.append(dict(stage=stage,blue=blue,included=block,child=child['sink'],daa=child['daa'],
                         receiptSha256=auth.digest(canonical(record)),
                         members={t['transactionId']:t['signedHash'] for t in record['transactions']}))
        checkpoint=dict(version=SINGLE,genesis=g,assignment=source.proof['assignment'],claim=source.proof['claim'],
                        steps=steps,planSha256=auth.digest(self.o['plan_bytes']))
        issue_once(a.logs/'drive/first-job-Final.json',checkpoint)
        from test_tb1_first_court import fixture_record
        pins={}
        for i in (1,3,4):
            stage=steps[i]['stage']
            point=rows[drive/f"view-{steps[i]['blue']+1}.json"]['row']
            snap=fixture_record(stage,point,self.b['funding_plan']['peers'],checkpoint['claim'],g,
                    steps[1]['included'],steps[0]['included'],steps[1]['daa']-1,
                    rows[drive/f"body-{steps[4]['blue']}.json"]['block']['header']['daaScore'])
            issue_once(a.logs/f'drive/first-court-{stage}.json',snap)
            pins[stage]=auth.digest(canonical(snap))
        return dict(selected=child['sink'],blue=child['blue'],daa=child['daa'],requests=0,courtPins=pins,
                    firstReceipt={k:v for k,v in source.proof.items() if k!='genesis'},
                    checkpointSha256=auth.digest(canonical(checkpoint)))

    def finish(self,issues=None):
        a=self.a
        self.record('stopped',abnormal=False,exits={i:0 for i in ONE.order},issues=issues or [],
                    started=7,bound=True,qualification=False)
        heartbeat=dict(pid=self.pid,runningBeforeStop=True,exitCode=0)
        issue_once(a.logs/'drive/heartbeat-exit.json',heartbeat)
        stats=first.lifetime(self.root,a.header,heartbeat,ONE) if not issues else {}
        self.now+=1
        result=dict(a.header,heartbeat=heartbeat,lifetime=stats,driveStartSha256=a.registration,
                    observation=self.observation(),
                    workerStopSha256=auth.digest((a.worker/'stopped.json').read_bytes()),
                    sessionComplete=False,firstObservationComplete=True,qualification=False,settlementVerified=False,
                    publicReproduction=False,finished=self.now)
        auth.runtime.exclusive(a.logs/'paid-parent-result.json',auth.encode(result))
        a.close()
        return result

    def test_complete(self):
        a=self.launch()
        self.assertFalse(hasattr(a,'approve_pair'))
        self.assertFalse(hasattr(auth.Authority,'approve_first'))
        self.boot()
        self.assertEqual(self.expected,a.current())
        self.assertEqual(auth.parse(a.scope)['purpose'],'isolated-devnet-1-first-final-v1')
        result=self.finish()
        self.assertEqual(result['lifetime']['started'],7)
        self.assertEqual(a.verify_closed(result),a.closure)
        for change in (dict(sessionComplete=True),dict(firstObservationComplete=False),
                       dict(settlementVerified=True),dict(publicReproduction=True)):
            with self.assertRaises(ValueError):
                a.verify_closed(dict(result,**change))

    def test_court_snapshot_is_required_at_all_three_edges(self):
        a=self.launch()
        self.boot()
        result=self.finish()
        snap=result['observation']
        self.assertEqual(set(snap['courtPins']),{'Original','G14','Final'})
        with self.assertRaisesRegex(ValueError,'missing first Court'):
            a._check_final(dict(snap,courtPins={}))
        with self.assertRaisesRegex(ValueError,'changed first Court'):
            a._check_final(dict(snap,courtPins=dict(snap['courtPins'],G14='0'*64)))

    def test_resealed_contract_drift(self):
        from testnet12_tb1_first_court import audit
        from testnet12_tb1_first_receipt import review
        import json
        a=self.launch()
        self.boot()
        snap=self.finish()['observation']
        steps=document(a.logs/'drive/first-job-Final.json')['steps']
        report=review(self.root)
        data=a.logs/'drive/first-court-G14.json'
        rows=document(data)
        for row in rows['rows']:
            contract=json.loads(row[1]['viewJson'])
            # Still internally consistent on every reader. Original must disagree.
            contract['winnerCourtContract']['originalDeadlineExclusive']+=1
            row[1]['viewJson']=json.dumps(contract)
        raw=canonical(rows)
        data.write_bytes(raw)
        with self.assertRaisesRegex(ValueError,'changed original Court'):
            audit(self.root,report,steps,dict(snap['courtPins'],G14=auth.digest(raw)))

    def test_winner_whitespace_tampering(self):
        from testnet12_tb1_first_court import audit
        from testnet12_tb1_first_receipt import review
        a=self.launch()
        self.boot()
        snap=self.finish()['observation']
        steps=document(a.logs/'drive/first-job-Final.json')['steps']
        report=review(self.root)
        data=a.logs/'drive/first-court-Final.json'
        data.write_bytes(data.read_bytes()+bytes([10]))
        with self.assertRaisesRegex(ValueError,'changed first Court'):
            audit(self.root,report,steps,snap['courtPins'])

    def test_modified_receipt(self):
        a=self.launch()
        self.boot()
        a.current()
        result=self.finish()
        path=a.logs/'drive/first-job-Final.json'
        data=document(path)
        data['claim']='d'*128
        path.write_bytes(canonical(data))
        with self.assertRaises(ValueError):
            a.verify_closed(result)

    def test_order(self):
        a=self.launch()
        self.boot((1,6,2,3,4,5,0))
        with self.assertRaisesRegex(ValueError,'order'):
            a.current()
        with self.assertRaises(ValueError):
            a.current()

    def test_bad_stop(self):
        a=self.launch()
        self.boot()
        a.current()
        result=self.finish(['live'])
        with self.assertRaisesRegex(ValueError,'shutdown'):
            a.verify_closed(result)

    def test_profile_switch(self):
        a=self.approve()
        with patch.dict(os.environ,RETRY_SCOPE=PAIRED),self.assertRaises(ValueError):
            a.bind(**self.bound)
        with self.assertRaises(ValueError):
            a.bind(**self.bound)

    def test_second_approval(self):
        a=self.approve()
        with self.assertRaises(ValueError):
            self.grant(a)
        with self.assertRaises(ValueError):
            a.bind(**self.bound)

    def test_reused_grant(self):
        a=self.launch()
        with self.assertRaises(ValueError):
            a.consume()

    def test_bad_plan(self):
        a=self.arrange()
        data=document(a.target)
        data['cases'][-1]['plan']='wrong'
        a.target.write_bytes(canonical(data))
        with self.assertRaises(ValueError):
            self.grant(a)

    def test_ledger_switch_after_consume(self):
        a=self.launch()
        data=document(a.target)
        data['cases'][0]['plan']='wrong'
        a.target.write_bytes(canonical(data))
        with self.assertRaises(ValueError):
            a.current()

    def test_missing_genesis_field(self):
        del self.profile['genesis']
        self.data['profile']=canonical(self.profile).decode()
        self.plan.write_bytes(canonical(self.data))
        path=self.home/'first-start.json'
        path.write_bytes(canonical(dict(build=self.artifacts,plan=auth.digest(canonical(self.data)))))
        self.review['openingSha256']=auth.digest(path.read_bytes())
        with self.assertRaisesRegex(ValueError,'initial verification plan'):
            self.start()
        self.assertFalse((self.home/'first-authority').exists())

    def test_other_approval(self):
        (self.home/'paired-authority').mkdir()
        with self.assertRaises(ValueError):
            self.start()

    def test_edited_input(self):
        a=self.arrange()
        self.b['static']['source']['jobs'][0]['sha256']='a'*64
        with self.assertRaises(ValueError):
            self.grant(a)

    def test_payer_switch(self):
        a=self.arrange()
        data=self.o['bindings']
        k,j=list(data)[:2]
        data[k],data[j]=data[j],data[k]
        with self.assertRaises(ValueError):
            self.grant(a)

    def test_paired_inventory(self):
        a=self.launch()
        issue_once(self.root/wallet.inv.RECORD,{})
        with self.assertRaises(ValueError):
            a.current()

    def test_alias(self):
        a=self.launch()
        self.ready([self.pid]+list(range(self.pid+23,self.pid+29)))
        with self.assertRaisesRegex(ValueError,'aliased'):
            a.current()

    def test_twelve(self):
        a=self.launch()
        w=first.FirstWatch(self.root,a,())
        self.ready()
        for check in (a.current,w.guard):
            with self.assertRaises(ValueError):
                check()

    def test_window(self):
        a=self.launch()
        w=first.FirstWatch(self.root,a,())
        self.boot()
        self.now=a.started+7154
        self.assertTrue(w.guard())
        a.current()
        self.now+=1
        for check in (w.guard,a.current):
            with self.assertRaises(ValueError):
                check()

    def test_unready(self):
        a=self.launch()
        w=first.FirstWatch(self.root,a,())
        self.now=a.started+3000
        for check in (w.guard,a.current):
            with self.assertRaises(ValueError):
                check()

    def test_hold(self):
        a=self.launch()
        w=first.FirstWatch(self.root,a,())
        @contextmanager
        def fleet():
            yield dict(peers=self.b['funding_plan']['peers'])
            issue_once(a.logs/'stopped.json',dict(exits=[0]*8,issues=[]))
        with patch.object(os,'kill',side_effect=ProcessLookupError) as gone:
            with w.hold(fleet()):
                self.boot()
                a.current()
                result=self.finish()
            self.assertTrue(w.shutdown)
            self.assertEqual(gone.call_count,8)
        self.assertEqual(a.verify_closed(result),a.closure)
