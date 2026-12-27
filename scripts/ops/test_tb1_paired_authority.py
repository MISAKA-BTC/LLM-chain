"""File-backed paired authority tests. No workers, sockets, keys or external processes."""
from copy import deepcopy
import os
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from devnet_verification import create
import test_tb1_paired_connection as connection
from test_tb1_paired_trial import inputs, ECONOMICS, jp
from testnet12_tb1_edge_worker import paired_authority as auth
from testnet12_tb1_edge_worker.scope import PAIRED
from testnet12_tb1_paired_inputs import REPORT
from testnet12_tb1_trial_progress import issue_once,canonical
from testnet12_tb1_trial_local import NODE


class AuthorityFixture(unittest.TestCase):
    mode = PAIRED
    kind = auth.Authority
    name = 'paired'
    report = REPORT
    files = staticmethod(auth.review_paths)
    extra = {}

    def derive(self,n,src):
        return jp.derive(n,src,ECONOMICS.read_bytes())[0]

    def active(self,a,g):
        self.binding=auth.verification_binding(a.target,self.root,g,self.commit)
        return dict(sourceTurns=True)

    def grant(self,a):
        return a.approve_pair(**self.args)

    @classmethod
    def setUpClass(cls):
        case=connection.Connection()
        cls.addClassCleanup(case.doCleanups)
        case.setUp()
        cls.bridge,cls.owner,*_=case.connect()

    def setUp(self):
        self.enterContext(patch.dict(os.environ,RETRY_SCOPE=self.mode))
        self.enterContext(patch.object(auth.runtime,'SETUP_SECONDS',3000))
        self.now=123.25
        self.enterContext(patch.object(auth,'time',SimpleNamespace(monotonic=lambda:self.now,
                                               monotonic_ns=lambda:int(1e9*self.now))))
        self.home=home=Path(self.enterContext(TemporaryDirectory())).resolve()
        self.root=root=home/'db'
        self.plan=home/'plan.json'
        self.data=data=create('authority-fixture')
        self.commit=jp.provider.COMMIT
        self.profile=dict(DB=str(root),native=self.commit,genesis=None,jobs=2,maxRequests=3,limits=[3000,7200,45,5554025])
        self.profile.update(self.extra)
        data['profile']=canonical(self.profile).decode()
        for row in data['cases']:
            row['plan']=row['criterion']
        issue_once(self.plan,data)
        self.artifacts=dict(directory=str(home/'build'),commit=self.commit,
                            outputs={NODE:dict(sha256='1'*64),'misaka':dict(sha256='2'*64)})
        opening=dict(build=self.artifacts,plan=auth.digest(canonical(data)))
        issue_once(home/(self.name+'-start.json'),opening)
        driver=Path(__file__).resolve()
        paths=self.files()|{driver}
        self.review=dict(root=str(root),openingSha256=auth.digest(canonical(opening)),driver=str(driver),
                         files={str(p):auth.digest(p.read_bytes()) for p in paths})

    def start(self):
        self.a=self.kind(self.plan,self.root,self.review)
        self.assertTrue(self.a.check_setup())
        return self.a

    def arrange(self):
        a=self.start()
        root=self.root
        for path in (root,a.logs,a.logs/'drive',a.logs/'setup-wallet',root/'job-inputs'):
            path.mkdir(mode=0o700)
        b=self.b=dict(self.bridge,static=deepcopy(self.bridge['static']),cwd=root)
        o=self.o=dict(self.owner,started=a.started,bindings=deepcopy(self.owner['bindings']))
        s=b['static']
        c=s['candidate']
        g=c['genesis']
        s['root']=root
        n,src=inputs(g,self.commit)
        plan=self.derive(n,src)
        s.update(native=n,source=src,plan=plan)
        o['plan_bytes']=auth.encode(plan)
        o['candidate']=c
        c['approvedPlanSha256']=auth.digest(o['plan_bytes'])
        for key,name in (('nodeBinary',NODE),('cliBinary','misaka')):
            c[key]=dict(path=str(self.home/'build/bin'/name),**self.artifacts['outputs'][name])
        auth.runtime.exclusive(root/'economics.json',ECONOMICS.read_bytes())
        auth.runtime.exclusive(a.logs/'approved-paid-plan.json',o['plan_bytes'])
        issue_once(root/'job-inputs'/self.report,src)
        issue_once(root/'paid-input-plan.json',b['funding_plan'])
        issue_once(a.logs/'setup-wallet/confirmed.json',b['report'])
        issue_once(a.target,dict(self.data,profile=canonical(dict(self.profile,genesis=g)).decode()))
        mode=self.active(a,g)
        issue_once(a.logs/'observer-report.json',dict(scope='fixture'))
        peers=b['funding_plan']['peers']
        self.pid=os.getpid()+100
        active=dict(pids=list(range(self.pid+1,self.pid+9)),peers=peers,end=a.started+7200,
            verified=auth.digest((a.logs/'observer-report.json').read_bytes()),verification=self.binding,**mode)
        issue_once(a.logs/'active.json',active)
        reg=dict(heartbeat=self.pid,started=a.started,driveDeadline=a.started+7155,stopDeadline=a.started+7200,
             pid=os.getpid(),driver=a.driver,active=auth.digest(canonical(active)),source=self.commit,genesis=g,
             peers=peers,verified=active['verified'])
        script=Path(auth.__file__).resolve().parent.parent/'testnet12_tb1_paired_metal.py'
        reg.update(manifest=n['manifestSha256'],script=self.review['files'][str(script)])
        intent=dict(origin=a.origin,script=reg['script'],phase='drive',end=a.started+7155,genesis=g)
        reg['intent']=auth.digest(canonical(intent))
        issue_once(a.control/'drive-intent.json',intent)
        issue_once(a.control/'drive-ready.json',dict(pid=self.pid,intent=reg['intent']))
        issue_once(a.logs/'drive/paid-drive-start.json',reg)
        self.args=dict(bridge=b,owner=o)
        return a

    def approve(self):
        a=self.arrange()
        directory,pin=self.grant(a)
        self.assertTrue(a.check_setup())
        self.bound=dict(bridge=dict(self.b,observe=None),owner=dict(self.o,funds=None),
                        approval_dir=directory,approval_sha256=pin)
        return a

    def bind(self):
        a=self.approve()
        a.bind(**self.bound)
        auth.runtime.exclusive(a.logs/'paid-parent-start.json',auth.encode(a.header))
        a.worker.mkdir(mode=0o700)
        return a

    def launch(self):
        a=self.bind()
        self.expected=auth.runtime.independent_scope(self.b,self.o)
        self.assertEqual(a.consume(),self.expected)
        self.assertEqual(a.current(),self.expected)
        return a

    def ready(self,pids=None):
        a=self.a
        auth.runtime.exclusive(a.worker/'started.json',auth.encode(dict(monotonicNs=int(1e9*self.now),
            pids=pids or list(range(self.pid+20,self.pid+32)),qualification=False)))


