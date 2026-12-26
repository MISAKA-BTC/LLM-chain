"""Eight local private nodes. Preserve the original wall ceiling across restarts."""
from contextlib import ExitStack, closing, contextmanager
import fcntl
import os
import stat
import time

import testnet12_tb1_trial_local as local
import testnet12_tb1_trial_progress as progress
from testnet12_mad2_payments import canonical, private_directory, retained, sync_directory
from testnet12_tb1_trial_limits import SETUP_SECONDS, DRIVE_SECONDS, INITIAL_OBSERVATION
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_trial_fleet import Fleet


def eight_ports(cfg, extra_base):
    require(type(extra_base) is int and 1024 <= extra_base <= 65535-39 and len(cfg['ports'])==4,
            'invalid second observer range')
    ports = cfg['ports'] + [[extra_base+i*10+j for j in range(len(local.LISTENERS))] for i in range(4)]
    flat = [port for row in ports for port in row]+[r['port'] for r in cfg['candidates']]
    require(len(set(flat))==len(flat),'overlapping private endpoints')
    return dict(cfg,ports=ports)


@contextmanager
def single_writer(directory):
    private_directory(directory)
    path = directory/'progress.lock'
    fd = os.open(path,os.O_RDWR|os.O_CREAT|os.O_NOFOLLOW|os.O_NONBLOCK,0o600)
    try:
        info = os.fstat(fd)
        require(stat.S_ISREG(info.st_mode) and info.st_nlink==1 and info.st_uid==os.geteuid()
                and not info.st_mode&0o077,'unsafe writer lock')
        fcntl.flock(fd,fcntl.LOCK_EX|fcntl.LOCK_NB)
        def check():
            require(os.fstat(fd).st_nlink==1 and os.path.samestat(info,path.lstat()),'replaced writer lock')
        check()
        yield check
    finally:
        os.close(fd)


