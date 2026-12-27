"""Private parent lifecycle. No new approval, process spawning or source selection here.

The outer driver registers the heartbeat and retains custody through shutdown.
The worker runtime consumes the independently bound one-use authorization.
"""
from contextlib import contextmanager
from copy import deepcopy
from pathlib import Path
import os
import signal
import time

from testnet12_public_fence_preflight import digest64, require
from testnet12_tb1_trial_progress import read
from testnet12_tb1_trial_pair import PaidSession, PairCuts
from testnet12_tb1_trial_paid import CLOSE
from testnet12_tb1_trial_source import verification_binding
from . import paid_runtime as runtime
from .paid_observer import parse, same, Pins
from .scope import PAIR, PAIRED

encode = runtime.w.encode
digest = runtime.digest


def require_profile():
    # A scope is a restriction only. It cannot authorize the independent launch.
    require(__debug__ and os.getenv('RETRY_SCOPE') == PAIRED
            and (runtime.SETUP_SECONDS, runtime.DRIVE_SECONDS, runtime.TOTAL_SECONDS) == (3000,7155,7200),
            'paired driver needs original 3000/7200 limits')


def lifetime(root, header, heartbeat, shape, *, expected=None):
    """Check retained process records. Alone this cannot establish a live run."""
    logs = root/'paid-worker-runtime'
    def load(name):
        raw = read(logs/(name+'.json'),private=True)
        if expected is not None:
            require(expected[name]==raw, 'worker record differs from process owner')
        return parse(raw)
    start = header['started']
    require(0 < start and header['setupDeadline']==start+3000 and
            header['driveDeadline']==start+7155 and header['stopDeadline']==start+7200,
            'wrong original process deadlines')
    claim, boot, stop = load('claim'), load('started'), load('stopped')
    pids = boot['pids']
    n = len(shape.order)
    require(same([claim[k] for k in ('source','genesis','scope')],[header[k] for k in ('source','genesis','scope')])
            and boot['qualification'] is False and len(pids)==len(set(pids))==n
            and all(type(pid) is int and pid>1 and pid!=heartbeat['pid'] for pid in pids),
            'wrong worker roster or authority')
    last = claim['monotonicNs']
    require(type(last) is int and last/1e9>=start,'claim precedes original session')
    first = None
    for i in shape.order:
        intent, launch = load(f'intent-{i}'),load(f'launch-{i}')
        first = first or launch['point']
        require(intent['index']==launch['index']==i and launch['pid']==pids[i]
                and launch['point']==first and digest64(first) and launch['scope']==claim['scope']
                and intent['commandSha256']==digest(encode(launch['argv']))
                and last<=intent['monotonicNs']<=launch['monotonicNs']<=boot['monotonicNs'],
                'changed command, selection or worker order')
        last = launch['monotonicNs']
    require(boot['monotonicNs']/1e9<header['setupDeadline'] and boot['monotonicNs']<=stop['monotonicNs']
            and stop['monotonicNs']/1e9<header['stopDeadline'], 'late worker start or shutdown')
    require(heartbeat['runningBeforeStop'] is True and type(heartbeat['pid']) is int and heartbeat['pid']>1
            and type(heartbeat['exitCode']) is int and heartbeat['exitCode'] in (0,-signal.SIGTERM)
            and stop['abnormal'] is False and stop['bound'] is True and stop['issues']==[]
            and stop['qualification'] is False and stop['started']==n
            and set(stop['exits'])=={str(i) for i in shape.order}
            and all(type(code) is int and code in (0,-signal.SIGTERM) for code in stop['exits'].values()),
            'unconfirmed heartbeat or worker shutdown')
    return dict(started=n,elapsedSetupMs=int(boot['monotonicNs']/1e6-start*1000),
                elapsedStopMs=int(stop['monotonicNs']/1e6-start*1000),qualification=False)


