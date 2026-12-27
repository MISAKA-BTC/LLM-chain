"""Original-process, single-use authorization for a reviewed isolated run."""
from contextlib import contextmanager
import math
import os
from pathlib import Path
import stat
from threading import Lock
import time

from testnet12_public_fence_preflight import digest64, require
from testnet12_tb1_trial_progress import canonical, decode, document
from testnet12_tb1_trial_source import verification_binding
from . import job_plan, worker_connection
from .scope import layout, ONE, FIRST_MODE
from .paired_parent import PAIR, digest, encode, require_profile, runtime
from .paid_observer import Pins, parse, same, metadata


def _sha(value):
    return type(value) is str and len(value)==64 and all(c in '0123456789abcdef' for c in value) and int(value,16)


def _project(root, started, artifacts, bridge, owner, shape):
    """Project the approved inputs separately from Runtime's requested scope."""
    s = bridge['static']
    c, plan, source, native = (s[k] for k in ('candidate','plan','source','native'))
    launch = bridge['launch_base']
    jobs = source['jobs']
    peers = bridge['funding_plan']['peers']
    genesis, commit = c['genesis'], artifacts['commit']
    require(same(started,owner['started']) and root == Path(s['root']) == Path(bridge['cwd'])
            and same(c,owner['candidate']) and c['profile'][0]==native['network']=='devnet-1'
            and digest64(genesis) and genesis==source['genesis']==plan['genesis']==native['genesis']
            ==launch['genesis']==bridge['report']['confirmed']['genesis']
            and commit==job_plan.provider.COMMIT==c['sourceCommit']==native['build']['sourceCommit']
            ==source['candidate']==launch['sourceCommit']
            and native['build']['privateIntegrationConfig'] is native['build']['privateIntegrationClock'] is True,
            'different paired identity')
    from testnet12_tb1_trial_local import NODE
    for key, name in (('nodeBinary',NODE),('cliBinary','misaka')):
        require(same(c[key],dict(path=str(Path(artifacts['directory'])/'bin'/name),
                                 sha256=artifacts['outputs'][name]['sha256'])), 'different reviewed binary')
    require(encode(plan)==owner['plan_bytes'] and c['approvedPlanSha256']==digest(encode(plan))
            and layout(plan)==shape and len(plan['jobs'])==len(jobs)==shape.jobs and same(plan['maximumRequestsTotal'],3)
            and plan['model']['classId']==job_plan.SMOL and source['sha256']==job_plan.ARTIFACT
            and all(j['geometry']['class']==job_plan.SMOL and _sha(j['sha256']) for j in jobs)
            and len({j['sha256'] for j in jobs})==shape.jobs and same(bridge['final_node'],0)
            and len(peers)==len(set(peers))==8 and all(type(p) is str and p for p in peers)
            and len(owner['bindings'])==shape.fees and len(owner['panel'])==shape.jobs
            and owner['bindings'].keys().isdisjoint(owner['panel']), 'wrong pair or roster')
    if shape == ONE:
        require(plan['observation']==FIRST_MODE and jobs[0]['sha256']==digest(b'Blue')
                and same(jobs[0]['geometry']['jobTokenIds'],[23390]), 'foreign first input')
        from .scope import FIRST_TURNS
        purpose='isolated-devnet-1-first-award-v1' if FIRST_TURNS else 'isolated-devnet-1-first-final-v1'
    else:
        require(shape==PAIR and 'observation' not in plan, 'foreign pair')
        purpose='isolated-devnet-1-paid-two-job'
    return encode(dict(purpose=purpose,root=str(root),sourceCommit=commit,
        genesis=genesis,candidateSha256=digest(encode(c)),approvedPlanSha256=digest(owner['plan_bytes']),
        reportSha256=bridge['report_pin'],launchSha256=digest(encode(launch)),started=started,
        observers=peers,finalNode=0,sourceSha256=digest(encode(source)),modelClass=job_plan.SMOL,
        jobs=[j['sha256'] for j in jobs],maximumRequests=3,setupSeconds=3000,totalSeconds=7200,
        stopReserveSeconds=45,dedicatedEstimateSompi=5554025,
        bindingsSha256=digest(encode(sorted(owner['bindings'].items()))),
        panelSha256=digest(encode(sorted(owner['panel'].items()))),protectedSha256=digest(encode(owner['protected']))))


