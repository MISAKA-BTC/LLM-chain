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
from testnet12_public_fence_preflight import require, uint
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


def heartbeat_step(point, stamp, *, first):
    """Plan one bounded command for a linear pre-award private heartbeat.

    The next header can already advance DAA when the selected parent holds
    the slot. Otherwise the new reference needs one interval, measured from
    its header, not from a previous command. Only the miner decides eligibility.
    """
    from testnet12_public_fence_preflight import digest64
    interval = progress.HEARTBEAT_INTERVAL_MS
    daa, virtual, header = (point[k] for k in ('daa', 'virtual', 'timestamp'))
    require(all(uint(v) for v in (stamp, daa, virtual, header)) and type(first) is bool
            and uint(point['algo']) and point['algo'] == 8
            and digest64(point['sink']) and digest64(point['parent']) and point['sink'] != point['parent']
            and point['parents'] == [point['parent']] and daa <= virtual <= daa + 1,
            'not a linear heartbeat observation')
    next_slot = header + interval
    if virtual > daa and first:
        # Wake the miner once without charging another full 120 s.
        target = stamp + 1
    elif virtual == daa and stamp < next_slot:
        target = min(stamp + interval, next_slot)
    else:
        target = stamp + interval
    require(uint(target) and uint(next_slot) and stamp < target <= stamp + interval,
            'bad heartbeat command')
    return target, virtual == daa and target < next_slot


def _identity(path):
    try:
        meta = path.lstat()
    except FileNotFoundError:
        return None
    return (meta.st_dev, meta.st_ino, meta.st_size, meta.st_mtime_ns, meta.st_ctime_ns)


@contextmanager
def _slot_report(permit, point):
    """Optional native miner report. Never create, replace or revoke a permit."""
    root = permit.parent
    private_directory(root)
    sink, daa = point['sink'], point['virtual']
    request = root / f'heartbeat-slot-{sink}-{daa}.request'
    reply = root / 'heartbeat-slot.json'
    before = _identity(reply)
    fd = os.open(request, os.O_WRONLY | os.O_NOFOLLOW | os.O_CREAT | os.O_EXCL, 0o600)
    try:
        def read():
            if os.path.lexists(request):
                return None
            # The native writer renames a complete reply before unlinking the
            # request. A previous reply never counts as a new observation.
            signature = _identity(reply)
            if signature is None or signature == before:
                return None
            require(signature[2] <= 1024, 'oversize heartbeat slot report')
            data = progress.document(reply)
            require(_identity(reply) == signature and type(data) is dict
                    and set(data) == {'sink','daa','opensMs'} and data['sink'] == sink
                    and uint(data['daa']) and data['daa'] == daa and uint(data['opensMs']),
                    'changed or unrelated heartbeat slot report')
            return data['opensMs'], signature
        yield read
    finally:
        try:
            try:
                current = request.lstat()
            except FileNotFoundError:
                pass
            else:
                require(os.path.samestat(os.fstat(fd), current) and current.st_size == 0
                        and current.st_nlink == 1, 'replaced heartbeat slot request')
                request.unlink(missing_ok=True)
        finally:
            os.close(fd)