def live_receipts(rt,session,point,view):
    """In addition to the generation-7 award and clock checks, retain all ten service cuts."""
    owner, pair = rt.owner,session.pair
    rounds = owner.rounds
    require(type(session) is PaidSession and type(pair) is PairCuts and session.complete is True
            and owner is session.owner and session.started==rt.started and pair.end==rt.started+7155
            and session.first==5 and rt.ready and owner.bound and owner.observer.continuous
            and rounds.fleet is session.f is pair.f and owner.shape==PAIR
            and len(owner.observer.jobs)==2 and set(pair.cuts)==set(pair.jobs)=={5,6}
            and point==rounds.point and view==rounds.committee and view['currentGeneration']==rounds.generation
            and rounds.generation['generation']==7 and view['selectedTip']==point['sink']
            and view['selectedTipBlueScore']==point['blue'] and view['nowDaa']==point['daa']
            and list(session.f.epochs)==[0]*8 and list(session.f.ids)==rt.peers
            and session.f.fleet(synced=True)==point,'wrong terminal paid fleet')
    session.guard()
    owner.observer.guard()
    jobs=[]
    for i,job in enumerate(owner.observer.jobs):
        n=5+i
        cut,award = pair.cuts[n],pair.awards[n]
        stages = owner.accepted[i]
        require(job is pair.jobs[n] and job.started==rt.started and job.generation==n
                and job.assignment==cut.assignment and digest64(job.assignment)
                and job.pending is None and not job.reviewed and job.done==stages
                and stages.keys()==CLOSE.keys() and set(stages.values())==cut.edges.keys()
                and all(k in pair.settled and cut.edges[k][0]==purpose for purpose,k in stages.items())
                and award['claim']==job.job_ref[:64].hex() and award['final']==stages['Final']
                and award['receipt']['block']==owner.awards[i], 'different service or award group')
        jobs.append(dict(generation=n,claim=award['claim'],blocks=dict(stages),award=owner.awards[i]))
    first=pair.first_final_receipt
    require(first['generation']==5 and first['assignment']==pair.cuts[5].assignment!=pair.cuts[6].assignment
            and first['scope']=='isolatedSelectedReceipt' and first['publicFinalVerified'] is False
            and first['matchingSyncedPeers']==8 and first['claim']==jobs[0]['claim']!=jobs[1]['claim']
            and first['stages']==jobs[0]['blocks'] and first['includedBlock']==jobs[0]['blocks']['Final']
            and digest64(first['acceptingBlock']) and first['acceptingBlock']!=first['includedBlock']
            and 0<=first['acceptingDaa']<=point['daa'] and len(pair.settled)==10
            and pair.settled=={v for row in jobs for v in row['blocks'].values()},'missing first Final or shared stage')
    session.guard()
    return dict(selected=point['sink'],generation=7,jobs=jobs,fees=dict(owner.total),requests=owner.count)


def _observe(capture, point, protected):
    """Bracket eight fresh fee snapshots with the exact selected history."""
    from testnet12_tb1_edge_confirmed import _peer
    from testnet12_tb1_edge_model_gate import selected
    from testnet12_tb1_edge_paid_inputs import pin
    fleet = capture.fleet
    require(not capture.failed and capture.history and capture.expected==pin(capture.plan)
            and fleet.fleet(synced=True)==point and fleet.after==capture.native
            and list(fleet.epochs)==[0]*8, 'different fee history')
    capture.failed=True
    addresses = sorted({row['address'] for row in capture.plan['chain']['requirements']})
    reads=fleet._all(lambda peer:capture._one(peer,point,dict(addresses=addresses,outpoints=[])))
    require(len(reads)==8 and fleet.fleet(synced=True)==point,'incomplete selected fee snapshot')
    history=reads[0]['history']
    selected(history,point)
    digest_history=pin(history)
    peers=[_peer(capture.plan,i,row,digest_history,digest_history,protected) for i,row in enumerate(reads)]
    require(fleet.fleet(synced=True)==point and list(fleet.epochs)==[0]*8 and fleet.after==capture.native,
            'fee selection moved')
    capture.history=deepcopy(history)
    capture.failed=False
    return dict(history=history,peers=peers)


