"""Own a foreground registration run and its Studio lifecycle."""
import fcntl
import json
import os
from pathlib import Path
import signal
import shutil
import tempfile
import threading
import time

from protected_private_registration_run import (
    receipt_checkpoint, resume_admitted_studio, resume_receipt_settlement,
    run, warmup_checkpoint, write_new,
)
from palw_devnet_volume import live_free_floor, live_growth_budget
from palw_devnet_live import observe
from palw_devnet_assignment import ensure_assignment
from palw_devnet_studio import can_resume_committed, resume_committed, run_queue
from palw_devnet_quote import await_quote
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


def control(home, command, prompt=None):
    with (home / 'owner.lock').open('r') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            if not (home / 'current').exists():
                raise ValueError('devnet startup has not published its run')
            out = latest(home)
            if (out / 'exit.json').exists():
                raise ValueError('the published run has finished')
            request = out / (command + '.request')
            if command == 'award':
                payload = json.dumps({'prompt': prompt}) if prompt is not None else ''
                # Publish complete input once, including when two clients queue at once.
                with tempfile.NamedTemporaryFile('w', dir=out) as staged:
                    staged.write(payload)
                    staged.flush()
                    try:
                        os.link(staged.name, request)
                    except FileExistsError:
                        if request.read_text() != payload:
                            raise ValueError('a different Studio inference is already queued')
            else:
                request.touch(exist_ok=True)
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


def resume_options(previous, cfg, *, after_ticket_loss=False):
    if after_ticket_loss and previous is None:
        raise ValueError('next inference requires an existing terminal losing claim')
    if previous is None:
        return {}
    marker = previous / 'warmup-resume.json'
    if (not after_ticket_loss and marker.is_file() and not (previous / 'studio').exists()
            and not (previous / 'studio-queue').exists() and not (previous / 'registration').exists()):
        handoff = json.loads(marker.read_bytes())
        source = Path(handoff['source']).resolve(strict=True)
        if source.parent != previous.resolve().parent or source == previous.resolve():
            raise ValueError('startup resume source is outside this devnet lineage')
        if (source / 'studio/original.json').is_file():
            # Registration can already have been re-read when startup fails. The
            # material and original still belong to the admitted source.
            current_clock = json.loads((previous / 'clock/clock.json').read_bytes())
            prior_clock = json.loads((source / 'clock/clock.json').read_bytes())
            if any(previous.glob('clock-*.json')) or current_clock != prior_clock or handoff['timestampMs'] != prior_clock['timestampMs']:
                raise ValueError('startup moved the saved clock before recovering the admitted claim')
            previous = source
    bootstrap = json.loads(Path(cfg['registration']['bootstrap']).read_bytes())
    if after_ticket_loss:
        stage = 'claim'
    elif (previous / 'studio/receipt-checkpoint.json').is_file():
        receipt_checkpoint(previous)
        stage = 'settlement'
    elif (previous / 'studio/original.json').is_file():
        stage = 'claim'
    elif can_resume_committed(previous / 'studio-queue'):
        stage = 'queued'
    elif (previous / 'studio-queue/request.json').exists():
        raise ValueError(f'Studio queue request already issued; inspect signed submission and resume the same job: {previous}')
    elif (previous / 'registration-result.json').is_file():
        stage = 'studio'
    elif (previous / 'registration/active-open.json').exists() or any((previous / 'registration').glob('*-tkr-send-open.stdout')):
        stage = 'active_tokenizer'
    elif not (previous / 'registration').exists():
        stage = 'warmup'
    else:
        raise ValueError(f'registration interrupted; inspect signed submission checkpoint: {previous}')
    # Validate before publishing a successor. A rejected checkpoint stays current.
    warmup_checkpoint(cfg, previous, bootstrap, studio=stage == 'studio', admitted=stage in ('claim','settlement'),
                      settlement=stage == 'settlement', tokenizer=stage == 'active_tokenizer', after_ticket_loss=after_ticket_loss, queued=stage == 'queued')
    return {'resume_' + stage: previous}


def settlement_stop_reason(home, deadline, minimum_free, growth_floor=None, observe=None):
    if time.monotonic() >= deadline:
        return 'settlement time budget reached'
    try:
        free = shutil.disk_usage(home).free
    except OSError as error:
        return f'cannot measure devnet volume: {error}'
    if observe is not None:
        observe(free)
    if growth_floor is not None and free <= growth_floor:
        return f'devnet volume growth budget reached: {free} bytes free, stop threshold {growth_floor}'
    if free < minimum_free:
        return f'devnet volume has {free} bytes free, requires {minimum_free}'
    return None


