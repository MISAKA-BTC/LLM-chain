"""The original parent owns the whole private run, including fleet shutdown."""
from contextlib import contextmanager
import math
import os
import shutil
import signal
import threading
import time

from testnet12_public_fence_preflight import require
from testnet12_tb1_trial_local import space
from testnet12_tb1_trial_progress import document, private_directory
from .paired_parent import PAIR, require_profile, runtime, encode
from .paid_observer import parse, same, Pins


class _Watch:
    def __init__(self, root, authority, paths):
        self._profile()
        self.root, self.session = root, root.parent
        self.authority, self.started = authority, authority.started
        require(type(self.started) in (int, float) and math.isfinite(self.started)
                and 0 < self.started <= time.monotonic() < self.started + 3000, 'late private start')
        private_directory(self.session)
        self.paths = (*paths, self.session.parent, self.session, root, root/'runtime')
        self.lock = threading.RLock()
        self.stopping = threading.Event()
        self.done = threading.Event()
        self.closing = threading.Event()
        self.first_failure = None
        self.stop_signal = None
        self.ready = None
        self.pins = Pins()
        self.shutdown = False
        self.thread = threading.Thread(target=self._monitor, name='paid-pair-watch', daemon=True)

    def _on_signal(self, signum, _frame):
        if self.stop_signal is None:
            self.stop_signal = int(signum)
        self.stopping.set()

    def _latch(self, exc):
        # Retain the first observation. A later poll may see only our own STOP.
        self.stopping.set()
        with self.lock:
            if self.first_failure is not None:
                return
            reason = 'watch-error'
            if isinstance(exc, ValueError) and exc.args and exc.args[0] in (
                    'changed start', 'stop flag', 'stop marker', 'drive stop', 'closed private watch',
                    'below 12 GiB stop threshold', 'outside private wall limit',
                    'wrong paired worker start', 'incomplete paired startup'):
                reason = exc.args[0]
            self.first_failure = dict(reason=reason, errorType=type(exc).__name__,
                signal=self.stop_signal, monotonicNs=time.monotonic_ns(), wallNs=time.time_ns(),
                freeAtCheck=getattr(exc, 'free_bytes', None), ready=self.ready is not None,
                closing=self.closing.is_set(), qualification=False)

    def _save_failure(self):
        if self.first_failure is None:
            return
        try:
            private_directory(self.root)
            try:
                free = shutil.disk_usage(self.session).free
            except OSError:
                free = None
            runtime.exclusive(self.root/'watch-failure.json', encode(dict(self.first_failure, freeAtWrite=free)))
        except (ValueError, OSError):
            pass  # Never replace an original or mask a shutdown error.

    def _limits(self, end):
        self._profile()
        require(self.started == self.authority.started, 'changed start')
        require(not self.stopping.is_set(), 'stop flag')
        require(not any(os.path.lexists(path/'STOP') for path in self.paths), 'stop marker')
        require(not os.path.lexists(self.root/'runtime/STOP-DRIVE'), 'drive stop')
        space(self.session)
        now = time.monotonic()
        require(self.started <= now < self.started + end, 'outside private wall limit')
        return now

    def guard(self):
        with self.lock:
            try:
                require(not self.closing.is_set() and not self.done.is_set(), 'closed private watch')
                path = self.root/'paid-worker-runtime/started.json'
                # The writer opens with O_EXCL and then flushes. An empty inode
                # never grants more time, and a missing prior record is fatal.
                if self.ready is not None or (os.path.lexists(path) and path.lstat().st_size):
                    data = self.pins.read(path, 4096)
                    record = parse(data)
                    require(same(document(path), record), 'changed worker record')
                    pids = record['pids']
                    stamp = record['monotonicNs']
                    require(encode(record) == data and set(record) == {'pids','monotonicNs','qualification'}
                            and record['qualification'] is False and type(pids) is list
                            and len(pids) == len(set(pids)) == len(self._shape.order)
                            and all(type(pid) is int and pid > 1 for pid in pids)
                            and type(stamp) is int and self.started <= stamp/1e9 < self.started + 3000
                            and stamp <= time.monotonic_ns() and self.ready in (None, data),
                            'wrong paired worker start')
                    self.ready = data
                now = self._limits(7155)
                require(now < self.started + 3000 or self.ready is not None, 'incomplete paired startup')
                return True
            except BaseException as exc:
                self._latch(exc)
                raise

    def _monitor(self):
        try:
            while not self.done.wait(.5):
                with self.lock:
                    if self.closing.is_set():
                        self._limits(7200)
                    else:
                        self.guard()
        except BaseException as exc:
            self._latch(exc)
            for path in (self.session, self.root, self.root/'runtime'):
                try:
                    private_directory(path)
                    runtime.exclusive(path/'STOP', b'paired parent stopped')
                except (ValueError, OSError):
                    pass
            self._save_failure()

    @contextmanager
    def hold(self, observers):
        with observers as report:
            try:
                active = document(self.root/'runtime/active.json')
                pids = active['pids']
                self._active(active)
                require(active['end'] == self.started + 7200
                        and len(pids) == len(set(pids)) == len(set(report['peers'])) == 8
                        and active['peers'] == report['peers']
                        and all(type(pid) is int and pid > 1 for pid in pids) and self.guard(),
                        'unbound private fleet')
                yield report
                require(self.guard() and self.ready is not None, 'missing paired worker start')
            finally:
                with self.lock:
                    self.closing.set()
                self.authority.close()
        require(same(document(self.root/'runtime/stopped.json'), dict(exits=[0]*8, issues=[])),
                'unclean private fleet shutdown')
        for pid in pids:
            try:
                os.kill(pid, 0)
            except ProcessLookupError:
                continue
            raise ValueError('private node still running')
        self.pins.guard()
        self._limits(7200)
        self.shutdown = True

    def check_closed(self):
        require(self.shutdown and self.closing.is_set() and self.done.is_set() and not self.thread.is_alive(),
                'incomplete watch shutdown')
        self.pins.guard()
        self._limits(7200)

    @contextmanager
    def supervise(self):
        saved = {}
        try:
            require(threading.current_thread() is threading.main_thread(), 'expected original parent')
            for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
                saved[sig] = signal.signal(sig, self._on_signal)
            self.guard()
            self.thread.start()
            yield self
            require(self.shutdown and self.closing.is_set(), 'unconfirmed paired shutdown')
        finally:
            self.done.set()
            if self.thread.ident is not None:
                self.thread.join()
            self._save_failure()
            try:
                if not self.closing.is_set():
                    self.authority.close()
            finally:
                for sig, handler in saved.items():
                    signal.signal(sig, handler)
        self._limits(7200)


class Watch(_Watch):
    _shape = PAIR

    def _profile(self):
        require_profile()

    def _active(self, active):
        require(active.get('sourceTurns') is True and 'initialScope' not in active, 'wrong paired observers')
