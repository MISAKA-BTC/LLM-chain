"""Advance a local 316 DAA trial started with trial_local run --heartbeat.

Use PYTHONPATH=scripts/ops:scripts/drills. Only a single-parent, coinbase-only
permit is issued. Native PoW, branch selection and all deadlines stay in force.
The accelerated private clock is unsuitable for public timing measurements.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing, contextmanager
import fcntl
import os
from pathlib import Path
import re
import signal
import stat
import tempfile
import time

from protected_historical_clock import HEARTBEAT_INTERVAL_MS
from testnet12_mad2_payments import canonical, private_directory, sync_directory
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_continuous_setup import decode, read


START = re.compile(rb'\[test-clock\] isolated simulated wall clock starts at (\d+); monotonic timers remain real')
ACK = re.compile(rb'\[private-historical-clock\] requested_ms=(\d+) observed_ms=(\d+)')


def document(path):
    return decode(read(path, private=True))


@contextmanager
def staged(path, data):
    fd, name = tempfile.mkstemp(dir=path.parent, prefix='.'+path.name+'-')
    try:
        with os.fdopen(fd, 'wb') as stream:
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        yield Path(name)
    finally:
        Path(name).unlink(missing_ok=True)


@contextmanager
def permit(path, point):
    # Link a complete wire record exclusively. Never replace another request,
    # downgrade to a general sink permit or modify the native child journal.
    raw = canonical(dict(coinbaseOnlySink=point['sink'], daa=point['virtual']))
    with staged(path, raw) as temporary:
        identity = temporary.stat()
        os.link(temporary, path)
        try:
            temporary.unlink()
            sync_directory(path.parent)
            yield
        finally:
            require(os.path.samestat(identity, path.lstat()), 'heartbeat permit replaced')
            path.unlink()
            sync_directory(path.parent)


class ClockLog:
    """Follow one launcher log, including earlier acknowledgements on resume."""

    def __init__(self, stack, path):
        self.stream = stack.enter_context(os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), 'rb'))
        meta = os.fstat(self.stream.fileno())
        require(stat.S_ISREG(meta.st_mode) and meta.st_nlink == 1 and meta.st_uid == os.geteuid(), 'unsafe node log')
        self.current = None
        self.tail = b''

    def confirmed(self, origin, target):
        while chunk := self.stream.read(65536):
            lines = (self.tail + chunk).split(b'\n')
            self.tail = lines.pop()
            require(len(self.tail) <= 65536, 'oversize clock log line')
            for line in lines:
                line = line.rstrip(b'\r')
                if start := START.fullmatch(line):
                    require(self.current is None and int(start[1]) == origin, 'wrong clock startup or restart')
                    self.current = origin
                elif ack := ACK.fullmatch(line):
                    requested = int(ack[1])
                    require(self.current is not None and self.current < requested <= self.current + HEARTBEAT_INTERVAL_MS
                            and requested <= target and int(ack[2]) >= requested, 'invalid clock acknowledgement')
                    self.current = requested
                elif b'[private-historical-clock]' in line:
                    raise ValueError('refused or malformed clock update')
        return self.current == target


def binding(local, root, cfg, after):
    connected = document(root/'connected.json')
    origin, ids = connected['originMs'], connected['peers']
    require(after['network'] == 'devnet-1' and after['build']['privateIntegrationClock'] is True
            and after['genesis'] == connected['genesis'] and connected['ports'] == cfg['ports']
            and type(connected['heartbeatNode']) is int and connected['heartbeatNode'] == 0
            and uint(origin) and 0 < origin <= time.time_ns()//1_000_000
            and len(ids) == len(set(ids)) == len(connected['pids']) == 4
            and all(isinstance(key, str) and key for key in ids), 'expected a live, isolated heartbeat session')
    for i, pid in enumerate(connected['pids']):
        argv, _ = local.launch_settings(root, cfg, i, origin)
        require(document(root/'run'/f'node-{i+1}.json') == dict(pid=pid, argv=argv), 'launcher record changed')
    return connected


def sample(peer, after, ids, i):
    def pin():
        status = peer.call('getPalwNodeStatus', {})
        info = peer.call('getInfo', {})
        dag = peer.call('getBlockDagInfo', {})
        # The sink and the virtual counters are fetched separately inside the RPC.
        # A split read at adoption must settle before the next clock command.
        if dag['virtualParentHashes'] != [dag['sink']]:
            dag = peer.call('getBlockDagInfo', {})
        require(dag['network'] == 'devnet-1' and status['genesisHash'] == after['genesis']
                and all(status[k] == after[k] for k in ('consensusParamsId', 'consensusScheduleId'))
                and status['importSessionAvailable'] is True and status['pruningImportStable'] is True
                and status['importSessionPhase'] in ('legacy-stable', 'idle') and uint(status['importSessionEpoch'])
                and info['p2pId'] == ids[i] and info['isUtxoIndexed'] is True and type(info['isSynced']) is bool
                and digest64(dag['sink']) and dag['virtualParentHashes'] == [dag['sink']]
                and uint(dag['virtualDaaScore']), 'unexpected devnet profile, import, peer or virtual parents')
        return status['importSessionEpoch'], info['isSynced'], dag['sink'], dag['virtualDaaScore']

    links = [p['id'] for p in peer.call('getConnectedPeerInfo', {})['peerInfo']]
    expected = set(ids[1:] if i == 0 else ids[:1])
    require(set(links) <= expected and len(set(links)) == len(links), 'unexpected network peer')
    before = pin()
    epoch, synced, sink, virtual = before
    block = peer.call('getBlock', dict(hash=sink, includeTransactions=False))['block']
    h, v = block['header'], block['verboseData']
    require(h['hash'] == v['hash'] == sink and type(v['isChainBlock']) is bool
            and all(uint(h[k]) for k in ('daaScore', 'blueScore', 'timestamp'))
            and h['daaScore'] <= virtual, 'invalid selected header')
    point = dict(sink=sink, virtual=virtual, daa=h['daaScore'], blue=h['blueScore'], timestamp=h['timestamp'])
    if sink != after['genesis']:
        parent = v['selectedParentHash']
        page = peer.call('getPalwStateCarriage', dict(blockHash=sink, offset=0, limitBytes=1024))
        require(digest64(parent) and page['available'] is True and page['totalBytes'] > 0 and page['offset'] == 0
                and page['header']['hash'] == sink and page['parentHeader']['hash'] == parent
                and digest64(page['stateRoot']), 'selected parent state unavailable or inconsistent')
        point.update(parent=parent, parentRoot=page['stateRoot'], algo=h['powAlgoId'], parents=h['parentsByLevel'][0],
                     transactions=len(v['transactionIds']))
    again = pin()
    require(again[0] == epoch, 'import epoch changed during observation')
    stable = v['isChainBlock'] and before == again and set(links) == expected
    return epoch, synced, point, stable


def verify_child(before, child):
    require(child.get('parent') == before['sink'] and child['parents'] == [before['sink']]
            and child['algo'] == 8 and child['transactions'] == 1 and child['blue'] > before['blue']
            and child['daa'] == before['virtual'] >= before['daa'], 'unexpected selected heartbeat child')


class Progress:
    def __init__(self, local, root, stack, timeout):
        self.root, self.directory = root, root/'run'
        self.deadline = time.monotonic() + timeout
        self.local = local
        self.cfg, _, self.after = local.load_session(root)
        private_directory(self.directory)
        lock = os.open(self.directory/'progress.lock', os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
        stack.callback(os.close, lock)
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        self.connected = binding(local, root, self.cfg, self.after)
        self.origin = self.connected['originMs']
        self.path = self.directory/'heartbeat-permit.json'
        require(not os.path.lexists(self.path), 'outstanding heartbeat permit')
        self.clock = self.directory/'clock'
        self.stamp = document(self.clock)['timestampMs']
        require(uint(self.stamp) and self.stamp >= self.origin, 'invalid clock timestamp')
        self.logs = [ClockLog(stack, self.directory/f'node-{i+1}.log') for i in range(4)]
        self.peers = [stack.enter_context(closing(local.peer(self.cfg, i))) for i in range(4)]
        self.pool = stack.enter_context(ThreadPoolExecutor(4))
        self.epochs = None
        self.output = self.directory/f'progress-{time.time_ns()}.jsonl'
        self.stream = stack.enter_context(os.fdopen(os.open(
            self.output, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), 'wb'))
        self.interrupted = False

    def record(self, **fields):
        self.stream.write(canonical(dict(whenNs=time.time_ns(), requestedMs=self.stamp, **fields))+b'\n')
        self.stream.flush()
        os.fsync(self.stream.fileno())

    def command(self, stamp):
        return canonical(dict(version=1, genesis=self.after['genesis'], timestampMs=stamp))

    def check(self):
        if self.interrupted or (self.root/'STOP').exists() or (self.root/'stopped.json').exists():
            raise InterruptedError('session stopped')
        if time.monotonic() >= self.deadline:
            raise TimeoutError('trial progression deadline')
        self.local.space(self.root)
        require(document(self.root/'connected.json') == self.connected
                and read(self.clock, private=True) == self.command(self.stamp), 'session or private clock changed')

    def barrier(self):
        until = time.monotonic() + 10
        while True:
            self.check()
            confirmed = [log.confirmed(self.origin, self.stamp) for log in self.logs]
            if all(confirmed):
                return
            if time.monotonic() >= until:
                raise TimeoutError(f'partial clock acknowledgement {confirmed}')
            time.sleep(.025)

    def fleet(self, *, synced=False):
        def observe(i):
            return sample(self.peers[i], self.after, self.connected['peers'], i)

        while True:
            self.check()
            rows = list(self.pool.map(observe, range(4)))
            epochs = [row[0] for row in rows]
            require(self.epochs in (None, epochs), 'observer import epoch changed')
            self.epochs = epochs
            self.check()
            if all(stable and point == rows[0][2] and (ready or not synced) for _, ready, point, stable in rows):
                return rows[0][2]
            time.sleep(.1)

    def beat(self, before, steps):
        with permit(self.path, before):
            for _ in range(steps):
                target = self.stamp + HEARTBEAT_INTERVAL_MS
                # The private Rust clock also enforces the original 100x wall ceiling.
                while self.origin + 100*(time.time_ns()//1_000_000 - self.origin) <= target + 1000:
                    self.check()
                    time.sleep(.025)
                current = self.fleet()
                if current != before:
                    break
                with staged(self.clock, self.command(target)) as path:
                    self.check()
                    os.replace(path, self.clock)
                    self.stamp = target
                    sync_directory(self.directory)
                self.barrier()
                self.record(clockAcknowledged=4, permittedParent=before['sink'], virtualDaa=before['virtual'])
                until = time.monotonic() + 1.1
                while time.monotonic() < until:
                    self.check()
                    if self.peers[0].call('getBlockDagInfo', {})['sink'] != before['sink']:
                        break
                    time.sleep(.1)
                current = self.fleet()
                if current != before:
                    break
            else:
                raise TimeoutError('clock step limit reached without a selected child')
        verify_child(before, current)
        require(read(self.path.with_suffix('.submitted-child'), private=True).hex() == before['sink']+current['sink'],
                'selected heartbeat differs from the native submission journal')
        return current

    def advance(self, target, blocks, steps):
        require(uint(target) and uint(blocks) and blocks and uint(steps) and 1 <= steps <= 60, 'invalid progress bounds')
        self.record(genesis=self.after['genesis'], commit=self.cfg['build']['commit'], peers=self.connected['peers'],
                    originMs=self.origin, rulesId=self.after['tb1Generation']['id'],
                    targetDaa=target, maxBlocks=blocks, stepsPerBlock=steps, privateClock=True, publicMeasurement=False)
        self.barrier()
        point = self.fleet()
        self.record(initial=point, importEpochs=self.epochs)
        count = 0
        while point['daa'] < target:
            require(count < blocks and point['virtual'] <= target, 'block limit or target would be crossed')
            self.check()
            point = self.beat(point, steps)
            count += 1
            self.record(child=point)
        require(point['daa'] == target and self.fleet(synced=True) == point, 'wrong or moving final selection')
        result = dict(output=str(self.output), selected=point, matchingSyncedPeers=4, blocks=count,
                      privateClock=True, publicMeasurement=False)
        self.record(final=result)
        return result


def main():
    import testnet12_tb1_trial_local as local

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--root', type=Path, required=True)
    parser.add_argument('--target-daa', type=int, required=True, help='exact selected header DAA')
    parser.add_argument('--max-blocks', type=int, required=True, help='including repeated selected DAA')
    parser.add_argument('--steps-per-block', type=int, default=60, help='one to sixty clock intervals per child')
    parser.add_argument('--timeout', type=int, required=True, help='monotonic deadline in seconds')
    args = parser.parse_args()
    require(0 < args.timeout < 2**63, 'invalid timeout')
    os.umask(0o077)
    with ExitStack() as stack:
        progress = Progress(local, args.root, stack, args.timeout)

        def stop(*_):
            progress.interrupted = True

        for sig in (signal.SIGINT, signal.SIGTERM):
            stack.callback(signal.signal, sig, signal.signal(sig, stop))
        try:
            result = progress.advance(args.target_daa, args.max_blocks, args.steps_per_block)
        except Exception as exc:
            progress.record(failure=str(exc))
            raise
        print(canonical(result).decode(), flush=True)


if __name__ == '__main__':
    main()