def serve(home, cfg, resume_node=None, resume_gateway=None, *, after_ticket_loss=False, settlement_budget=None, max_volume_growth=None, minimum_free=0):
    growth_floor = None
    deadline = float('inf')
    if max_volume_growth is not None and max_volume_growth <= 0:
        raise ValueError('volume growth budget must be positive')
    if settlement_budget:
        seconds, settlement_free = settlement_budget
        minimum_free = max(minimum_free, settlement_free)
        if min(seconds, settlement_free) <= 0 or after_ticket_loss:
            raise ValueError('settlement budget requires positive limits and an existing award')
        deadline = time.monotonic() + seconds
    minimum_free = live_free_floor(cfg, minimum_free)
    max_volume_growth = live_growth_budget(cfg, max_volume_growth)
    with (home / 'owner.lock').open('a+') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        verify_inputs(home, cfg)
        previous = latest(home) if (home / 'current').exists() else None
        if previous is not None and (previous / 'exit.json').is_file():
            outcome = json.loads((previous / 'exit.json').read_bytes())
            if outcome.get('status') == 'receipt-settled':
                raise ValueError(f'saved run already settled its receipt: {previous}')
        resume = resume_options(previous, cfg, after_ticket_loss=after_ticket_loss)
        if settlement_budget and 'resume_settlement' not in resume:
            raise ValueError('bounded settlement requires a validated award payout checkpoint')
        gateway_build = None
        if resume_gateway is not None:
            if 'resume_studio' not in resume and not after_ticket_loss:
                raise ValueError('--resume-gateway requires a registered checkpoint before inference')
            binary = resume_gateway.resolve(strict=True)
            gateway_build = dict(path=str(binary), sha256=sha256_file(binary))
        node_build = None
        if resume_node is not None:
            if not resume:
                raise ValueError('--resume-node requires an existing validated checkpoint')
            binary = resume_node.resolve(strict=True)
            node_build = dict(path=str(binary), sha256=sha256_file(binary))
        elif previous and (previous / 'node-build.json').exists():
            node_build = json.loads((previous / 'node-build.json').read_bytes())
            if sha256_file(node_build['path']) != node_build['sha256']:
                raise ValueError('resumed native executable changed')
        node = node_build['path'] if node_build else cfg['node']
        out = home / f'run-{time.time_ns()}'
        # Publish only once the new run owns its recovery metadata and clock.
        def publish_run():
            with tempfile.NamedTemporaryFile('w', dir=home, delete=False) as pointer:
                pointer.write(out.name)
            os.replace(pointer.name, home / 'current')

        stopped = threading.Event()

        stop_reason = None
        initial_free = None
        lowest_free = None

        def observe_free(free):
            nonlocal lowest_free
            lowest_free = free if lowest_free is None else min(lowest_free, free)

        def volume_result():
            if initial_free is None:
                return {}
            return {'volume': dict(startFreeBytes=initial_free, lowestObservedFreeBytes=lowest_free,
                                   peakObservedGrowthBytes=initial_free - lowest_free, growthBudgetBytes=max_volume_growth)}

        def stop_requested():
            nonlocal stop_reason
            while not stopped.wait(.5):
                if minimum_free or max_volume_growth:
                    stop_reason = settlement_stop_reason(home, deadline, minimum_free, growth_floor, observe_free)
                if stop_reason or (out / 'down.request').exists():
                    os.kill(os.getpid(), signal.SIGINT)
                    return

        def registered(registration, clients, step, logs, executor):
            if 'resume_queued' in resume:
                write_new(out / 'registered.json', dict(genesis=registration['expected']['genesisHash'], resumed=True))
                return resume_committed(cfg, out, previous, registration, clients, step, logs, executor)
            if after_ticket_loss:
                from protected_claim_observation import block_read
                loss = json.loads((previous / 'studio/ticket-loss.json').read_bytes())
                for rpc in clients:
                    if not block_read(rpc, loss['peers'][0]['sink'])['verboseData']['isChainBlock']:
                        raise ValueError('terminal losing draw left the selected chain')
            elif 'resume_settlement' in resume or 'resume_claim' in resume:
                write_new(out / 'registered.json', dict(genesis=registration['expected']['genesisHash'], resumed=True))
                if 'resume_settlement' in resume:
                    return resume_receipt_settlement(cfg, out, resume['resume_settlement'], registration, clients, step, executor)
                return resume_admitted_studio(cfg, out, resume['resume_claim'], registration, clients, step, logs, executor)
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
            await_quote(cfg, out, registration['chain'], clients, executor, step)
            payload = (out / 'award.request').read_text()
            prompt = json.loads(payload)['prompt'] if payload else cfg['studio']['prompt']
            if after_ticket_loss and prompt == json.loads((previous / 'studio/studio-run.json').read_bytes())['prompt']:
                raise ValueError('next Studio inference requires a new prompt')
            return run_queue(cfg, out, registration, clients, step, logs, executor, prompt, gateway_build=gateway_build)

        if max_volume_growth is not None:
            initial_free = shutil.disk_usage(home).free
            observe_free(initial_free)
            growth_floor = initial_free - max_volume_growth
            if growth_floor < minimum_free:
                raise ValueError(f'devnet volume has {initial_free} bytes free, needs {max_volume_growth} above reserve {minimum_free}')
        if minimum_free or max_volume_growth:
            reason = settlement_stop_reason(home, deadline, minimum_free, growth_floor, observe_free)
            if reason:
                raise ValueError(reason)
        watcher = threading.Thread(target=stop_requested, daemon=True)
        watcher.start()
        try:
            # The private clock binds each heartbeat template to the current parent.
            # Tokenizer controls also bind the signed transaction to its reserved DAA.
            result = run(cfg, out, registered, isolated_node=node, node_build=node_build, after_ticket_loss=after_ticket_loss, publish_run=publish_run, **resume)
            status = result.get('status')
            if status not in ('receipt-settled', 'ticket-lost', 'receipt-deadline-passed-unspent'):
                raise ValueError(f'unexpected terminal receipt outcome: {status}')
            code = 0 if status == 'receipt-settled' else 3
            write_new(out / 'exit.json', dict(status=status, exitCode=code, **volume_result()))
            return code
        except KeyboardInterrupt:
            if out.is_dir():
                write_new(out / 'exit.json', dict(status='stopped', exitCode=130, **volume_result(), **({'reason': stop_reason} if stop_reason else {})))
            print(json.dumps(dict(status='stopped', run=str(out))))
            return 130
        except Exception as error:
            if out.is_dir():
                write_new(out / 'exit.json', dict(status='local-failure', error=str(error), exitCode=1, **volume_result()))
            raise
        finally:
            stopped.set()
            watcher.join()