def _scope(root, started, artifacts, bridge, owner):
    return _project(root, started, artifacts, bridge, owner, PAIR)


def review_paths():
    here = Path(__file__).resolve().parent
    repo = here.parents[2]
    return {repo/'AGENTS.md',repo/'docs/devnet/verification-46.md',repo/'scripts/drills/devnet_verification.py',
                *here.glob('*.py'), *here.parent.glob('testnet12_tb1_paired_*.py'),
                here.parent/'testnet12_tb1_trial_rounds.py',here.parent/'testnet12_tb1_start_receipt.py',
                here.parent/'testnet12_tb1_trial_progress.py',here.parent/'testnet12_tb1_continuous_audit.py',
                here.parent/'testnet12_tb1_edge_runtime.py',here.parent/'testnet12_tb1_trial_limits.py',
                here.parent/'testnet12_tb1_edge_restart.py',here.parent/'testnet12_tb1_service_payments.py',
                here.parent/'testnet12_tb1_trial_source.py',here.parent/'t13_order_watch.py'}


def _review(pins, review, opening, root, *, extra=()):
    """The caller supplies a pre-reviewed manifest, never derived from a worker request."""
    required=review_paths() | set(extra)
    driver = Path(review['driver'])
    files = review['files']
    require(set(review)=={'driver','files','openingSha256','root'} and review['root']==str(root)
            and review['openingSha256']==digest(opening)
            and required|{driver} <= {Path(k) for k in files}, 'incomplete paired review')
    for name,pin in files.items():
        path=Path(name)
        require(str(path)==name and (path.suffix=='.py' or path in required)
                and _sha(pin) and digest(pins.read(path))==pin, 'unreviewed paired driver or source')
    return files[str(driver)]


