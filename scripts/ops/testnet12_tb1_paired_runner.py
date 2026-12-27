"""Run the paired edge supervisor with its original heartbeat owner. Private only."""
from contextlib import contextmanager
import os
from pathlib import Path
import signal
import subprocess
import sys
import time

import testnet12_tb1_edge_runtime as edge
import testnet12_tb1_paired_metal as metal
from testnet12_public_fence_preflight import require, digest64
from testnet12_tb1_edge_lane import room
from testnet12_tb1_edge_worker.paired_authority import Authority, digest, encode, runtime, same, require_profile
from testnet12_tb1_edge_worker.paired_horizon import ParentHorizon
from testnet12_tb1_edge_worker.paired_clock import SOURCE
from testnet12_tb1_trial_progress import document, issue_once, read
from testnet12_tb1_trial_source import verification_binding

SCRIPT=Path(metal.__file__).resolve()
DRIVER=Path(__file__).resolve()


def stop(worker):
    require(type(worker.pid) is int and worker.pid>1 and worker.pid!=os.getpgrp(),'invalid helper group')
    live=worker.poll() is None
    try:
        os.killpg(worker.pid,signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        code=worker.wait(timeout=6)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(worker.pid,signal.SIGKILL)
        except ProcessLookupError:
            pass
        code=worker.wait(timeout=4)
    require(runtime.group_gone(worker.pid,time.monotonic()+3),'heartbeat exit unconfirmed')
    return dict(pid=worker.pid,runningBeforeStop=live,exitCode=code)


class _Phases:
    def __init__(self,review):
        self._profile()
        require(review['driver']==str(self._driver) and digest(self._driver.read_bytes())==review['files'][str(self._driver)]
                and digest(SCRIPT.read_bytes())==review['files'][str(SCRIPT)],'different heartbeat owner')
        metal.pinned()
        self.owner=review['files'][str(self._driver)]
        self.script=review['files'][str(SCRIPT)]
        self.watch=None
        self.worker=None
        self.completed=[]
        self.used=False

    def _guard(self,watch):
        a=watch.authority
        if self.watch is None:
            self.watch=watch
        require(watch is self.watch and type(a) is self._authority and a.root==watch.root and a.driver==self.owner
                and watch.guard() and a.check_setup() and digest(SCRIPT.read_bytes())==self.script
                and not os.path.lexists(a.root/'run/heartbeat-permit.json'),'foreign or busy heartbeat')
        return a

    @contextmanager
    def heartbeat(self,watch,*,drive=None,deadline=None):
        a=self._guard(watch)
        index=len(self.completed)
        require(self.worker is None and index<len(metal.PHASES) and (drive is not None)==(index==4)
                and (deadline==a.started+7155 if drive is not None else deadline is None),
                'wrong phase or deadline')
        phase=metal.PHASES[index]
        end=deadline if drive is not None else a.started+3000
        self.genesis=g=document(a.root/'run/clock')['genesis']
        require(digest64(g) and self._ledger(a,g),'wrong private clock')
        self.intent=path=a.control/(phase+'-intent.json')
        issue_once(path,dict(origin=a.origin,script=self.script,phase=phase,end=end,genesis=g))
        self.pin=pin=digest(read(path,private=True))
        self.argv=[sys.executable,'-I','-B',str(SCRIPT),str(path),pin]
        ready=a.control/(phase+'-ready.json')
        require(not os.path.lexists(ready) and self._guard(watch) is a,'prior heartbeat')
        with (a.control/(phase+'.log')).open('xb') as log:
            self.worker=p=subprocess.Popen(self.argv,stdin=subprocess.DEVNULL,stdout=log,stderr=subprocess.STDOUT,
                                            start_new_session=True,close_fds=True)
            try:
                while not os.path.lexists(ready) or ready.lstat().st_nlink!=1:
                    require(p.poll() is None and self._guard(watch) is a,'heartbeat lost before registration')
                    time.sleep(.05)
                require(same(document(ready),dict(pid=p.pid,intent=pin)) and p.poll() is None
                        and os.getpgid(p.pid)==p.pid and self._guard(watch) is a,'detached heartbeat')
                self.drive=drive
                yield p
            finally:
                status=stop(p)
                issue_once(a.control/(phase+'-stop.json'),status)
                if drive is not None:
                    issue_once(drive.path/'heartbeat-exit.json',status)
            require(status['runningBeforeStop'] and status['exitCode'] in (0,-signal.SIGTERM),
                    'abnormal heartbeat stop')
        self.completed.append(phase)
        self.worker=None

    def register(self,*,started,fleet,rounds,worker,guard,deadline):
        a=self._guard(self.watch)
        drive=self.drive
        root,logs=a.root,a.logs
        require(not self.used and tuple(self.completed)==metal.PHASES[:4] and started==a.started
                and deadline==started+7155 and worker is self.worker and worker.poll() is None
                and list(worker.args)==self.argv and os.getpgid(worker.pid)==worker.pid and guard() is True
                and drive.root==root and drive.path==logs/'drive' and drive.fleet is rounds.fleet is fleet
                and drive.rounds is rounds and rounds.directory==drive.path and fleet.source_turns is self._turns
                and fleet.after['genesis']==self.genesis and fleet.after['network']=='devnet-1'
                and fleet.after['build']['sourceCommit']==drive.cfg['build']['commit']==SOURCE
                and rounds.generation['generation']==1 and rounds.point==document(root/'standby/accepted-7.json')['child']
                and fleet.fleet(synced=True)==rounds.point and list(fleet.epochs)==[0]*8
                and digest(read(self.intent,private=True))==self.pin,'unbound drive or heartbeat')
        self.used=True
        active=read(logs/'active.json',private=True)
        row=runtime.parse(active)
        binding=self._ledger(a,self.genesis)
        a._active(row,binding)
        require(row['end']==started+7200 and row['peers']==list(fleet.ids)
                and len(set(fleet.ids))==8 and worker.pid not in row['pids'] and os.getpid() not in row['pids']
                and row['verified']==digest(read(logs/'observer-report.json',private=True))
                and same(row['verification'],binding)
                and not any(os.path.lexists(p) for p in (a.worker,logs/'paid-parent-start.json',
                    logs/'paid-parent-result.json',drive.path/'heartbeat-exit.json')), 'different active drive')
        record=dict(started=started,driveDeadline=deadline,stopDeadline=started+7200,driver=a.driver,
                    pid=os.getpid(),heartbeat=worker.pid,script=self.script,intent=self.pin,source=SOURCE,
                    genesis=self.genesis,manifest=digest(drive.session.manifest),initial=rounds.point,
                    peers=list(fleet.ids),active=digest(active),verified=row['verified'])
        runtime.exclusive(drive.path/'paid-drive-start.json',encode(record))
        require(guard() and self._guard(self.watch) is a,'lost drive during registration')


class Runner(_Phases):
    _driver = DRIVER
    _turns = True
    _authority = Authority

    def _profile(self):
        require_profile()

    def _ledger(self, a, genesis):
        return verification_binding(a.target,a.root,genesis,SOURCE)

    def run(self,watch,resources,*,extra_base,funded,duties):
        a=self._guard(watch)
        require(not self.used and tuple(self.completed)==metal.PHASES[:4] and resources.watch is watch,
                'incomplete setup or duplicate drive')
        result=edge.supervise(a.root,commit=SOURCE,genesis=self.genesis,extra_base=extra_base,
              funded_sha256=funded,duties_sha256=duties,watch=watch,
              worker_context=lambda d,end:self.heartbeat(watch,drive=d,deadline=end),
              register=self.register,room=room,horizon_factory=ParentHorizon,paired_resources=resources)
        require(self.used and self.worker is None and tuple(self.completed)==metal.PHASES,'missing phase shutdown')
        return result