class Controller:
    def __init__(self, root, after, origin, initial, guard):
        self.root = root
        self.path = root/'run'/'clock'
        self.origin = origin
        self.stamp = initial['timestampMs']
        self.genesis = after['genesis']
        self.guard = guard
        self.journal = self.path.with_name('heartbeat-permit.submitted-child')
        require(after['network']=='devnet-1' and after['build']['privateIntegrationClock'] is True
                and after['build']['privateIntegrationConfig'] is True and after['shortCourtProfile'] is False
                and after['genesis']!=local.holders.tb.GENESIS and 'edge_commitments' in after['tb1Generation']['rules']
                and uint(origin) and uint(self.stamp) and 0<origin<=self.stamp
                and canonical(initial)==self.command(self.stamp),'wrong private clock binding')
        self.check()

    def command(self, stamp):
        return canonical(dict(version=1,genesis=self.genesis,timestampMs=stamp))

    def limit(self):
        return self.origin+100*(time.time_ns()//1_000_000-self.origin)

    def check(self):
        self.guard()
        local.space(self.root)
        # Restart requires both predecessor fleets to have stopped cleanly.
        # Only the runtime receipt describes the replacement eight processes.
        require(progress.read(self.root/'stopped.json',private=True)==canonical(dict(connected=True,exits=[0]*4))
                and progress.read(self.root/'readers/stopped.json',private=True)==canonical(dict(exits=[0]*4,issues=[])),
                'changed predecessor shutdown')
        require(self.stamp<=self.limit() and progress.read(self.path,private=True)==self.command(self.stamp)
                and not any(os.path.lexists(d/name) for d in (self.root,self.root/'run',self.root/'runtime')
                            for name in ('STOP','STOP-DRIVE'))
                and not any(os.path.lexists(self.root/d/'stopped.json') for d in ('run','runtime')),'stopped or changed private clock')

    def tick(self, stop):
        self.check()
        target = self.stamp+progress.HEARTBEAT_INTERVAL_MS
        while self.limit()<=target+1000:
            self.check()
            if stop():
                return
            time.sleep(.05)
        pointer = self.journal.lstat() if os.path.lexists(self.journal) else None
        if stop():
            return
        with progress.staged(self.path,self.command(target)) as tmp:
            self.check()
            if stop():
                return
            os.replace(tmp,self.path)
            self.stamp = target
            sync_directory(self.path.parent)
        self.fleet.barrier(target)
        until = time.monotonic()+1.1
        while pointer is not None and time.monotonic()<until and os.path.samestat(pointer,self.journal.lstat()):
            self.check()
            time.sleep(.1)


@contextmanager
def connected(root, *, extra_base, logs, ids, origin, initial, guard, commit, genesis):
    """The launcher owns the nodes. Take the writer lock before loading their current clock."""
    with ExitStack() as stack:
        exclusive = stack.enter_context(single_writer(root/'run'))
        def checked():
            exclusive()
            guard()
        checked()
        cfg,_,after = local.load_session(root,launch=True)
        require(cfg['build']['commit']==commit and after['genesis']==genesis and logs.parent==root
                and not os.path.lexists(root/'run'/'heartbeat-permit.json')
                and not os.path.lexists(root/'run'/'heartbeat-permit.submitted-child.tmp'),
                'wrong candidate or unresolved prior submission')
        private_directory(logs)
        cfg = eight_ports(cfg,extra_base)
        control = Controller(root,after,origin,initial,checked)
        peers = [stack.enter_context(closing(local.peer(cfg,i))) for i in range(8)]
        require([local.identity(p,after) for p in peers]==list(ids),'replaced observer')
        streams = [progress.ClockLog(stack,logs/f'node-{i+1}.log') for i in range(8)]
        # The logs start at the resumed stamp. Only the original wall origin limits future ticks.
        control.fleet = Fleet(peers,after,ids,streams,control.stamp,control.check)
        stack.enter_context(control.fleet.observers())
        control.fleet.barrier(control.stamp)
        yield control


class ExchangePace:
    """Keep the reviewed 80-second material exchange allowance on each actual opening."""
    def __init__(self):
        self.generation = 0
        self.last = None
        self.edge_duty = None

    def opening_limit(self, generation):
        return self.active[2]+80 if self.generation==generation and hasattr(self,'active') else 0

    def before(self, rounds, row, pending, guard, deadline):
        guard()
        n = rounds.generation['generation']
        blue = row['blue']
        require(rounds.point==row and (self.last is None or self.last<blue),'wrong selected observer')
        self.last = blue
        if rounds.predecessor is not None:
            require(self.generation+1==n,'unexpected predecessor')
            return
        # Selected-edge successors have no fixed PANEL Blue target. The
        # authenticated opening starts one allowance; ExchangeObservation
        # uses its remaining time after booking, subject to the outer guard.
        current = getattr(getattr(rounds, 'fleet', None), 'edge_current', None)
        if current is not None:
            duty = current['assignment'], rounds.opening_child
            require(current == rounds.generation and all(map(digest64, duty)),
                    'unbound selected opening')
            if n != self.generation:
                require(2 <= n <= 6 and n == self.generation + 1 and row['sink'] == duty[1],
                        'missing first selected opening')
                self.generation = n
                self.edge_duty = duty
                self.active = None, None, time.monotonic()
            require(self.edge_duty == duty and time.monotonic() < deadline, 'changed or expired selected opening')
            return
        require(self.edge_duty is None, 'lost selected opening')
        cut = rounds.proposal['rounds']['PANEL']['vssAndFreezeBlue'][0]
        if n!=self.generation:
            require(1<=n<=6 and n==self.generation+1 and blue<cut,'no pre-cut period')
            self.generation = n
            self.active = blue,cut,time.monotonic()
        start,expected,began = self.active
        require(cut==expected,'changed PANEL cut')
        if blue>=cut or pending is not None:
            return
        target = began+80*(blue-start+1)/(cut-start)
        require(target<deadline,'insufficient exchange time')
        while time.monotonic()<target:
            guard()
            time.sleep(max(0,min(.4,target-time.monotonic())))


def check_listener(pid, port):
    """Request PID-only output. Darwin -Fp also emits file descriptors."""
    import subprocess
    proc = subprocess.run(['lsof','-nP','-a','-p',str(pid),'-iTCP:'+str(port),
                           '-sTCP:LISTEN','-t'],capture_output=True,timeout=5,check=True)
    require(proc.stdout.splitlines()==[str(pid).encode()],'foreign local listener')


def bind_nodes(root, active, extra_base, observed, *, funded_sha256=None):
    """Match each live RPC and custody listener with its own launch record."""
    import subprocess
    cfg = eight_ports(progress.document(root/'start.json'),extra_base)
    original = progress.document(root/'connected.json')
    require(observed['origin']==original['originMs'] and original['heartbeatNode']==0
            and observed['initial']['genesis']==original['genesis']
            and original['ports']==cfg['ports'][:4],'changed original launch')
    from testnet12_tb1_edge_source import source, settings
    from testnet12_lifecycle_preflight import check_source_environment
    launch = source(root,funded_sha256) if funded_sha256 is not None else None
    for i,pid in enumerate(active['pids']):
        require(type(pid) is int and pid>1,'invalid observer pid')
        if launch is None:
            argv,_ = local.launch_settings(root,cfg,i,observed['origin'])
            argv.append('--palw-tb1-custody-dir='+str(root/f'holder-{i}'))
        else:
            argv,_ = settings(root,cfg,i,observed['origin'],launch)
            actual = subprocess.check_output(['ps','eww','-p',str(pid),'-o','command='],text=True,timeout=10).split()
            check_source_environment(launch,i,actual)
            require([a for a in actual if a.startswith('--palw-')] == [a for a in argv if a.startswith('--palw-')],
                    'running PALW flags differ from isolated launch')
        require(progress.document(root/'runtime'/f'node-{i+1}.json')==dict(pid=pid,argv=argv),
                'changed holder launch record')
        ports = (cfg['ports'][i][2],cfg['candidates'][i]['port'])
        for port in ports:
            check_listener(pid, port)


def supervise(root, *, commit, genesis, extra_base, funded_sha256, duties_sha256, watch,
              worker_context, prepare, register, room, horizon_factory):
    """Bind one existing paid authorization to the same eight live approval processes.

    The worker context owns shutdown and the exit receipt. Close it before
    exiting the paid context, which independently verifies the worker exit.
    """
    from hashlib import sha256
    from math import isfinite
    from testnet12_tb1_edge_drive import EdgeDrive
    require(not os.path.lexists(root/'run'/'diagnostic.json'),'diagnostic session cannot sign')
    logs = root/'runtime'
    private_directory(logs)
    active_path = logs/'active.json'
    active = progress.document(active_path)
    report = progress.read(logs/'observer-report.json',private=True)
    observed = progress.decode(report)
    started = watch.authority.started
    require(__debug__ and watch.root==root and watch.guard() is True and watch.authority.check_setup()
            and isfinite(started) and 0<started<=time.monotonic()<started+SETUP_SECONDS and isfinite(active['end'])
            and len(set(active['pids']))==8 and active['peers']==observed['peers']
            and sha256(report).hexdigest()==active['verified'],'different paid approval or observer')
    deadline = min(started+DRIVE_SECONDS,active['end']-45)
    worker = drive = None
    roots = [root/f'holder-{i}' for i in range(8)]
    from testnet12_tb1_continuous_setup import STOPS

    def outer():
        require(time.monotonic()<deadline and watch.authority.started==started
                and not os.path.lexists(root/'run'/'diagnostic.json')
                and progress.document(active_path)==active
                and not any(os.path.lexists(p/'STOP') for p in (root.parent,root.parent.parent)),
                'changed or expired runtime')
        require(not any(os.path.lexists(holder/name) for holder in roots for name in STOPS),
                'revoked holder')
        for pid in active['pids']:
            require(type(pid) is int and pid>1,'invalid observer PID')
            os.kill(pid,0)
        if worker is not None:
            require(worker.poll() is None and os.getpgid(worker.pid)==worker.pid,'lost heartbeat process')
        return True

    def guard():
        outer()
        if drive is None or drive.cuts is None:
            require(time.monotonic()<started+SETUP_SECONDS and watch.guard() is True,'paid preparation stopped')
        else:
            drive.cuts.guard()

    with connected(root,extra_base=extra_base,logs=logs,ids=active['peers'],origin=observed['origin'],
                   initial=observed['initial'],guard=guard,commit=commit,genesis=genesis) as control:
        bind_nodes(root,active,extra_base,observed,funded_sha256=funded_sha256)
        fleet = control.fleet
        drive = EdgeDrive(root,fleet,control.check,funded_sha256=funded_sha256,
                          duties_sha256=duties_sha256,observed=observed)
        drive.pace_report = DrivePace.for_watch(watch, started, deadline,
                                      lambda name, row: retained(drive.path/name, canonical(row)),
                                      initial=INITIAL_OBSERVATION)
        with ExitStack() as paid_stack:
            with worker_context(drive,deadline) as worker:
                control.check()
                register(started=started,fleet=fleet,rounds=drive.rounds,worker=worker,guard=outer,deadline=deadline)
                prep = prepare(fleet,drive.rounds,drive.balances.owners,watch,control.check)
                result = drive.run(prep=prep,stack=paid_stack,tick=control.tick,pace=ExchangePace(),
                                   room=room,deadline=deadline,outer_guard=outer,horizon_factory=horizon_factory)
        from testnet12_tb1_trial_pair import SingleJobSession
        if isinstance(drive.cuts, SingleJobSession) or (drive.cuts is not None and getattr(drive.cuts,'initial_window',False) is True):
            require(drive.finished and result.get('sessionComplete') is False
                    and result.get('qualification') is False and result.get('firstObservationComplete') is True
                    and result.get('workerStopSha256'), 'incomplete initial shutdown audit')
        else:
            require(drive.finished and result.get('sessionComplete') is True,'incomplete paid shutdown audit')
        return result


class DrivePace:
    """Read-only timing of this isolated profile. Never supply a clock or an admission."""
    @classmethod
    def for_watch(cls, watch, started, deadline, emit, *, initial):
        # An approved retry can only shorten the remaining time. The supervisor
        # still owns the guard, signatures and shutdown. Keep all its limits.
        from math import isfinite
        aggregate = getattr(watch, 'aggregate', None)
        origin = started if aggregate is None else aggregate.start
        require(type(origin) in (float, int) and isfinite(origin) and 0 < origin <= started,
                'invalid aggregate wall origin')
        return cls(origin, min(deadline, origin + DRIVE_SECONDS), emit, initial=initial)

    def __init__(self, started, deadline, emit, *, initial=False):
        self.initial = initial
        self.started = started
        self.deadline = deadline
        self.emit = emit
        self.anchor = None
        self.last = None

    def sample(self, point, generation, step, now, *, terminal=False):
        elapsed = int((now - self.started) * 1000)
        if self.last is not None:
            require(elapsed >= self.last, 'regressing trial observation')
        self.last = elapsed
        if self.anchor is not None:
            start, prior, count, then = self.anchor
            if not terminal and generation == prior and step-count < 100:
                return
        else:
            start, prior, count, then = point, generation, step, elapsed
        dt = elapsed - then
        delta = point['daa'] - start['daa']
        def forecast(target):
            left = target - point['daa']
            if left <= 0:
                return None
            if delta <= 0 or dt <= 0:
                return None
            return elapsed + (dt * left + delta - 1) // delta
        # These are reference DAA milestones, never receipts for a worker
        # startup or a completed handover. Include all setup since genesis.
        from testnet12_tb1_edge_model_gate import PREPARE
        # Initial preparation must start on the selected Joint Ready child,
        # strictly before virtual DAA 276. This is a limit, never a ready event.
        target = 275 if self.initial else PREPARE
        eta = forecast(target)
        limit = SETUP_SECONDS * 1000
        self.emit(f'pace-{step}.json', dict(
            fromGeneration=prior, generation=generation, steps=step-count, elapsedMs=elapsed,
            intervalMs=dt, fromTip=start['sink'], tip=point['sink'], blue=point['blue'],
            daa=point['daa'], deltaDaa=delta, simulatedMs=point['timestamp']-start['timestamp'],
            setupRemainingMs=SETUP_SECONDS*1000-elapsed, driveRemainingMs=int((self.deadline-now)*1000),
            prepareDaa=target, projectedPrepareElapsedMs=eta,
            preparationMarginMs=None if eta is None else limit-eta,
            preparationRisk=None if eta is None else eta >= limit,
            diagnosticOnly=True, qualification=False))
        self.anchor = dict(point), generation, step, elapsed
