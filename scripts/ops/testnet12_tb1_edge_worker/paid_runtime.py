"""One-shot, parent-owned isolated paid worker lifetime. No command-line entry."""
from .scope import layout, PAIR, ONE
from copy import deepcopy
from hashlib import sha256
from pathlib import Path
import os
import signal
import re
import stat
import subprocess
import time
import tempfile

from . import paid_transition as transition
from .paid_observer import parse, same, Pins
from .paid_supervisor import budget
from testnet12_tb1_trial_limits import SETUP_SECONDS, TOTAL_SECONDS, DRIVE_SECONDS
from testnet12_public_fence_preflight import require, digest64

w=transition.w
ORDER=PAIR.order
LIMIT=12<<30


def group_gone(pgid, until):
    """A just-reaped leader may leave live or exiting children in the group."""
    require(type(pgid) is int and pgid > 1, 'invalid process group')
    while True:
        try:
            os.killpg(pgid, 0)
        except ProcessLookupError:
            return True
        except PermissionError:
            # Some Darwin exits briefly report EPERM. Only ESRCH proves exit.
            pass
        if time.monotonic() >= until:
            return False
        time.sleep(.05)


def provider_inspection(prefix, path):
    # inspect-paid-inputs is a local decoder. Its manifest binds the private
    # genesis. Live worker commands still require their full profile and RPC.
    require(prefix[1:3] == ['--network', 'devnet-1'] and prefix[-1] == 'mining',
            'wrong provider inspection network')
    return prefix[:3] + ['mining', 'inspect-paid-inputs', '--manifest', str(path)]


def digest(data):
    return sha256(data).hexdigest()


def independent_scope(bridge,owner):
    """Expected binding. The parent supplies and consumes the independent approval."""
    static=bridge['static']
    c=static['candidate']
    from .scope import AWARD
    purpose = 'isolated-devnet-1-paid-two-job'
    if layout(static['plan']) == ONE:
        purpose = ('isolated-devnet-1-first-award-v1' if static['plan']['observation']==AWARD
                   else 'isolated-devnet-1-first-final-v1')
    return w.encode(dict(purpose=purpose,root=str(static['root']),
              sourceCommit=c['sourceCommit'],genesis=c['genesis'],candidateSha256=digest(w.encode(c)),
              approvedPlanSha256=digest(owner['plan_bytes']),reportSha256=bridge['report_pin'],
              launchSha256=digest(w.encode(bridge['launch_base'])),started=owner['started'],
              observers=bridge['funding_plan']['peers'],finalNode=bridge['final_node'],
              sourceSha256=digest(w.encode(static['source'])),modelClass=static['plan']['model']['classId'],
              jobs=[job['sha256'] for job in static['source']['jobs']],maximumRequests=3,
              setupSeconds=SETUP_SECONDS,totalSeconds=TOTAL_SECONDS,stopReserveSeconds=45,dedicatedEstimateSompi=5554025,
              bindingsSha256=digest(w.encode(sorted(owner['bindings'].items()))),
              panelSha256=digest(w.encode(sorted(owner['panel'].items()))),
              protectedSha256=digest(w.encode(owner['protected']))))