class Permissions(AuthorityFixture):
    def test_stop(self):
        a=self.launch()
        self.now+=2999
        self.ready()
        self.now+=1
        self.assertEqual(a.current(),self.expected)
        auth.runtime.exclusive(a.worker/'stopped.json',b'stopped')
        result=dict(a.header,driveStartSha256=a.registration,workerStopSha256=auth.digest(b'stopped'))
        a.close()
        a.close()
        self.assertEqual(a.verify_closed(result),auth.digest((a.control/'closed.json').read_bytes()))
        with self.assertRaises(ValueError):
            a.verify_closed(dict(result,workerStopSha256='a'*64))
        with self.assertRaises(ValueError):
            a.current()

    def test_review(self):
        self.review['files'].pop(self.review['driver'])
        with self.assertRaises(ValueError):
            self.start()

    def test_start_receipt_review_required_before_launch(self):
        path = Path(auth.__file__).resolve().parent.parent/'testnet12_tb1_start_receipt.py'
        self.review['files'].pop(str(path))
        with self.assertRaisesRegex(ValueError, 'incomplete paired review'):
            self.start()

    def test_origin_not_renewable(self):
        self.start().close()
        with self.assertRaises(FileExistsError):
            self.start()

    def test_late_setup(self):
        a=self.start()
        self.now+=3000
        with self.assertRaises(ValueError):
            a.check_setup()

    def test_clock(self):
        a=self.start()
        self.now-=1
        with self.assertRaises(ValueError):
            a.check_setup()
        self.now+=2
        with self.assertRaises(ValueError):
            a.check_setup()

    def test_fork(self):
        a=self.start()
        with patch.object(os,'getpid',return_value=a._pid+1), self.assertRaises(ValueError):
            a.check_setup()

    def test_wrong_ledger(self):
        a=self.arrange()
        row=auth.document(a.target)
        row['cases'][45]['plan']='other'
        a.target.write_bytes(canonical(row))
        with self.assertRaises(ValueError):
            a.approve_pair(**self.args)

    def test_changed_during_launch(self):
        a=self.launch()
        row=auth.document(a.target)
        row['cases'][0]['plan']='wrong plan'
        a.target.write_bytes(canonical(row))
        with self.assertRaises(ValueError):
            a.current()

    def test_wrong_process_receipt(self):
        a=self.arrange()
        (a.control/'drive-ready.json').write_bytes(canonical(dict(pid=self.pid+1,intent='a'*64)))
        with self.assertRaisesRegex(ValueError,'changed heartbeat'):
            a.approve_pair(**self.args)

    def test_reused_grant(self):
        a=self.approve()
        with self.assertRaises(ValueError):
            a.approve_pair(**self.args)
        with self.assertRaises(ValueError):
            a.bind(**self.bound)

    def test_other_scope(self):
        a=self.approve()
        self.o['bindings'].popitem()
        with self.assertRaises(ValueError):
            a.bind(**self.bound)

    def test_changed_receipt(self):
        a=self.approve()
        path=a.logs/'setup-wallet/confirmed.json'
        raw=path.read_bytes()
        path.unlink()
        auth.runtime.exclusive(path,raw)
        with self.assertRaises(ValueError):
            a.bind(**self.bound)

    def test_mismatched_runtime(self):
        a=self.bind()
        with patch.object(auth.runtime,'independent_scope',return_value=b'wrong'),self.assertRaises(ValueError):
            a.consume()

    def test_partial_write(self):
        a=self.bind()
        def crash(path,raw):
            path.write_bytes(raw[:11])
            raise OSError('interrupted')
        with patch.object(auth.runtime,'exclusive',crash),self.assertRaises(OSError):
            a.consume()
        with self.assertRaises(ValueError):
            a.consume()
        self.assertEqual((a.control/'consumed.json').stat().st_size,11)

    def test_reused_consumption(self):
        a=self.launch()
        with self.assertRaises(ValueError):
            a.consume()
        with self.assertRaises(ValueError):
            a.current()

    def test_revoke(self):
        a=self.launch()
        (a.control/'REVOKED').touch()
        with self.assertRaises(ValueError):
            a.current()
        (a.control/'REVOKED').unlink()
        with self.assertRaises(ValueError):
            a.current()

    def test_wrong_worker(self):
        a=self.launch()
        self.ready([self.pid]+list(range(self.pid+20,self.pid+31)))
        with self.assertRaises(ValueError):
            a.current()

    def test_no_start(self):
        a=self.launch()
        self.now+=3000
        with self.assertRaisesRegex(ValueError,'paired setup deadline reached before worker startup'):
            a.current()
        with self.assertRaises(ValueError):
            a.current()

    def test_start_record_removed_after_observation(self):
        a=self.launch()
        self.ready()
        self.assertEqual(a.current(),self.expected)
        (a.worker/'started.json').unlink()
        self.now+=3000
        # The retained-file guard runs before the startup deadline check.
        with self.assertRaises(FileNotFoundError) as missing:
            a.current()
        self.assertEqual(Path(missing.exception.filename).name,'started.json')
        with self.assertRaises(ValueError):
            a.current()

    def test_late_start(self):
        a=self.launch()
        self.now+=3000
        self.ready()
        with self.assertRaises(ValueError):
            a.current()

    def test_deadline(self):
        a=self.launch()
        self.ready()
        self.now+=7155
        with self.assertRaises(ValueError):
            a.current()
