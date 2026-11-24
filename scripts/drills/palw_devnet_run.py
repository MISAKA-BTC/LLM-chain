"""Own a foreground registration run and its Studio lifecycle."""
import fcntl
import json
import os
from pathlib import Path
import signal
import tempfile
import threading
import time

from protected_private_registration_run import run, studio_lifecycle, write_new
from palw_devnet_live import observe
from palw_devnet_assignment import ensure_assignment
from rfc12_acceptance_observe import sha256_file


def verify_inputs(home, cfg):
    info = json.loads((home / 'environment.json').read_text())
    for filename, digest in info['inputSha256'].items():
        if sha256_file(filename) != digest:
            raise ValueError(f'environment input changed: {filename}')
    for name, path in info['executables'].items():
        if sha256_file(path) != info['binarySha256'][name]:
            raise ValueError(f'executable changed: {name}')
    if cfg != json.loads((home / 'run.json').read_text()):
        raise ValueError('configuration changed during verification')


def latest(home):
    name = (home / 'current').read_text().strip()
    if Path(name).name != name or not name.startswith('run-'):
        raise ValueError('invalid run directory')
    return home / name


def control(home, command):
    with (home / 'owner.lock').open('r') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            out = latest(home)
            if command == 'award' and not (out / 'registered.json').exists():
                raise ValueError(f'registration has not completed: {out}')
            (out / (command + '.request')).touch(exist_ok=command == 'down')
            return out
        raise ValueError('devnet is stopped')


def wait_command(home, out, command):
    with (home / 'owner.lock').open('r') as lock:
        while True:
            try:
                fcntl.flock(lock, fcntl.LOCK_SH | fcntl.LOCK_NB)
                break
            except BlockingIOError:
                if latest(home) != out:
                    break
                time.sleep(.5)
    exit_file = out / 'exit.json'
    if not exit_file.is_file():
        raise ValueError(f'owner exited without a recorded outcome: {out}')
    result = json.loads(exit_file.read_bytes())
    print(json.dumps(dict(run=str(out), **result)))
    if command == 'down' and result['status'] == 'stopped':
        return 0
    return result['exitCode']


def serve(home, cfg):
    with (home / 'owner.lock').open('a+') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        verify_inputs(home, cfg)
        previous = latest(home) if (home / 'current').exists() else None
        resume = {}
        if previous:
            if (previous / 'studio/original.json').exists():
                raise ValueError(f'admitted claim requires claim-checkpoint continuation: {previous}')
            if (previous / 'registration-result.json').exists():
                resume['resume_studio'] = previous
            elif not (previous / 'registration').exists():
                resume['resume_warmup'] = previous
            else:
                raise ValueError(f'registration interrupted; inspect signed submission checkpoint: {previous}')
        # run() owns creation of the fresh output. The lock serializes names and publication.
        out = home / f'run-{time.time_ns()}'
        with tempfile.NamedTemporaryFile('w', dir=home, delete=False) as pointer:
            pointer.write(out.name)
        os.replace(pointer.name, home / 'current')
        stopped = threading.Event()

        def stop_requested():
            while not stopped.wait(.5):
                if (out / 'down.request').exists():
                    os.kill(os.getpid(), signal.SIGINT)
                    return

        def registered(registration, clients, step, logs, executor):
            if 'capitalAssignmentSigner' in cfg['studio']:
                ensure_assignment(cfg, out, clients, step)
            write_new(out / 'registered.json', dict(genesis=registration['expected']['genesisHash']))
            while not (out / 'award.request').exists():
                for c in clients:
                    c.call('getBlockDagInfo')
                stopped.wait(1)
            databases = out
            while (databases / 'warmup-resume.json').is_file():
                databases = Path(json.loads((databases / 'warmup-resume.json').read_bytes())['source'])
            observed = observe(cfg, databases)
            write_new(out / 'before-inference.json', observed)
            if observed['native']['issues']:
                raise ValueError('admission prerequisites: ' + ', '.join(observed['native']['issues']))
            return studio_lifecycle(cfg, out, registration, clients, step, logs, executor)

        watcher = threading.Thread(target=stop_requested, daemon=True)
        watcher.start()
        try:
            result = run(cfg, out, registered, **resume)
            status = result.get('status')
            if status not in ('receipt-settled', 'receipt-deadline-passed-unspent'):
                raise ValueError(f'unexpected terminal receipt outcome: {status}')
            code = 0 if status == 'receipt-settled' else 3
            write_new(out / 'exit.json', dict(status=status, exitCode=code))
            return code
        except KeyboardInterrupt:
            write_new(out / 'exit.json', dict(status='stopped', exitCode=130))
            print(json.dumps(dict(status='stopped', run=str(out))))
            return 130
        except Exception as error:
            if out.is_dir():
                write_new(out / 'exit.json', dict(status='local-failure', error=str(error), exitCode=1))
            raise
        finally:
            stopped.set()
            watcher.join()