def exclusive(path,raw):
    with os.fdopen(os.open(path,os.O_CREAT|os.O_EXCL|os.O_WRONLY|os.O_NOFOLLOW,0o600),'wb') as out:
        out.write(raw)
        out.flush()
        os.fsync(out.fileno())
    fd=os.open(path.parent,os.O_RDONLY|os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def private(path):
    s=path.lstat()
    require(path.is_absolute() and path.resolve(strict=True)==path and stat.S_ISDIR(s.st_mode)
            and s.st_uid==os.geteuid() and not s.st_mode&0o077, 'nonprivate or redirected worker area')


def directory_id(path):
    private(path)
    st=path.lstat()
    require(stat.S_IMODE(st.st_mode)==0o700, 'wrong replay directory permissions')
    return st.st_dev,st.st_ino


def prepare_replay_areas(panel, actors, files):
    """Reserve only fresh job-local output directories, never signer storage."""
    private(panel)
    paths=[]
    for slot,seats in enumerate(actors):
        job=panel/f'job-{slot}'
        private(job)
        require(len(seats)==len(set(seats))==3 and all(digest64(a) for a in seats),
                'missing or duplicate replay actor')
        for actor in seats:
            name='replay-'+actor
            replay=job/name
            court=replay/'court'
            req=parse(files[job/(name+'-request.json')])
            op=req['operation']
            require(type(req['slot']) is int and req['slot']==slot and op['stage']=='replay'
                    and op['replay_directory']==str(replay) and op['history_filing_directory']==str(court)
                    and not os.path.lexists(replay), 'changed or occupied replay directory')
            paths.extend((replay,court))
    require(paths, 'missing replay seats')
    pins={}
    # The enclosing launch is one-shot. A filesystem error seals the attempt
    # before any worker can start. Never reuse even an empty prior directory.
    for path in paths:
        path.mkdir(mode=0o700)
        pins[path]=directory_id(path)
        with tempfile.NamedTemporaryFile(dir=path) as probe:
            probe.write(b'1')
            probe.flush()
            os.fsync(probe.fileno())
        require(not any(path.iterdir()), 'unexpected prior replay output')
    return pins


def verify_replay_areas(pins):
    require(all(directory_id(p)==key for p,key in pins.items()), 'replay directory replaced')


def identity(path):
    m=path.lstat()
    require(path.is_absolute() and path.resolve(strict=True)==path and path.suffix not in ('.key','.seed') and stat.S_ISREG(m.st_mode)
            and not m.st_mode&0o022,'unsafe pinned input')
    return m.st_dev,m.st_ino,m.st_size,m.st_ctime_ns,m.st_mtime_ns


class Runtime:
    """Use as a context around the entire drive. A failed or closed instance cannot retry."""
    shape=PAIR
    def __init__(self,*,bridge,owner,authority):
        self.root=Path(bridge['static']['root'])
        private(self.root)
        self.logs=self.root/'paid-worker-runtime'
        self.stage=(self.root/'miner-worker-preparation',self.root/'panel-worker-preparation')
        self.native=deepcopy(bridge['static']['native'])
        self.topology=deepcopy(bridge['static']['topology'])
        c=self.candidate=deepcopy(owner['candidate'])
        self.launch=deepcopy(bridge['launch_base'])
        self.peers=list(bridge['funding_plan']['peers'])
        self.scope=independent_scope(bridge,owner)
        self.expected_plan=digest(owner['plan_bytes'])
        self.started=owner['started']
        self.authority=authority
        self.processes={}
        self.records={}
        self.finished={}
        self.fixed={}
        self.files=Pins()
        self.replay_areas={}
        self.payload={}
        self.history={}
        self.state='fresh'
        self.entered=self.closed=self.role=self.ready=False
        self.external=owner['outer_guard']
        self.clock=time.monotonic
        self.env=dict(PATH=os.defpath,HOME=str(self.root),RUST_MIN_STACK='67108864',RAYON_NUM_THREADS='2')
        require(__debug__ and same(c,bridge['static']['candidate']) and self.expected_plan==c['approvedPlanSha256']
                and c['sourceCommit']==transition.provider.COMMIT
                and self.native['build']['sourceCommit']==c['sourceCommit']
                and self.native['network']==c['profile'][0]=='devnet-1'
                and self.native['build']['privateIntegrationClock'] is True
                and self.native['build']['privateIntegrationConfig'] is True
                and self.native['shortCourtProfile'] is False and self.native['deferredAwardProfile'] is False
                and self.native['genesis']==c['genesis'] and digest64(c['genesis'])
                and self.launch['clock']['mode']=='accelerated' and self.launch['sourceProducer']==0
                and self.launch['nodeBinary']==c['nodeBinary'] and self.launch['workerBinary']==c['cliBinary']
                and self.launch['genesis']==c['genesis'] and self.launch['sourceCommit']==c['sourceCommit']
                and len(self.peers)==len(set(self.peers))==len(self.topology['node'])==8
                and Path(bridge['cwd'])==self.root and callable(self.external), 'wrong isolated candidate or clock')
        self.bridge=transition.Prepare(**bridge,inspect_authority=self.inspect,read_commands=self.read_commands)
        self.owner=self.bridge.supervisor(**dict(owner,outer_guard=self.guard),activate=self.activate)
        self.protected=self.owner.protect_role
        self.owner.protect_role=self.protect_role
        self.approved_plan=deepcopy(self.owner.plan)
        self.shape=layout(self.approved_plan)
        if self.shape == ONE:
            require(SETUP_SECONDS==3000 and TOTAL_SECONDS==7200
                    and os.environ.get('RETRY_SCOPE')==self.approved_plan['observation'],
                    'missing single Final session limits')
        self.source=deepcopy(bridge['static']['source'])
        model=self.approved_plan['model']['classId']
        require(digest64(model) and len(self.source['jobs'])==self.shape.jobs and self.source['genesis']==c['genesis']
                and all(j['geometry']['class']==model for j in self.source['jobs']),
                'unapproved model class or Job count')
        self.approved_fees=deepcopy({**owner['bindings'],**owner['panel']})
        require(len(self.approved_fees)==self.shape.inputs,'overlapping payment owners')
        budget(self.owner.plan)

    def _before_claim(self):
        self.owner._clock()
        require(self.owner.started==self.started and not self.owner.bound,
                'changed original setup')

    def __enter__(self):
        require(self.state=='fresh' and not self.closed,'runtime already used')
        self.state='claimed'
        require(not any(os.path.lexists(p) for p in (*self.stage,self.logs,self.root/'STOP')),
                'nonfresh or stopped session')
        self._before_claim()
        self.logs.mkdir(mode=0o700)
        private(self.logs)
        try:
            self._before_claim()
            require(self.authority.consume()==self.scope,'missing independent single-use approval')
            self.entered=True
            self._record('claim',dict(scope=digest(self.scope),source=self.candidate['sourceCommit'],
                                      genesis=self.candidate['genesis'],plan=self.expected_plan))
            self._pin()
            self.guard()
            return self
        except BaseException:
            self.close()
            raise

    def __exit__(self,kind,value,tb):
        if kind is not None:
            self.state='failed'
        self.close()

    def _pin(self):
        c=self.candidate
        source=self.source
        for spec in (c['nodeBinary'],c['cliBinary'],c['tb1Generation'],self.launch['topology'],
                     dict(path=source['artifact'],sha256=source['sha256']),
                     *(dict(path=j['job'],sha256=j['sha256']) for j in source['jobs']),
                     dict(path=c['profile'][1],sha256=c['profile'][2]),
                     dict(path=c['profile'][3],sha256=self.launch['releaseProfileSha256'])):
            p=Path(spec['path'])
            stamp=identity(p)
            require(w.launch.checked_file(spec)==p and stamp==identity(p),'unpinned launch input')
            self.fixed[p]=stamp
        tokenizer=Path(source['tokenizer'])
        self.fixed[tokenizer]=identity(tokenizer)
        require(same(w.launch.read(self.launch['topology']['path']),self.topology)
                and all(os.access(c[k]['path'],os.X_OK) for k in ('nodeBinary','cliBinary')),
                'unexecutable candidate or changed topology')
        for p in (Path(self.launch['sourceDirectory']),Path(self.launch['clock']['command'])):
            require(p.is_relative_to(self.root) and p.resolve(strict=True)==p,'foreign clock or source path')
        require(w.launch.read(self.launch['clock']['command'])['genesis']==c['genesis'],'foreign clock')

    def _record(self,name,row):
        raw=w.encode(dict(row,monotonicNs=time.monotonic_ns()))
        exclusive(self.logs/(name+'.json'),raw)
        self.history[name]=raw

    def protect_role(self,owners):
        require(not self.role and len(set(owners))==len(owners)==128 and
                all(re.fullmatch('[a-f0-9]{128}:(0|[1-9][0-9]{0,9})',k) and digest64(k[:128])
                    and int(k[129:])<2**32 for k in owners),'missing or repeated ROLE funding')
        self.protected(owners)
        self.role=True

    def _check(self):
        private(self.root)
        private(self.logs)
        require(self.entered and not self.closed and self.state not in ('failed','closed')
                and not self.owner.failed and self.authority.current()==self.scope
                and self.owner.started==self.started and self.started<=self.clock()<self.started+(DRIVE_SECONDS if self.owner.bound else SETUP_SECONDS)
                and self.owner.candidate==self.candidate and same(self.owner.plan,self.approved_plan)
                and same(self.bridge.static['source'],self.source)
                and not any(os.path.lexists(p/'STOP') for p in (self.root,self.logs))
                and all(identity(p)==stamp for p,stamp in self.fixed.items()),'revoked, expired, changed or stopped session')
        require(self.external() is True,'required parent capacity or spending monitor rejected')
        disk=os.statvfs(self.root)
        require(disk.f_bavail*disk.f_frsize>=LIMIT,'insufficient working space')
        self.files.guard()
        verify_replay_areas(self.replay_areas)
        for i,child in self.processes.items():
            code=child.poll()
            if code is None:
                continue
            if i not in self.finished:
                self.finished[i]=code
                self._record(f'exit-{i}',dict(index=i,pid=child.pid,exitCode=code))
            require(self.owner.bound and self.ready and code==0 and i!=self.shape.workers,
                    'worker exited during activation, provider stopped or worker failed')
        return True

    def guard(self):
        try:
            return self._check()
        except BaseException:
            self.state='failed'
            self.close()
            raise

    def _selected(self):
        o=self.owner
        require(self.role and callable(o.driver) and not o.bound and o.guard() is True
                and o.count==0 and o.rounds.point==self.point, 'missing driver, ROLE protection or fresh request budget')
        transition.selected(o.rounds,self.point,self.peers,self.native,plan=self.approved_plan)

    def _stage(self,files):
        for path,raw in files.items():
            require(path.suffix=='.json' and any(path.is_relative_to(d) for d in self.stage)
                    and path.resolve()==path and type(raw) is bytes and 0<len(raw)<=65536,'invalid authority destination')
            if path in self.payload:
                require(raw==self.payload[path],'authority document changed')
            else:
                path.parent.mkdir(parents=True,exist_ok=True,mode=0o700)
                private(path.parent)
                exclusive(path,raw)
                self.payload[path]=raw
            require(self.files.read(path)==raw,'staging changed authority bytes')

    def _inspect(self,argv):
        self._selected()
        raw=w.launch._preflight_output(argv,60,self.started+SETUP_SECONDS,cwd=self.root,env=self.env)
        self._selected()
        return raw

    def inspect(self,files,argv):
        require(self.state=='claimed' and self.bridge.used and self.owner.rounds.generation['generation']==self.owner.generation,
                'not the original preparation')
        self.state='inspecting'
        self.point=deepcopy(self.owner.rounds.point)
        self._selected()
        for folder in self.stage:
            folder.mkdir(mode=0o700)
        outbox=self.stage[0]/'outbox'
        outbox.mkdir(mode=0o700)
        expected=w.arg_prefix(self.candidate,self.native,self.topology,0)+['mine-paid-series','--manifest',
                  str(self.stage[0]/'paid-series.json'),'--outbox',str(outbox),'--inspect-authority']
        require(argv==expected and parse(files[self.stage[0]/'launch-argv.json'])==argv[:-1],'changed miner inspection')
        self._stage(files)
        raw=self._inspect(argv)
        self.miner=parse(raw)
        self.state='inspected'
        return raw

    def _review(self,obs,files,manifest,input_row):
        require(obs is self.owner.observer and self.state=='inspected' and len(obs.commands)==len(self.shape.order)
                and len(manifest['workers'])==self.shape.workers and same(dict(manifest,workers=[]),self.launch)
                and set(self.payload)<=files.keys(),'changed launch authorization')
        self._selected()
        self._stage(files)
        command=obs.commands[-1]
        prefix=w.arg_prefix(self.candidate,self.native,self.topology,0)
        directory=self.stage[1]/'provider'
        archive=directory/'received-material'
        close=directory/'close-authority.json'
        operator,=[h['operatorKey'] for h in self.bridge.static['keys']['holders'] if h['bond']['index']==0]
        require(command==prefix+['serve-paid-panel-archives','--listen',self.bridge.static['panel_archive'],
                '--received-material-dir',str(archive),'--provider-seed',operator,
                '--close-authority',str(close)] and close in files
                and input_row==dict(label='panel-provider-close',kind='panel_provider',path=str(close)),
                'wrong provider scope')
        archive.mkdir(mode=0o700)
        require(len(obs.jobs)==self.shape.jobs, 'changed replay job count')
        self.replay_areas=prepare_replay_areas(self.stage[1],
            [[a['actor'] for a in job.signers] for job in obs.jobs], self.payload)
        checks=[]
        prepare = w.launch.prepare
        args = (manifest,)
        if self.shape == ONE:
            prepare = w.launch.prepare_isolated_job
            args = (manifest, self.approved_plan)
        pin,nodes,_,argv,awards,_=prepare(*args,authority_inspections=checks,
                                                  preparation_deadline=self.started+SETUP_SECONDS,inspection_workers=2)
        self._selected()
        require([list(map(str,c)) for c in argv]==obs.commands[:self.shape.workers] and len(checks)==self.shape.workers and awards==set(range(5,self.shape.workers,5))
                and same(checks[0],self.miner) and same(nodes,self.topology['node'])
                and pin['network']=='devnet-1' and pin['genesis']==obs.genesis
                and pin['chainClockMode']=='accelerated' and pin['build']['privateIntegrationClock'] is True
                and pin['build']['sourceCommit']==self.candidate['sourceCommit']
                and pin['awardSource']['peer']==self.peers[0],'different native worker inspection')
        w.life.check_award_source(pin['awardSource'],single_final=self.shape==ONE)
        w.life.check_supplier_fees(manifest['workers'][0],self.owner.plan,self.approved_fees)
        for worker,result in zip(manifest['workers'][1:],checks[1:],strict=True):
            w.life.check_follower_fees(worker,result,self.approved_fees)
        path=self.logs/'provider-inspection.json'
        data=w.encode(dict(network='devnet-1',genesis=obs.genesis,inputs=[input_row]))
        exclusive(path,data)
        require(self.files.read(path)==data,'changed provider inspection')
        reviewed=parse(self._inspect(provider_inspection(prefix,path)))
        expect=dict(scope='offline_paid_inputs',network='devnet-1',genesis=obs.genesis,
                    inputs=[dict(label=input_row['label'],path=str(close),ok=True,error=None)],
                    ok=True,signaturesCreated=0,transactionsSubmitted=0)
        require(same(reviewed,expect),'missing provider inspection or unexpected effect')
        require(self.owner.inventory==self.approved_fees and len(self.owner.grants)==self.shape.inputs,
                'funding inventory changed')
        self.owner._coins(self.point,set(self.approved_fees))
        self._selected()
        verify_replay_areas(self.replay_areas)
        self._record('review',dict(scope=digest(self.scope),point=self.point['sink'],
                     commands=digest(w.encode(obs.commands)),inputs=digest(w.encode(checks)),
                     provider=digest(w.encode(reviewed)),inventory=self.shape.inputs))
        self.commands=deepcopy(obs.commands)

    def _provider_ready(self):
        # Match the listener to the actual process, no probe connection.
        child=self.processes[self.shape.workers]
        host,port=self.bridge.static['panel_archive'].rsplit(':',1)
        expected='n'+host+':'+port
        until=min(self.started+SETUP_SECONDS,self.clock()+10)
        def remaining():
            left=until-self.clock()
            if left<=0:
                raise TimeoutError('provider did not bind within preparation deadline')
            return left
        while True:
            remaining()
            self._selected()
            try:
                lines=subprocess.check_output(['/usr/sbin/lsof','-nP','-a','-p',str(child.pid),
                    '-iTCP:'+port,'-sTCP:LISTEN','-Fn'],stdin=subprocess.DEVNULL,stderr=subprocess.DEVNULL,
                    env=self.env,timeout=min(2,remaining()),text=True).splitlines()
            except subprocess.TimeoutExpired:
                raise TimeoutError('provider listener inspection timed out') from None
            except subprocess.CalledProcessError as exc:
                if exc.returncode!=1:
                    raise
            else:
                remaining()
                require([line for line in lines if line[:1] in ('p','n')]==['p'+str(child.pid),expected],
                        'wrong provider endpoint')
                self._record('listening',dict(index=self.shape.workers,pid=child.pid,endpoint=self.bridge.static['panel_archive']))
                return
            time.sleep(min(.1,remaining()))

    def _start(self,i):
        require(self.state=='launching' and list(self.processes)==list(self.shape.order[:len(self.processes)])
                and len(self.processes)<len(self.shape.order) and self.shape.order[len(self.processes)]==i,'out-of-order launch or retry')
        self._selected()
        command=self.commands[i]
        require(command[0]==self.candidate['cliBinary']['path'] and command==self.owner.observer.commands[i],
                'unapproved executable or command')
        self._record(f'intent-{i}',dict(index=i,commandSha256=digest(w.encode(command))))
        with os.fdopen(os.open(self.logs/f'worker-{i}.log',os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o600),'wb') as log:
            # The durable intent and log open can outlast setup or revocation.
            # Keep that evidence, but never launch from the earlier guard.
            require(self.owner.guard() is True and not self.owner.bound and self.owner.count==0,
                    'changed authorization before worker start')
            child=subprocess.Popen(list(command),cwd=self.root,env=self.env,stdin=subprocess.DEVNULL,stdout=log,
                                   stderr=subprocess.STDOUT,close_fds=True,start_new_session=True)
            self.processes[i]=child
        require(type(child.pid) is int and child.pid>1 and list(child.args)==command and child.poll() is None
                and len({p.pid for p in self.processes.values()})==len(self.processes),'worker failed to start')
        self._record(f'launch-{i}',dict(index=i,pid=child.pid,argv=list(child.args),
                                        point=self.point['sink'],scope=digest(self.scope)))
        self.records[i]=child.pid

    def activate(self,observer,*,files,worker_manifest,provider_input):
        try:
            self._review(observer,files,worker_manifest,provider_input)
            self.state='launching'
            for i in self.shape.order:
                self._start(i)
                if i==self.shape.workers:
                    self._provider_ready()
            self._selected()
            require(self.read_commands()==observer.commands,'launch records differ')
            self._record('started',dict(pids=[self.records[i] for i in range(len(self.shape.order))],qualification=False))
            self.state='running'
            self.ready=True
            return tuple(self.processes[i] for i in range(len(self.shape.order)))
        except BaseException:
            self.state='failed'
            self.close()
            raise

    def read_commands(self):
        require(not self.closed and len(self.records)==len(self.shape.order) and len(set(self.records.values()))==len(self.shape.order),
                'partial or closed worker group')
        result=[]
        for i in range(len(self.shape.order)):
            name=f'launch-{i}'
            row=self.history[name]
            path=self.logs/(name+'.json')
            require(self.files.read(path)==row,'modified launch record')
            data=parse(row)
            proc=self.processes[i]
            require(data['index']==i and data['pid']==proc.pid==self.records[i] and data['scope']==digest(self.scope)
                    and data['argv']==list(proc.args)==self.commands[i] and data['point']==self.point['sink'],
                    'changed worker process')
            result.append(data['argv'])
        return result

    def close(self):
        if self.closed:
            return
        self.closed=True
        abnormal=self.state=='failed' or self.owner.failed or not self.owner.bound
        issues=[]
        exits={}
        # Every child has its own new session. Never use a PID read from disk.
        def send(child,sig):
            if child.poll() is None:
                try:
                    os.killpg(child.pid,sig)
                except ProcessLookupError:
                    pass
                except OSError:
                    issues.append((child.pid,'signal'))
        for i,child in reversed(list(self.processes.items())):
            code=child.poll()
            if code is not None and (code!=0 or i==self.shape.workers) and not abnormal:
                issues.append((child.pid,'unexpected-exit'))
                abnormal=True
            send(child,signal.SIGTERM)
        until=time.monotonic()+15
        for i,child in self.processes.items():
            try:
                exits[i]=child.wait(timeout=max(0,until-time.monotonic()))
            except subprocess.TimeoutExpired:
                send(child,signal.SIGKILL)
                issues.append((child.pid,'forced'))
        until=time.monotonic()+5
        for i,child in self.processes.items():
            if i not in exits:
                try:
                    exits[i]=child.wait(timeout=max(0,until-time.monotonic()))
                except subprocess.TimeoutExpired:
                    issues.append((child.pid,'unconfirmed'))
        until=min(until,time.monotonic()+3)
        for child in self.processes.values():
            try:
                if not group_gone(child.pid,until):
                    issues.append((child.pid,'group-still-present'))
            except OSError:
                issues.append((child.pid,'group-unconfirmed'))
        self.state='closed'
        if self.entered:
            self._record('stopped',dict(abnormal=abnormal,exits=exits,issues=issues,
                                       started=len(self.records),bound=self.owner.bound,qualification=False))
        require(not issues and len(exits)==len(self.processes),'worker shutdown requires reconciliation')