class Controller:
    def __init__(self, root, after, origin, initial, guard):
        self.root = root
        self.path = root/'run'/'clock'
        self.origin = origin
        self.stamp = initial['timestampMs']
        self.setup_clock = dict(commands=0, wakeups=0, intermediate=0, advanceMs=0,
                                barrierNs=0, ceilingWaitNs=0, submissionWaitNs=0,
                                slotRequests=0, slotReports=0, slotSteps=0)
        self._slot = None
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

    def paired_tick(self, stop, point):
        from testnet12_tb1_edge_model_gate import PREPARE
        pending, self._slot = self._slot, None
        require(self.fleet.source_turns is True, 'wrong clock profile')
        if point['daa'] >= PREPARE or point['algo'] != 8:
            return self.tick(stop)
        first = getattr(self, '_woken', None) != point['sink']
        target, intermediate = heartbeat_step(point, self.stamp, first=first)
        previous = self.stamp
        permit = self.path.with_name('heartbeat-permit.json')
        wire = canonical(dict(revocableCoinbaseOnlySink=point['sink'], daa=point['virtual']))
        identity = _identity(permit)
        slot_used = False
        # Only a revocable empty permit with a new reference can ask. Leave
        # transaction permits and the first 1 ms wake on a held slot alone.
        if first and point['virtual'] == point['daa'] and identity is not None and (
                progress.read(permit, private=True) == wire):
            self.check()
            self.setup_clock['slotRequests'] += 1
            with _slot_report(permit, point) as read:
                moved = self._tick(stop, target, intermediate, record=True)
                report = read() if moved else None
            if report is not None:
                self.setup_clock['slotReports'] += 1
                opens, signature = report
                if self.stamp < opens <= self.stamp + progress.HEARTBEAT_INTERVAL_MS:
                    self._slot = dict(point), self.stamp, identity, opens, signature
        elif pending and pending[:3] == (point, previous, identity):
            opens, signature = pending[3:]
            reply = self.path.with_name('heartbeat-slot.json')
            def checked_stop():
                if stop():
                    return True
                require(_identity(permit) == identity and progress.read(permit, private=True) == wire
                        and _identity(reply) == signature, 'changed slot report or empty permit')
                return False
            target, intermediate, slot_used = opens, False, True
            moved = self._tick(checked_stop, target, intermediate, record=True)
        else:
            moved = self._tick(stop, target, intermediate, record=True)
        if moved:
            counts = self.setup_clock
            counts['commands'] += 1
            counts['slotSteps'] += int(slot_used)
            counts['wakeups'] += int(point['virtual'] > point['daa'] and
                                     getattr(self, '_woken', None) != point['sink'])
            counts['intermediate'] += int(intermediate)
            counts['advanceMs'] += target - previous
            self._woken = point['sink']

    def tick(self, stop):
        self._tick(stop, self.stamp+progress.HEARTBEAT_INTERVAL_MS, False)

    def _tick(self, stop, target, intermediate, *, record=False):
        self.check()
        require(uint(target) and self.stamp < target <= self.stamp + progress.HEARTBEAT_INTERVAL_MS,
                'clock step outside the original interval')
        waiting = time.monotonic_ns()
        while self.limit()<=target+1000:
            self.check()
            if stop():
                return
            time.sleep(.05)
        ceiling_wait = time.monotonic_ns() - waiting
        pointer = self.journal.lstat() if os.path.lexists(self.journal) else None
        if stop():
            return
        with progress.staged(self.path,self.command(target)) as tmp:
            self.check()
            if stop():
                return
            require(target+1000 < self.limit(), 'private clock ceiling regressed during validation')
            os.replace(tmp,self.path)
            self.stamp = target
            sync_directory(self.path.parent)
        before_ack = time.monotonic_ns()
        self.fleet.barrier(target)
        after_ack = time.monotonic_ns()
        if record:
            self.setup_clock['barrierNs'] += after_ack - before_ack
            self.setup_clock['ceilingWaitNs'] += ceiling_wait
        if intermediate:
            # Return through advance_pass for another permit, pool and
            # submission check before any further clock write.
            return True
        until = time.monotonic()+1.1
        while pointer is not None and time.monotonic()<until and os.path.samestat(pointer,self.journal.lstat()):
            self.check()
            time.sleep(.1)
        if record:
            self.setup_clock['submissionWaitNs'] += time.monotonic_ns() - after_ack
        return True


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
    if active.get('sourceTurns') is True:
        require(launch is not None, 'source turn without funded worker')
        launch['floorParent'] = str(root/'run/floor-parent')
        if 'initialScope' in active:
            launch['initialScope'] = active['initialScope']
    for i,pid in enumerate(active['pids']):
        require(type(pid) is int and pid>1,'invalid observer pid')
        if launch is None:
            argv,_ = local.launch_settings(root,cfg,i,observed['origin'])
            argv.append('--palw-tb1-custody-dir='+str(root/f'holder-{i}'))
        else:
            argv,_ = settings(root,cfg,i,observed['origin'],launch)
            actual = subprocess.check_output(['ps','eww','-p',str(pid),'-o','command='],text=True,timeout=10).split()
            check_source_environment(launch,i,actual)
            turns = [v for v in actual if v.startswith(('MISAKA_PRIVATE_FLOOR_PARENT=', 'MISAKA_PRIVATE_SOURCE_ONLY='))]
            expected = ['MISAKA_PRIVATE_SOURCE_ONLY=1'] if i==0 and ('floorParent' not in launch or 'initialScope' in launch) else []
            if i==0 and 'floorParent' in launch:
                expected.append('MISAKA_PRIVATE_FLOOR_PARENT='+launch['floorParent'])
            require(sorted(turns)==sorted(expected), 'live private payment producer gate changed')
            require([a for a in actual if a.startswith('--palw-')] == [a for a in argv if a.startswith('--palw-')],
                    'running PALW flags differ from isolated launch')
        require(progress.document(root/'runtime'/f'node-{i+1}.json')==dict(pid=pid,argv=argv),
                'changed holder launch record')
        ports = (cfg['ports'][i][2],cfg['candidates'][i]['port'])
        for port in ports:
            check_listener(pid, port)


