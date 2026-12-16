"""Read-only macOS session telemetry. Samples do not certify a peak or authorize launch.

Run outside the supervised process tree and redirect stdout outside the session.
Only PID, parent PID and executable are requested from ps. No command arguments.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

from palw_macos_node_samples import Darwin, Stopped, check_manifest, identity, verify_binary


def processes():
    out = subprocess.check_output(['/bin/ps', '-axww', '-o', 'pid=,ppid=,comm='], text=True)
    rows = {}
    for line in out.splitlines():
        fields = line.split(None, 2)
        if len(fields) == 3:
            pid, parent, executable = fields
            rows[int(pid)] = (int(parent), executable)
    return rows


def family(rows, root):
    if root <= 1 or root not in rows:
        raise Stopped('supervisor exited')
    selected = {root}
    while True:
        children = {pid for pid, (parent, _) in rows.items() if parent in selected}
        if children <= selected:
            return selected
        selected.update(children)


def stdout_is(pid, path):
    result = subprocess.run(['/usr/sbin/lsof', '-nP', '-a', '-p', str(pid), '-d', '1', '-Fn'],
                            capture_output=True, text=True, timeout=3)
    return result.returncode == 0 and result.stdout.splitlines() == [f'p{pid}', 'f1', 'n' + str(path)]


def generation(data):
    return data.proc_start_abstime, bytes(data.uuid)


def measure(kernel, rows, published):
    result = {}
    for pid in rows:
        try:
            result[pid] = kernel.read(dict(pid=pid, executable=rows[pid][1]), published.get(pid, time.time_ns()))
        except (Stopped, OSError):
            continue  # The union of both inventories records these as missing.
    return result


def summarize(first, last, start, end, main, observer, nodes, cli, node_path, previous, workers):
    members = set(first) | set(last)
    stable = {pid for pid in start.keys() & end.keys()
              if first[pid] == last[pid] and generation(start[pid]) == generation(end[pid])}
    for pid in main:
        if pid not in stable or previous.get(pid, generation(end[pid])) != generation(end[pid]):
            raise Stopped('controller identity changed')
    for pid in nodes & stable:
        if pid in previous and previous[pid] != generation(end[pid]):
            raise Stopped('node generation changed')
    identities = []
    groups = {name: dict(count=0, rssBytes=0, footprintBytes=0)
              for name in ('node', 'miner', 'cli', 'roleObserver', 'supervision')}
    for pid in sorted(stable):
        exe = first[pid][1]
        if pid in nodes:
            if exe != node_path:
                raise Stopped('node executable changed')
            group = 'node'
        elif exe == node_path:
            raise Stopped('unregistered node')
        elif exe == cli:
            group = 'miner' if pid in workers else 'cli'
        elif pid == observer:
            group = 'roleObserver'
        else:
            group = 'supervision'
        data = end[pid]
        identities.append(dict(pid=pid, group=group, startMachTicks=data.proc_start_abstime,
                               uuid=bytes(data.uuid).hex()))
        target = groups[group]
        target['count'] += 1
        target['rssBytes'] += data.resident_size
        target['footprintBytes'] += data.phys_footprint
    missing = (members | nodes) - stable
    control = [groups[k] for k in ('cli', 'roleObserver', 'supervision')]
    rss = sum(t['rssBytes'] for t in control)
    footprint = sum(t['footprintBytes'] for t in control)
    observed = not missing and observer in stable
    return dict(groups=groups, missingPids=sorted(missing), observerIdentified=observer in stable,
                processes=identities, controlRssBytes=rss, controlFootprintBytes=footprint,
                controlRssAboveGiB=rss > (1 << 30) if observed else None,
                controlFootprintAboveGiB=footprint > (1 << 30) if observed else None,
                instantaneousOnly=True, shortLivedProcessesMayBeMissed=True)


class Session:
    def __init__(self, control, root, commit):
        self.control, self.root = control, root
        self.pins = {}
        self.previous = {}
        self.observer = None
        launch = self.read(control / 'launch.json')
        self.owner = launch['pid']
        self.published = launch['startUnixNs']
        packet = self.read(control / 'launch-evidence.json', launch['evidence'])
        marker = self.read(root / 'one-shot-start.json')
        lock = packet['candidateLock']
        path = Path(lock['path'])
        self.runtime = Path(marker['evidence'])
        if not (type(self.owner) is int and self.owner > 1 and self.owner == marker['ownerPid']
                and type(self.published) is int and 0 < self.published <= time.time_ns()
                and marker['genesis'] == packet['genesis'] == launch['genesis']
                and marker['sourceCommit'] == packet['sourceCommit'] == commit
                and launch['settlementPolicy'] == 'two-job-v1' and packet['publicActivity'] is False
                and self.runtime.parent == path.parent == root
                and self.runtime.resolve(strict=True) == self.runtime):
            raise ValueError('wrong launch identity')
        cfg = self.read(path, lock['sha256'])
        if cfg['genesis'] != marker['genesis'] or cfg['sourceCommit'] != commit:
            raise ValueError('wrong candidate')
        self.commit, self.genesis = commit, marker['genesis']
        self.node_phase = None
        self.node, self.cli = cfg['nodeBinary'], cfg['cliBinary']
        for item in (self.node, self.cli):
            path = Path(item['path'])
            if path.resolve(strict=True) != path:
                raise ValueError('unexpected executable path')
            self.pins[path] = verify_binary(path, item['sha256'])
        if self.node['path'] == self.cli['path']:
            raise ValueError('ambiguous binary')
        self.kernel = Darwin()

    def read(self, path, sha=None):
        stamp = identity(path)
        raw = path.read_bytes()
        if (path.resolve(strict=True) != path or identity(path) != stamp or
                (sha is not None and hashlib.sha256(raw).hexdigest() != sha)):
            raise ValueError('session input changed')
        if self.pins.setdefault(path, stamp) != stamp:
            raise Stopped('session file replaced')
        return json.loads(raw)

    def guard(self):
        if any(os.path.lexists(path) for path in (self.root / 'STOP', self.control / 'exit.json')):
            raise Stopped('session stopped')
        if any(identity(path) != stamp for path, stamp in self.pins.items()):
            raise Stopped('session file changed')

    def workers(self):
        root = self.runtime / 'ordinary-workers'
        path = root / 'manifest.json'
        if not path.exists():
            return {}
        data = self.read(path)
        binary = data['workerBinary']
        if (data['genesis'] != self.genesis or data['sourceCommit'] != self.commit
                or any(binary[k] != self.cli[k] for k in ('path', 'sha256'))):
            raise ValueError('worker identity differs')
        miners = {}
        for index, item in enumerate(data['workers']):
            start = root / f'worker-{index}-started.json'
            if item['command'] != 'mine-paid-series' or not start.exists():
                continue
            row = self.read(start)
            pid = row['pid']
            if (type(pid) is not int or pid <= 1 or pid in miners or row['index'] != index
                    or row['executable'] != binary['path'] or row['binarySha256'] != binary['sha256']
                    or row['sourceCommit'] != self.commit):
                raise ValueError('miner identity differs')
            miners[pid] = self.pins[start][-1]
        return miners

    def transitioning(self, phase):
        return phase == 'initial' and (self.runtime / 'active-topology.json').exists()

    def sample(self):
        self.guard()
        phase = 'active' if (self.runtime / 'active-processes.json').exists() else 'initial'
        manifest = self.runtime / (phase + '-processes.json')
        if self.transitioning(phase):
            return dict(phase=phase, missing='fleet transition')
        if not manifest.exists():
            return dict(phase=phase, missing='awaiting process list')
        entries = self.read(manifest)
        check_manifest(entries, self.node['sha256'])
        if any(row['executable'] != self.node['path'] for row in entries):
            raise ValueError('wrong fleet binary')
        nodes = {row['pid'] for row in entries}
        rows = processes()
        if self.owner not in rows:
            raise Stopped('controller exited')
        parent, executable = rows[self.owner]
        main = (parent, self.owner)
        if parent == self.owner or parent not in rows or rows[parent][1] != executable:
            raise Stopped('wrong supervisor')
        if os.getpid() in family(rows, parent):
            raise Stopped('run observer outside the session process tree')
        if not self.previous and not stdout_is(self.owner, self.root / 'review/one-shot-output.log'):
            raise Stopped('controller stdout differs')
        if self.observer is None or self.observer not in rows:
            matches = [pid for pid, info in rows.items() if pid != self.owner and info == (parent, executable)
                       and stdout_is(pid, self.root / 'review/role-observer.log')]
            self.observer = matches[0] if len(matches) == 1 else None
        published = {pid: self.pins[manifest][-1] for pid in nodes}
        workers = self.workers()
        if workers.keys() & nodes or (nodes | workers.keys()) & set(main):
            raise ValueError('conflicting process identities')
        published.update(workers)
        published.update(dict.fromkeys(main, self.published))
        before = {pid: rows[pid] for pid in family(rows, parent)}
        start = measure(self.kernel, before, published)
        rows = processes()
        after = {pid: rows[pid] for pid in family(rows, parent)}
        end = measure(self.kernel, after, published)
        if self.observer is not None and (after.get(self.observer) != (parent, executable)
                or self.observer not in end or self.previous.get(self.observer) not in (None, generation(end[self.observer]))):
            self.observer = None
        self.guard()
        if self.transitioning(phase):
            return dict(phase=phase, missing='fleet transition')
        if phase != self.node_phase:
            self.previous = {pid: gen for pid, gen in self.previous.items() if pid in main or pid == self.observer}
            self.node_phase = phase
        report = summarize(before, after, start, end, main, self.observer, nodes,
                           self.cli['path'], self.node['path'], self.previous, workers)
        self.previous.update({pid: generation(end[pid]) for pid in (*main, *nodes, self.observer)
                              if pid in end and pid in start and generation(end[pid]) == generation(start[pid])})
        self.guard()
        digest = hashlib.sha256(manifest.read_bytes()).hexdigest()
        self.guard()
        return dict(report, phase=phase, genesis=self.genesis, sourceCommit=self.commit, manifestSha256=digest)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('control', type=Path)
    parser.add_argument('session', type=Path)
    parser.add_argument('commit')
    parser.add_argument('--count', type=int, default=1)
    args = parser.parse_args()
    if not 1 <= args.count <= 12000:
        parser.error('count outside 1..12000')
    monitor = Session(args.control.resolve(strict=True), args.session.resolve(strict=True), args.commit)
    for i in range(args.count):
        if i:
            time.sleep(1)
        try:
            row = monitor.sample()
        except Stopped as exc:
            print(json.dumps(dict(stopped=str(exc), unixNs=time.time_ns())), flush=True)
            return 1
        print(json.dumps(dict(row, unixNs=time.time_ns())), flush=True)
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