def _inputs(prep,drive,watch,point,*,turns):
    """Bind the existing setup resources without calling the legacy parent's attach."""
    from testnet12_tb1_edge_paid_inputs import pin
    from .fee_overlap import FeeGuard, selected_views
    from .worker_connection import RequestCount
    prep.check()
    capture=prep.capture
    resources=prep.resources
    require(prep.failed is False and prep.drive is drive and prep.watch is watch and prep.rounds is drive.rounds and prep.role_owners is drive.balances.owners
            and prep.lane.sealed and not prep.bound and capture.fleet is drive.fleet
            and drive.fleet.source_turns is turns and drive.fleet.fleet(synced=True)==point
            and prep.hook.gate.records['capital']['child']==point['sink']
            and prep.report_pin==pin(prep.report) and capture.expected==pin(capture.plan)
            and resources.selected_inputs is prep.inputs and prep.inputs.prep is prep,
            'unconfirmed admission or detached payment guard')
    prep.bound=True
    bridge,owner,grant,grant_pin=resources.connection(point,prep.report_pin)
    require(owner['started']==watch.authority.started and same(bridge['static']['plan'],resources.plan)
            and type(owner['requests']) is RequestCount
            and owner['requests'].path==drive.root/'claim-worker-launch/producer-requests'
            and owner['requests'].genesis==drive.fleet.after['genesis'] and owner['requests']()==0,
            'different paid plan, start or source monitor')
    bridge=dict(bridge,observe=prep.hook.observe,report=prep.report,report_pin=prep.report_pin,
                funding_plan=capture.plan)
    observe=selected_views(capture,read=_observe,get_aux=prep.inputs.get_aux,
                           other_reservations=prep.inputs.other_reservations)
    fees=FeeGuard(bridge,owner,observe=observe,rounds=prep.rounds,owners=prep.role_owners)
    resource_guard=owner['outer_guard']
    owner=dict(owner,funds=fees,outer_guard=lambda:watch.guard() is True and resource_guard() is True)
    require(owner['outer_guard']() and drive.fleet.fleet(synced=True)==point, 'revoked or changed paid setup')
    watch.authority.bind(approval_dir=grant,approval_sha256=grant_pin,bridge=bridge,owner=owner)
    return bridge,owner


def paired_inputs(prep,drive,watch,point):
    return _inputs(prep,drive,watch,point,turns=True)


class _Parent:
    def __init__(self,drive,worker,watch,deadline,outer,active):
        self._profile()
        self.drive,self.worker,self.watch,self.outer = drive,worker,watch,outer
        root=self.root=drive.root
        self.pins=Pins()
        self.started=start=watch.authority.started
        self.deadline=deadline
        self.active=active
        self.used=False
        self.result=None
        self.exit=drive.path/'heartbeat-exit.json'
        self.target=root/'runtime/paid-parent-result.json'
        self.pid=worker.pid
        self.commands=tuple(worker.args)
        active_raw=self.pins.read(root/'runtime/active.json')
        start_raw=self.pins.read(drive.path/'paid-drive-start.json')
        reg=self.reg=parse(start_raw)
        self.registration=digest(start_raw)
        require(watch.root==root and drive.path==root/'runtime/drive' and self._observers(active)
                and same(parse(active_raw),active) and active['end']==start+7200 and deadline==start+7155
                and start<=time.monotonic()<start+3000 and reg['started']==start
                and reg['pid']==os.getpid() and reg['heartbeat']==self.pid and self.pid not in active['pids']
                and reg['driveDeadline']==deadline and reg['stopDeadline']==active['end']
                and reg['active']==digest(active_raw) and reg['verified']==active['verified']
                and reg['verified']==digest(self.pins.read(root/'runtime/observer-report.json'))
                and reg['peers']==active['peers']==list(drive.fleet.ids) and len(set(reg['peers']))==8
                and reg['initial']==drive.rounds.point and reg['genesis']==drive.fleet.after['genesis']
                and reg['source']==drive.fleet.after['build']['sourceCommit']
                and not os.path.lexists(self.target),'unbound paired drive')
        self.check_plan()
        self.live()

    def live(self):
        self.pins.guard()
        require(self.outer() is True and self.watch.guard() is True and self.watch.authority.started==self.started
                and self.worker.pid==self.pid and self.pid==os.getpgid(self.pid) and self.worker.poll() is None
                and tuple(self.worker.args)==self.commands and not os.path.lexists(self.exit)
                and not os.path.lexists(self.target) and self.started<=time.monotonic()<self.deadline,
                'lost paired process owner or expired drive')

    @contextmanager
    def attach(self,point,prep):
        require(not self.used and self.drive.rounds.point==point and self.drive.fleet.fleet(synced=True)==point
                and not os.path.lexists(self.drive.permit) and self.watch.authority.check_setup(),
                'reused or stale paired drive')
        self.used=True
        self.live()
        # This adapter provides inputs only. Runtime consumes the independently
        # bound approval and applies the same launch, source and worker checks.
        bridge,owner=self._inputs(prep,point)
        require(owner['started']==self.started and owner['candidate']['genesis']==self.reg['genesis']
                and owner['candidate']['sourceCommit']==self.reg['source']
                and Path(bridge['static']['root'])==self.root and bridge['funding_plan']['peers']==self.reg['peers']
                and self.watch.authority.started==self.started and time.monotonic()<self.started+3000,
                'different paid launch identity')
        rt=runtime.Runtime(bridge=bridge,owner=owner,authority=self.watch.authority)
        require(rt.shape==self._shape and self._accepts(rt)
                and rt.peers==self.reg['peers'],'inspection cannot extend to the paired drive')
        header=dict(started=self.started,setupDeadline=self.started+3000,driveDeadline=self.deadline,
                    stopDeadline=self.started+7200,genesis=self.reg['genesis'],source=self.reg['source'],
                    scope=digest(rt.scope),driver=self.reg['driver'],verification=self.active['verification'])
        initial=encode(header)
        startfile=self.root/'runtime/paid-parent-start.json'
        runtime.exclusive(startfile,initial)
        require(self.pins.read(startfile)==initial,'changed paired start')
        result=dict(header,sessionComplete=False,qualification=False,settlementVerified=False,
                    publicReproduction=False,driveStartSha256=self.registration)
        original=encode(result)
        with rt:
            observed=[]
            def finish(session,row,view):
                if observed:
                    observed.append(None)
                    raise ValueError('repeated paired observation')
                observed.append(None)
                require(session is self.drive.cuts and session.owner is rt.owner
                        and self.drive.rounds is rt.owner.rounds,'different or repeated terminal owner')
                self.live()
                snap=self._observe(rt,session,row,view)
                self.live()
                observed[0]=deepcopy(snap)
            yield rt,finish,result
            require(encode(result)==original and len(observed)==1 and observed[0] and
                    self.worker.poll() in (0,-signal.SIGTERM) and self.worker.pid==self.pid
                    and runtime.group_gone(self.pid,min(time.monotonic()+3,header['stopDeadline'])),
                    'missing paired observation or live heartbeat')
            heartbeat=parse(self.pins.read(self.exit))
            require(same(heartbeat,dict(pid=self.pid,runningBeforeStop=True,exitCode=self.worker.returncode)),
                    'different heartbeat exit')
            rt.guard()
        self.pins.guard()
        stats=lifetime(self.root,header,heartbeat,self._shape,expected=rt.history)
        exits=parse(rt.history['stopped'])['exits']
        pids=parse(rt.history['started'])['pids']
        require(all(rt.processes[i].pid==rt.records[i]==pids[i] and rt.processes[i].returncode==exits[str(i)]
                    for i in self._shape.order) and rt.owner.requests()==observed[0]['requests'],
                'different worker handle or late request')
        self.check_plan()
        require(time.monotonic()<header['stopDeadline'],'late paired shutdown')
        result.update(self._completion(),observation=observed[0],heartbeat=heartbeat,lifetime=stats,
                      workerStopSha256=digest(rt.history['stopped']),finished=time.monotonic())
        self.result=encode(result)

    def publish(self,result):
        self.pins.guard()
        self.check_plan()
        require(self.result==encode(result) and self.watch.guard() is True and time.monotonic()<self.started+7200
                and self.drive.finished and not self.drive.failed,'incomplete or changed paired result')
        runtime.exclusive(self.target,self.result)