def supervise(root, *, commit, genesis, extra_base, funded_sha256, duties_sha256, watch,
              worker_context, prepare=None, register, room, horizon_factory, paired_resources=None, first_resources=None):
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
    from testnet12_tb1_edge_worker.scope import PAIRED, FIRST_MODE, AWARD, first_active
    first = os.getenv('RETRY_SCOPE') == FIRST_MODE
    require(active.get('initialScope') == (FIRST_MODE if first else None), 'changed first observer mode')
    require((active.get('sourceTurns') is True)==(os.getenv('RETRY_SCOPE') in (PAIRED,AWARD)),
            'paired scope changed after restart')
    require(first == (first_resources is not None), 'wrong first resource profile')
    if first:
        from testnet12_tb1_first_setup import FirstResources, FirstPreparation, FirstParent, FirstWatch
        from testnet12_tb1_edge_worker.paired_horizon import FirstHorizon
        require(prepare is None and paired_resources is None and type(first_resources) is FirstResources
                and first_resources.watch is watch and type(watch) is FirstWatch
                and horizon_factory is FirstHorizon and INITIAL_OBSERVATION is True
                and first_active(active), 'unbound initial setup')
    elif active.get('sourceTurns') is True:
        require(prepare is None and paired_resources is not None and paired_resources.watch is watch,
                'paired restart requires session-bound resources')
    else:
        require(callable(prepare) and paired_resources is None, 'wrong single-job preparation')
    report = progress.read(logs/'observer-report.json',private=True)
    observed = progress.decode(report)
    started = watch.authority.started
    def check_plan():
        if first:
            from pathlib import Path
            from testnet12_tb1_first_inventory import check_active, restart_binding
            data = progress.document(root/'after.json')
            require(data['genesis'] == genesis and data['build']['sourceCommit'] == commit,
                    'different first runtime identity')
            check_active(root, active, restart_binding(Path(active['verification']['path']),root,data))
        elif active.get('sourceTurns') is True:
            from pathlib import Path
            from testnet12_tb1_trial_source import verification_binding
            plan = active['verification']
            require(verification_binding(Path(plan['path']),root,genesis,commit)==plan,
                    'changed paired verification plan')
    check_plan()
    setup_limit = min(SETUP_SECONDS,3000) if first or active.get('sourceTurns') is True else SETUP_SECONDS
    require(__debug__ and watch.root==root and watch.guard() is True and watch.authority.check_setup()
            and isfinite(started) and 0<started<=time.monotonic()<started+setup_limit and isfinite(active['end'])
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
            require(time.monotonic()<started+setup_limit and watch.guard() is True,'paid preparation stopped')
        else:
            drive.cuts.guard()

    with connected(root,extra_base=extra_base,logs=logs,ids=active['peers'],origin=observed['origin'],
                   initial=observed['initial'],guard=guard,commit=commit,genesis=genesis) as control:
        bind_nodes(root,active,extra_base,observed,funded_sha256=funded_sha256)
        fleet = control.fleet
        fleet.source_turns = active.get('sourceTurns') is True
        drive = EdgeDrive(root,fleet,control.check,funded_sha256=funded_sha256,
                          duties_sha256=duties_sha256,observed=observed)
        drive.pace_report = DrivePace(started, deadline,
                                      lambda name, row: retained(drive.path/name, canonical(row)),
                                      initial=INITIAL_OBSERVATION,
                                      setup_clock=control.setup_clock if fleet.source_turns else None)
        with ExitStack() as paid_stack:
            with worker_context(drive,deadline) as worker:
                control.check()
                register(started=started,fleet=fleet,rounds=drive.rounds,worker=worker,guard=outer,deadline=deadline)
                if fleet.source_turns and not first:
                    from testnet12_tb1_edge_worker.paired_parent import Parent
                    drive.paired_parent = Parent(drive,worker,watch,deadline,outer,active)
                    from testnet12_tb1_paired_setup import Preparation
                    prep = Preparation(drive,watch,paired_resources)
                elif first:
                    drive.first_parent = FirstParent(drive,worker,watch,deadline,outer,active)
                    prep = FirstPreparation(drive,watch,first_resources)
                else:
                    prep = prepare(fleet,drive.rounds,drive.balances.owners,watch,control.check)
                def paired_tick(stop):
                    return control.paired_tick(stop, drive.rounds.point)
                advance = paired_tick if fleet.source_turns and not first else control.tick
                result = drive.run(prep=prep,stack=paid_stack,tick=advance,pace=ExchangePace(),
                                   room=room,deadline=deadline,outer_guard=outer,horizon_factory=horizon_factory)
        from testnet12_tb1_trial_pair import SingleJobSession
        if isinstance(drive.cuts, SingleJobSession) or (drive.cuts is not None and getattr(drive.cuts,'initial_window',False) is True):
            require(drive.finished and result.get('sessionComplete') is False
                    and result.get('qualification') is False and result.get('firstObservationComplete') is True
                    and result.get('workerStopSha256'), 'incomplete initial shutdown audit')
        else:
            require(drive.finished and result.get('sessionComplete') is True,'incomplete paid shutdown audit')
        check_plan()
        if fleet.source_turns and not first:
            drive.paired_parent.publish(result)
        elif first:
            require(type(drive.cuts) is SingleJobSession and result['sessionComplete'] is False
                    and result['firstObservationComplete'] is True, 'first drive changed scope')
            drive.first_parent.publish(result)
        return result


class DrivePace:
    """Read-only timing of this isolated profile. Never supply a clock or an admission."""
    def __init__(self, started, deadline, emit, *, initial=False, setup_clock=None):
        self.setup_clock = setup_clock
        self.initial = initial
        self.started = started
        self.deadline = deadline
        self.emit = emit
        self.anchor = None
        self.last = None
        self.steps_by_kind = {}

    def completed_step(self, submitted, receipt, marks):
        # Inclusive of any clock waits inside advance. Bounded to four rows,
        # emitted via the existing pace snapshots only after both guards pass.
        key = ('send' if submitted else 'quiet') + ('+receipt' if receipt else '')
        phases = ('precheckNs', 'advanceNs', 'recordNs', 'receiptNs',
                  'committeeNs', 'followNs', 'finishNs')
        totals = self.steps_by_kind.setdefault(key, {'count': 0})
        totals['count'] += 1
        for name, start, end in zip(phases, marks[:-1], marks[1:], strict=True):
            totals[name] = totals.get(name, 0) + end - start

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
        extra = {'completedSteps': {k: dict(v) for k, v in self.steps_by_kind.items()}}
        if self.setup_clock is not None:
            # Only the paired pre-bind clock is measured. Keep immutable
            # snapshots even when the next sample reuses the same counters.
            margin = SETUP_SECONDS*1000-elapsed
            left = target - point['daa']
            extra['pairedClock'] = dict(self.setup_clock)
            extra['remainingMeanMsPerDaaExclusive'] = (
                dict(numerator=margin, denominator=left) if margin > 0 and left > 0 else None)
        self.emit(f'pace-{step}.json', dict(
            fromGeneration=prior, generation=generation, steps=step-count, elapsedMs=elapsed,
            intervalMs=dt, fromTip=start['sink'], tip=point['sink'], blue=point['blue'],
            daa=point['daa'], deltaDaa=delta, simulatedMs=point['timestamp']-start['timestamp'],
            setupRemainingMs=SETUP_SECONDS*1000-elapsed, driveRemainingMs=int((self.deadline-now)*1000),
            prepareDaa=target, projectedPrepareElapsedMs=forecast(target),
            diagnosticOnly=True, qualification=False, **extra))
        self.anchor = dict(point), generation, step, elapsed
