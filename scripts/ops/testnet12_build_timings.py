"""Record Cargo artifact arrival times inside the existing supervised build.

  python3 scripts/ops/testnet12_build_timings.py --case same-source \
    --commit "$HEAD" --output "$LOG/run.json" -- cargo build --locked \
    --release -p kaspad --bin kaspad --timings

For saved Cargo JSON lines omit the command and supply --elapsed-seconds
and --exit-code. Replay cannot recover arrival times. Case and commit are
caller labels. Compare runs with the same target dir, flags and toolchain.
Arrival gaps can include concurrent work, buffering and scheduling. They
are neither individual compilation times nor ThinLTO or linker timings.
"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import time
import threading


def collect(lines, start=None):
    artifacts = []
    finished = None
    invalid = 0
    previous = start
    for line in lines:
        try:
            event = json.loads(line)
        except (ValueError, UnicodeError):
            event = None
        if not isinstance(event, dict) or not isinstance(event.get('reason'), str):
            invalid += 1
            sys.stderr.buffer.write(line)
            continue
        if event['reason'] == 'build-finished':
            finished = event.get('success')
        elif event['reason'] == 'compiler-artifact':
            target = event.get('target')
            if not (isinstance(target, dict) and isinstance(target.get('name'), str)
                    and isinstance(target.get('kind'), list) and isinstance(event.get('package_id'), str)
                    and isinstance(event.get('fresh'), bool)):
                invalid += 1
                continue
            row = dict(package_id=event['package_id'], name=target['name'], kind=target['kind'],
                       fresh=event['fresh'], executable=event.get('executable'))
            if start is not None:
                now = time.monotonic()
                row.update(received_seconds=now - start, gap_seconds=now - previous)
                previous = now
            artifacts.append(row)
    fresh = sum(row['fresh'] for row in artifacts)
    return dict(artifacts=artifacts, fresh_count=fresh, rebuilt_count=len(artifacts) - fresh,
                cargo_success=finished, invalid_lines=invalid)


def run(command, env=None):
    # Remain in the supervisor's process group. Wait for Cargo to exit before
    # the outer guard resumes the node, including on group cancellation.
    cancelled = []
    proc = None

    def forward(number, frame):
        cancelled.append(number)
        if proc is not None and proc.returncode is None:
            try:
                os.kill(proc.pid, number)
            except ProcessLookupError:
                pass

    for sig in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
        signal.signal(sig, forward)
    start = time.monotonic()
    with subprocess.Popen(command, stdout=subprocess.PIPE, env=env) as proc:
        if cancelled:
            proc.send_signal(cancelled[0])
        report = collect(proc.stdout, start)
        status = proc.wait()
    code = 128 - status if status < 0 else status
    if cancelled:
        code = 128 + cancelled[0]
    return dict(report, command=command, elapsed_seconds=time.monotonic() - start,
                returncode=status, exit_code=code)


NODE_MODE = 'MISAKA_T12_NODE_ONLY'
EXPECTED = 'RUSTY_KASPA_EXPECTED_COMMIT'


def node_artifact(report, commit, expected):
    bins = [a for a in report['artifacts'] if 'bin' in a['kind']]
    if (report['cargo_success'] is not True or report['invalid_lines'] or len(bins) != 1
            or bins[0]['name'] != 'kaspad' or not bins[0]['executable']
            or Path(bins[0]['executable']).resolve(strict=True) != expected.resolve(strict=True)):
        raise ValueError('expected only the pinned kaspad executable')
    version = subprocess.check_output([expected, '--version'], text=True, timeout=30).strip()
    if not version.startswith('kaspad ') or version.split()[-1] != commit:
        raise ValueError('node version does not match release commit')
    with expected.open('rb') as binary:
        hasher = hashlib.sha256()
        for chunk in iter(lambda: binary.read(1024 * 1024), b''):
            hasher.update(chunk)
        digest = hasher.hexdigest()
    return dict(version=version, sha256=digest)


def node_processes(proc, pids):
    """Identify kaspad rustc and its linker descendants in a dedicated build cgroup."""
    parents = {}
    rustc = set()
    linkers = set()
    for pid in pids:
        path = proc / str(pid)
        try:
            status = (path/'status').read_bytes().splitlines()
            parent = next(int(s.split()[1]) for s in status if s.startswith(b'PPid:'))
            name = (path/'comm').read_bytes().strip()
            parents[pid] = parent
            if name == b'rustc':
                args = (path/'cmdline').read_bytes().split(b'\0')
                pairs = set(zip(args, args[1:]))
                if (b'--crate-name', b'kaspad') in pairs and (b'--crate-type', b'bin') in pairs:
                    rustc.add(pid)
            elif name in {b'ld', b'ld.lld', b'ld.bfd', b'rust-lld', b'mold', b'ld.gold', b'lld'}:
                linkers.add(pid)
        except (OSError, ValueError, IndexError, StopIteration):
            continue  # Process exited while sampling.
    for pid in linkers:
        seen = set()
        while pid in parents and pid not in seen:
            if pid in rustc:
                return True, True
            seen.add(pid)
            pid = parents[pid]
    return bool(rustc), False


def sample_node(stop, samples):
    # The supervised Linux build has a dedicated cgroup v2. No linker
    # wrappers, extra RUSTFLAGS, /proc-wide scan or stored command lines.
    try:
        group = next(line[3:] for line in Path('/proc/self/cgroup').read_text().splitlines() if line.startswith('0::/'))
        if group == '/' or '..' in Path(group).parts:
            return
        source = Path('/sys/fs/cgroup') / group.lstrip('/') / 'cgroup.procs'
        while not stop.wait(1):
            rustc, linker = node_processes(Path('/proc'), map(int, source.read_text().split()))
            samples['observations'] += 1
            samples['node_rustc'] += int(rustc)
            samples['node_linker'] += int(linker)
    except (OSError, ValueError, StopIteration):
        return


def node_build(args):
    # Run inside the existing stop/restore and resource monitor. Do not
    # export the revision switch to the shell, preflight or other targets.
    root = Path.cwd().resolve()
    target = Path(os.environ['CARGO_TARGET_DIR']).resolve()
    if (args.output.resolve().is_relative_to(root) or target.is_relative_to(root)
            or NODE_MODE in os.environ or 'RUSTY_KASPA_NO_COMMIT_HASH' in os.environ
            or os.environ.get(EXPECTED, args.commit) != args.commit):
        raise ValueError('require external output and target, clean build mode and matching pin')
    probe = [sys.executable, '-B', 'utils/tests/build_commit.py', '--source', str(root),
             '--expected-commit', args.commit, '--build-script', str(args.node_probe.resolve(strict=True))]
    command = ['cargo', 'build', '--message-format=json-render-diagnostics', '--offline', '--locked',
               '--release', '--timings', '-p', 'kaspad', '--bin', 'kaspad', '--features', 'kaspad/evm']
    subprocess.run(probe, check=True)
    env = {**os.environ, EXPECTED: args.commit, NODE_MODE: '1'}
    context = dict(source=str(root), host_sha256=hashlib.sha256(os.fsencode(os.uname().nodename)).hexdigest(),
                   consensus_tree=subprocess.check_output(['git', 'rev-parse', 'HEAD:consensus'], text=True).strip(),
                   tree=subprocess.check_output(['git', 'rev-parse', 'HEAD^{tree}'], text=True).strip(),
                   probe_sha256=hashlib.sha256(args.node_probe.read_bytes()).hexdigest(),
                   cargo_lock=hashlib.sha256(Path('Cargo.lock').read_bytes()).hexdigest(),
                   rustc=subprocess.check_output(['rustc', '-Vv'], text=True).strip(),
                   cargo=subprocess.check_output(['cargo', '-V'], text=True).strip(),
                   jobs=env.get('CARGO_BUILD_JOBS'), target=str(target),
                   flags_sha256=hashlib.sha256(json.dumps({k: v for k, v in env.items()
                       if k.startswith(('CARGO_PROFILE_', 'CARGO_TARGET_', 'RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS',
                                        'RUSTC_', 'CARGO_INCREMENTAL', 'CARGO_BUILD_TARGET'))}, sort_keys=True).encode()).hexdigest())
    with args.output.open('x') as output:
        samples = dict(observations=0, node_rustc=0, node_linker=0, interval_seconds=1)
        stop = threading.Event()
        sampler = threading.Thread(target=sample_node, args=(stop, samples), daemon=True)
        sampler.start()
        try:
            report = run(command, env=env)
        finally:
            stop.set()
            sampler.join()
        report['process_samples'] = samples
        report.update(case=args.case, commit=args.commit, context=context)
        try:
            if report['exit_code'] == 0:
                subprocess.run(probe, check=True)
                report['verified_node'] = node_artifact(report, args.commit, target/'release/kaspad')
        finally:
            json.dump(report, output, indent=2)
            output.write('\n')
    return report['exit_code']


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--case', required=True, choices=('baseline', 'same-source', 'commit-only', 'consensus-change'))
    parser.add_argument('--commit', required=True)
    parser.add_argument('--output', required=True, type=Path)
    parser.add_argument('--node-probe', type=Path, help='verified utils build script for a supervised node-only release')
    parser.add_argument('--elapsed-seconds', type=float)
    parser.add_argument('--exit-code', type=int)
    parser.add_argument('command', nargs=argparse.REMAINDER)
    args = parser.parse_args()
    if not re.fullmatch('[0-9a-f]{40}', args.commit):
        parser.error('expected full Git commit')
    if args.node_probe:
        if args.command or args.exit_code is not None or args.elapsed_seconds is not None:
            parser.error('node-only builds have a fixed Cargo command')
        return node_build(args)
    command = args.command
    if command[:1] == ['--']:
        command = command[1:]
    if command:
        if (len(command) < 2 or Path(command[0]).name != 'cargo' or command[1] != 'build'
                or any(arg.startswith('--message-format') for arg in command)
                or args.elapsed_seconds is not None or args.exit_code is not None):
            parser.error('supply cargo build arguments without --message-format or replay metadata')
        command.insert(2, '--message-format=json-render-diagnostics')
    elif (args.elapsed_seconds is None or not math.isfinite(args.elapsed_seconds) or args.elapsed_seconds < 0
          or args.exit_code is None or not 0 <= args.exit_code <= 255):
        parser.error('stdin requires --elapsed-seconds and --exit-code')

    with args.output.open('x') as output:
        if command:
            report = run(command)
        else:
            report = dict(collect(sys.stdin.buffer), command=None, elapsed_seconds=args.elapsed_seconds,
                          exit_code=args.exit_code)
        report.update(case=args.case, commit=args.commit)
        json.dump(report, output, indent=2)
        output.write('\n')
    return report['exit_code']


if __name__ == '__main__':
    raise SystemExit(main())