class Parent(_Parent):
    _shape = PAIR

    def _profile(self):
        require_profile()

    def _observers(self, active):
        return active.get('sourceTurns') is True and 'initialScope' not in active

    def check_plan(self):
        plan=self.active['verification']
        require(verification_binding(Path(plan['path']),self.root,self.reg['genesis'],self.reg['source'])==plan,
                'changed paired verification plan')

    def _inputs(self, prep, point):
        return paired_inputs(prep,self.drive,self.watch,point)

    def _accepts(self, rt):
        return 'observation' not in rt.approved_plan and rt.owner.generation == 5

    def _completion(self):
        return dict(sessionComplete=True)

    def _observe(self, rt, session, row, view):
        snap=live_receipts(rt,session,row,view)
        raw=self.pins.read(self.drive.path/'paired-awards.json')
        data=parse(raw)
        require(same(data,dict(selected=row,requests=snap['requests'],fees=snap['fees'],
                              jobs=[session.pair.awards[n] for n in (5,6)],
                              terminalAccounting=session.pair.terminal_accounting,
                              settlementVerified=False,publicReproduction=False)),
                'award evidence differs from live terminal state')
        return dict(snap,pairedAwardsSha256=digest(raw))


def setup_parent(drive):
    """Select the already installed owner. No conversion or fallback between profiles."""
    if hasattr(drive, 'first_parent'):
        from .first_parent import controller
        return controller(drive)
    return drive.paired_parent


def matches_turns(drive):
    if hasattr(drive, 'first_parent'):
        return setup_parent(drive)._shape.jobs == 1
    return drive.fleet.source_turns is True