class _SessionAuthority:
    def _review_extra(self,plan):
        return ()

    def _check_opening(self,plan):
        pass

    def _check_stop(self,result):
        pass

    def __init__(self,plan,root,review):
        self._profile()
        self._begin=self._last=time.monotonic()
        self._pid=os.getpid()
        self._lock=Lock()
        self._state='sealed'
        self.root,self.logs,self.worker=root,root/'runtime',root/'paid-worker-runtime'
        self.control=plan.parent/(self._name+'-authority')
        self.target=plan.parent/'verification.json'
        self._pins=Pins()
        self._dirs={}
        self._ledger=None
        self._ready=False
        self._attest=False
        for path in (plan.parent,root.parent):
            self._directory(path)
        require(not os.path.lexists(root) and not self.control.is_relative_to(root)
                and not root.is_relative_to(self.control), 'reused or overlapping private root')
        raw=self._read(plan.parent/(self._name+'-start.json'))
        self.driver=_review(self._pins,review,raw,root,extra=self._review_extra(plan))
        opening=parse(raw)
        self.artifacts=opening['build']
        self.original=parse(self._pins.read(plan))
        require(raw==canonical(opening) and opening['plan']==digest(canonical(self.original))
                and self.artifacts['commit']==job_plan.provider.COMMIT, 'different original plan')
        self._check_opening(plan)
        self.control.mkdir(mode=0o700)
        self._directory(self.control)
        self.origin=self._write('origin',dict(started=self.started,pid=self._pid,root=str(root),
            driver=self.driver,reviewSha256=digest(encode(review)),openingSha256=digest(raw)))
        self._state='origin'
        self.check_setup()

    @property
    def started(self):
        return self._begin

    def _directory(self,path):
        ident=runtime.directory_id(path)
        require(self._dirs.setdefault(path,ident)==ident,'replaced paired directory')

    def _read(self,path):
        raw=self._pins.read(path)
        info=path.lstat()
        require(info.st_uid==os.geteuid() and stat.S_IMODE(info.st_mode)==0o600,'nonprivate paired receipt')
        return raw

    def _write(self,name,data):
        path=self.control/(name+'.json')
        raw=encode(data)
        runtime.exclusive(path,raw)
        require(self._read(path)==raw,'lost authority record')
        return digest(raw)

    def _guard(self,seconds):
        self._profile()
        for path in self._dirs:
            self._directory(path)
        self._pins.guard()
        if self._ledger is not None:
            signature=metadata(self.target.lstat())
            if signature!=self._ledger:
                header=self.header
                require(same(header['verification'],self._binding(self.target,self.root,
                        header['genesis'],header['source'])) and signature==metadata(self.target.lstat()),
                        'changed live verification plan')
                self._ledger=signature
        require(os.getpid()==self._pid and not any(os.path.lexists(p) for p in (
            self.control/'STOP',self.control/'REVOKED',self.control.parent/'STOP',self.root.parent/'STOP',
            self.root/'STOP',self.logs/'STOP',self.logs/'STOP-DRIVE',self.logs/'stopped.json',
            self.logs/'paid-parent-result.json',self.worker/'stopped.json')), 'revoked paired authority')
        now=time.monotonic()
        require(math.isfinite(now) and self.started<=self._last<=now<self.started+seconds,'expired or reversed paired clock')
        self._last=now

    @contextmanager
    def _transition(self,states,target=None):
        with self._lock:
            state,self._state=self._state,'sealed'
            require(state in states,'stale or reused paired authority')
            limit=7155 if state=='live' else 3000
            self._guard(limit)
            yield
            self._guard(limit)
            if state=='live':
                require(self._ready or self._last<self.started+3000,'incomplete paired startup')
            self._state=target or state

    def check_setup(self):
        with self._transition(('origin','approved')):
            return True

    def _registration(self,bridge):
        self._directory(self.root)
        self._directory(self.logs)
        self._directory(self.logs/'drive')
        active_raw=self._read(self.logs/'active.json')
        a=parse(active_raw)
        self.registration=digest(raw:=self._read(self.logs/'drive/paid-drive-start.json'))
        reg=parse(raw)
        genesis=bridge['static']['candidate']['genesis']
        commit=self.artifacts['commit']
        self._ledger=metadata(self.target.lstat())
        binding=self._binding(self.target,self.root,genesis,commit)
        intent=self._read(self.control/'drive-intent.json')
        script=Path(__file__).resolve().parent.parent/'testnet12_tb1_paired_metal.py'
        require(reg['manifest']==bridge['static']['native']['manifestSha256']
                and reg['script']==digest(self._pins.read(script)) and reg['intent']==digest(intent)
                and same(parse(intent),dict(origin=self.origin,script=reg['script'],phase='drive',
                    end=self.started+7155,genesis=genesis))
                and same(parse(self._read(self.control/'drive-ready.json')),
                         dict(pid=reg['heartbeat'],intent=reg['intent'])), 'changed heartbeat or manifest')
        profile=dict(decode(self.original['profile']),genesis=genesis)
        require(same(document(self.target),dict(self.original,profile=canonical(profile).decode()))
                and same(a['verification'],binding), 'different 46-case ledger')
        self._active(a,binding)
        pids=self._reserved=[self._pid,reg['heartbeat'],*a['pids']]
        require(len(pids)==len(set(pids))==10 and all(type(pid) is int and pid>1 for pid in pids)
                and a['end']==reg['stopDeadline']==self.started+7200
                and reg['driveDeadline']==self.started+7155 and reg['started']==self.started
                and reg['pid']==self._pid and reg['driver']==self.driver
                and reg['active']==digest(active_raw) and reg['source']==commit and reg['genesis']==genesis
                and reg['peers']==a['peers']==bridge['funding_plan']['peers']
                and reg['verified']==a['verified']==digest(self._read(self.logs/'observer-report.json')),
                'different paired registration')
        return dict(started=self.started,setupDeadline=self.started+3000,driveDeadline=self.started+7155,
                    stopDeadline=self.started+7200,genesis=genesis,source=commit,driver=self.driver,verification=binding)

    def _allocation(self,b,o):
        s=b['static']
        coins=worker_connection._checkpoint(b['funding_plan'],b['report'],b['report_pin'])
        runtime.budget(s['plan'])
        plan,REPORT=self._derive(b,o,coins,self._read(self.root/'economics.json'))
        require(same(plan,s['plan']) and self._read(self.logs/'approved-paid-plan.json')==o['plan_bytes']
                and self._read(self.root/'job-inputs'/REPORT)==canonical(s['source'])
                and same(parse(self._read(self.root/'paid-input-plan.json')),b['funding_plan'])
                and same(parse(self._read(self.logs/'setup-wallet/confirmed.json')),b['report']),
                'changed paired allocation or paid plan')

    def _match(self,b,o):
        require(self.scope==self._project(self.root,self.started,self.artifacts,b,o)==runtime.independent_scope(b,o)
                and job_plan.funding.pin(b['funding_plan'])==b['report']['planSha256']
                and job_plan.funding.pin(b['report'])==b['report_pin'],'different approved scope')

    def _approve(self,*,bridge,owner):
        with self._transition(('origin',),'approved'):
            self.scope=self._project(self.root,self.started,self.artifacts,bridge,owner)
            self._match(bridge,owner)
            self._allocation(bridge,owner)
            self.header=dict(self._registration(bridge),scope=digest(self.scope))
            require(not any(os.path.lexists(p) for p in (self.worker,self.logs/'paid-parent-start.json',
                    self.control/'consumed.json',self.control/'closed.json')), 'previous paired attempt')
            self.grant=self._write('approval',dict(version=1,originSha256=self.origin,scope=parse(self.scope),
                 parent=self.header,driveStartSha256=self.registration,untilExclusive=self.started+7155))
            return self.control,self.grant

    def bind(self,*,approval_dir,approval_sha256,bridge,owner):
        with self._transition(('approved',),'bound'):
            require(approval_dir==self.control and approval_sha256==self.grant
                    and not os.path.lexists(self.logs/'paid-parent-start.json') and not os.path.lexists(self.worker),
                    'wrong approval or prior launch')
            self._match(bridge,owner)
            self._pair=bridge,owner
            return self

    def consume(self):
        with self._transition(('bound',),'live'):
            self._match(*self._pair)
            self._directory(self.worker)
            require(not any(self.worker.iterdir()) and self._read(self.logs/'paid-parent-start.json')==encode(self.header),
                    'different paired start')
            self.consumed=time.monotonic_ns()
            self.receipt=self._write('consumed',dict(originSha256=self.origin,approvalSha256=self.grant,
                parentStartSha256=digest(encode(self.header)),pid=self._pid,monotonicNs=self.consumed))
            return self.scope

    def _startup(self):
        path=self.worker/'started.json'
        if not self._ready and not os.path.lexists(path):
            require(time.monotonic()<self.started+3000, 'paired setup deadline reached before worker startup')
            return
        raw=self._read(path)
        record=parse(raw)
        stamp,pids=record['monotonicNs'],record['pids']
        require(type(stamp) is int and self.consumed<=stamp<=time.monotonic_ns()
                and stamp/1e9<self.started+3000 and type(pids) is list
                and len(pids)==len(set(pids))==len(self._shape.order)
                and all(type(pid) is int and pid>1 and pid not in self._reserved for pid in pids)
                and raw==encode(dict(monotonicNs=stamp,pids=pids,qualification=False)), 'late or aliased worker start')
        self._ready=True

    def current(self):
        with self._transition(('live',)):
            self._match(*self._pair)
            self._startup()
            return self.scope

    def close(self):
        with self._lock:
            if self._state=='closed':
                return
            state,self._state=self._state,'closed'
            require(self._pid==os.getpid(),'wrong closing process')
            self._directory(self.control)
            self.closure=self._write('closed',dict(originSha256=self.origin,previous=state,
                consumedSha256=getattr(self,'receipt',None),monotonicNs=time.monotonic_ns()))
            self._attest=state=='live' and self._ready

    def verify_closed(self,result):
        with self._lock:
            require(self._state=='closed' and self._attest and self._pid==os.getpid()
                    and self._last<=time.monotonic()<self.started+7200,'missing live paired closure')
            for path in self._dirs:
                self._directory(path)
            self._pins.guard()
            require(all(same(result[key],value) for key,value in self.header.items())
                    and result['driveStartSha256']==self.registration
                    and result['workerStopSha256']==digest(self._read(self.worker/'stopped.json'))
                    and same(result['verification'],self._binding(self.target,self.root,
                        self.header['genesis'],self.header['source'])), 'changed paired terminal evidence')
            self._check_stop(result)
            return self.closure


class Authority(_SessionAuthority):
    _shape = PAIR
    _name = 'paired'
    _project = staticmethod(_scope)
    _binding = staticmethod(verification_binding)

    def _profile(self):
        require_profile()

    def _active(self, active, binding):
        require(active.get('sourceTurns') is True and 'initialScope' not in active, 'wrong paired observers')

    def _derive(self, b, o, coins, economics):
        from testnet12_tb1_paired_inputs import REPORT
        s = b['static']
        plan, _, _ = job_plan.derive(s['native'], s['source'], economics)
        return plan, REPORT

    def approve_pair(self, *, bridge, owner):
        return self._approve(bridge=bridge, owner=owner)
