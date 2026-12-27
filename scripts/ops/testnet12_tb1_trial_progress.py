"""Advance a local 316 DAA trial started with trial_local run --heartbeat.

Use PYTHONPATH=scripts/ops:scripts/drills. --target-daa issues coinbase-only
permits. --transaction-id with --parent and --virtual-daa permits one child
carrying an already submitted transaction, with no signing or resubmission.
After a separately requested successor, repeat the transaction arguments with
--receipt for a read-only selected acceptance check.
Native PoW, branch selection and all deadlines stay in force.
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
import sys
import tempfile
import time

import testnet12_selected_carrier as carrier
from smol_admission_carriers import block, point as outpoint
from testnet12_role_recovery import DARWIN_NODE_STACK_PREFIX
from protected_historical_clock import HEARTBEAT_INTERVAL_MS
from testnet12_mad2_payments import canonical, private_directory, sync_directory
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_continuous_setup import decode, read


START = re.compile(rb'\[test-clock\] isolated simulated wall clock starts at (\d+); monotonic timers remain real')
ACK = re.compile(rb'\[private-historical-clock\] requested_ms=(\d+) observed_ms=(\d+)')
LIFECYCLE = '4b' + '00'*19


def document(path):
    return decode(read(path, private=True))


def role_key_choice(before, rows):
    """Only a fully reviewed, ordered batch of 1–4 ROLE keys admits one-of selection."""
    if not 1 <= len(rows) <= 4 or not all(row['tag'] == 'TB1KEY02' for row in rows):
        return None
    keys = [{k: row[k] for k in ('transactionId', 'signedHash')} for row in rows]
    ids = [item['transactionId'] for item in keys]
    require(digest64(before['sink']) and uint(before['virtual'])
            and all(digest64(value) for item in keys for value in item.values())
            and ids == sorted(set(ids)) and len({item['signedHash'] for item in keys}) == len(keys),
            'ambiguous ROLE key choice')
    return dict(roleKeyChoiceSink=before['sink'], daa=before['virtual'], roleKeys=keys)


def check_role_key_choice(before, request, rows):
    expected = role_key_choice(before, rows)
    wire = canonical(expected)
    require(expected is not None and canonical(request.get('roleKeyChoice')) == wire,
            'different ROLE key choice')
    return wire


def ready_batch_permit(before, rows, anchor):
    """Bind every reviewed Ready original, even when the template includes only the anchor."""
    require(rows, 'empty Ready batch')
    if not all(row['tag'] == 'TB1RDY03' for row in rows):
        return None
    items = [{k: row[k] for k in ('transactionId', 'signedHash')} for row in rows]
    ids = [item['transactionId'] for item in items]
    require(len(items) <= 16 and digest64(before['sink']) and uint(before['virtual'])
            and all(digest64(value) for item in items for value in item.values())
            and ids == sorted(set(ids)) and anchor in ids
            and len({item['signedHash'] for item in items}) == len(items), 'invalid Ready batch')
    return dict(readyBatchSink=before['sink'], daa=before['virtual'], transactionId=anchor, readyBatch=items)


def check_ready_permit(before, request, rows):
    expected = ready_batch_permit(before, rows, request['transactionId'])
    wire = canonical(expected)
    require(expected is not None and canonical(request.get('readyBatchPermit')) == wire,
            'different Ready batch permit')
    return wire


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
def permit(path, point, transaction_id=None):
    # Link a complete wire record exclusively. Never replace another request,
    # downgrade to a general sink permit or modify the native child journal.
    if transaction_id is None:
        raw = canonical(dict(coinbaseOnlySink=point['sink'], daa=point['virtual']))
    else:
        require(digest64(transaction_id), 'missing transaction ID')
        raw = canonical(dict(sink=point['sink'], daa=point['virtual'], transactionId=transaction_id))
    with linked_permit(path, raw):
        yield


@contextmanager
def linked_permit(path, raw):
    """Publish a complete validated wire exclusively, withdrawing only our own inode."""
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
    # Older launchers recorded argv alone. The stack adjustment affects
    # exec only and depends on the launcher process, not this observer.
    formats = [{}, dict(stackPrefix=[])]
    if sys.platform == 'darwin':
        formats.append(dict(stackPrefix=list(DARWIN_NODE_STACK_PREFIX)))
    for i, pid in enumerate(connected['pids']):
        argv, _ = local.launch_settings(root, cfg, i, origin)
        actual = document(root/'run'/f'node-{i+1}.json')
        formats = [fmt for fmt in formats if actual == dict(pid=pid, argv=argv, **fmt)]
        require(len(formats) == 1, 'launcher record changed')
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
        require(digest64(parent) and page['available'] is True
                and uint(page['totalBytes']) and 0 < page['totalBytes'] <= 512 << 20
                and uint(page['offset']) and page['offset'] == 0
                and page['header']['hash'] == sink and page['parentHeader']['hash'] == parent
                and digest64(page['stateRoot']), 'selected parent state unavailable or inconsistent')
        point.update(parent=parent, parentRoot=page['stateRoot'], algo=h['powAlgoId'], parents=h['parentsByLevel'][0],
                     transactions=len(v['transactionIds']))
    again = pin()
    require(again[0] == epoch, 'import epoch changed during observation')
    stable = v['isChainBlock'] and before == again and set(links) == expected
    return epoch, synced, point, stable


def verify_child(before, child, *, transactions=1):
    require(child.get('parent') == before['sink'] and child['parents'] == [before['sink']]
            and child['algo'] == 8 and child['transactions'] == transactions and child['blue'] > before['blue']
            and child['daa'] == before['virtual'] >= before['daa'], 'unexpected selected heartbeat child')


def issue_once(path, row):
    # Even an interrupted write consumes the attempt. A timeout is not evidence
    # that the worker failed to submit a solved child.
    with os.fdopen(os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), 'wb') as stream:
        stream.write(canonical(row))
        stream.flush()
        os.fsync(stream.fileno())
    sync_directory(path.parent)


def inputs(tx):
    return [outpoint(entry['previousOutpoint']) for entry in tx['inputs']]


def non_orphan(entry):
    # RpcMempoolEntry has no serde rename_all. Its surrounding response and
    # nested RpcTransaction both use camelCase.
    return entry.get('is_orphan') is False and 'isOrphan' not in entry


def is_role_key(tx):
    if tx['subnetworkId'] != LIFECYCLE:
        return False
    payload = carrier.raw(tx['payload'])
    if not payload.startswith(b'TB1KEY02'):
        return False
    # common_keys::{BODY_LEN, PAYLOAD_LEN}, for the original ROLE binding.
    body = 64 * 3 + 68 + 1 + 2592 + 3 * 64
    require(len(payload) == 8 + body + 2 * 4627 + 3 * (2592 + 4627), 'invalid common ROLE key packet')
    return True


def is_ready(tx):
    if tx['subnetworkId'] != LIFECYCLE:
        return False
    payload = carrier.raw(tx['payload'])
    if not payload.startswith(b'TB1RDY03'):
        return False
    require(len(payload) == 8 + 204 + 4627 and payload[8:12] == (64).to_bytes(4, 'big'),
            'invalid common Ready packet')
    return True


def pending(peers, parent, txid):
    # The Rust transactionId filter requires presence, but allows other pool
    # entries in the same template. Check the isolated fleet including orphans.
    pools = [peer.call('getMempoolEntries', dict(includeOrphanPool=True, filterTransactionPool=False))['mempoolEntries']
             for peer in peers]
    require(pools[0], 'transaction absent from hub')
    candidates = [r for r in pools[0] if r['transaction']['verboseData']['transactionId'] == txid]
    require(len(candidates) == 1 and non_orphan(candidates[0]), 'expected one non-orphan hub transaction')
    tx = candidates[0]['transaction']
    signed = carrier.transaction_hash(tx)
    keys = inputs(tx)
    require(keys and len(keys) == len(set(keys)) and tx['subnetworkId'] != '01'+'00'*19,
            'missing or repeated transaction inputs')
    for peer, pool in zip(peers, pools, strict=True):
        for entry in pool:
            other = entry['transaction']
            if other['verboseData']['transactionId'] != txid:
                require(set(keys).isdisjoint(inputs(other)), 'conflicting pool inputs')
                raise ValueError('unrelated pending transaction could share the heartbeat')
            require(non_orphan(entry) and carrier.transaction_hash(other, identifier=True) == txid
                    and carrier.transaction_hash(other) == other['verboseData']['hash'] == signed,
                    'orphan or different signed transaction')
        require(len(pool) <= 1, 'duplicate transaction in pool')
        body = block(peer, parent, True)
        meta = body['verboseData']
        require(meta['isChainBlock'] is True and body['header']['hash'] == meta['hash'] == parent
                and meta['transactionIds'] == [t['verboseData']['transactionId'] for t in body['transactions']]
                and txid not in meta['transactionIds'] and body['transactions']
                and carrier.verify_body(body, parent, meta['transactionIds'][0], body['transactions'][0]['verboseData']['hash'])
                and all(set(keys).isdisjoint(inputs(t)) for t in body['transactions']),
                'selected parent already contains transaction or conflicting inputs')
    row = dict(transactionId=txid, signedHash=signed, inputs=keys)
    if is_ready(tx):
        require(all(entry['signatureScript'] for entry in tx['inputs']), 'unsigned Ready transaction')
        row['tag'] = 'TB1RDY03'
    elif is_role_key(tx):
        require(all(entry['signatureScript'] for entry in tx['inputs']), 'unsigned ROLE key transaction')
        row['tag'] = 'TB1KEY02'
    return row


def inclusion(peer, before, child, request):
    source = child['sink']
    body = block(peer, source, True)
    header, meta, txs = body['header'], body['verboseData'], body['transactions']
    txid = request['transactionId']
    require(meta['isChainBlock'] is True and meta['hash'] == header['hash'] == source
            and header['daaScore'] == before['virtual'] and header['powAlgoId'] == 8
            and meta['selectedParentHash'] == before['sink'] and header['parentsByLevel'][0] == [before['sink']]
            and len(txs) == 2 and txs[0]['subnetworkId'] == '01'+'00'*19 and not txs[0]['inputs']
            and meta['transactionIds'] == [t['verboseData']['transactionId'] for t in txs]
            and meta['transactionIds'][1] == txid and inputs(txs[1]) == request['inputs']
            and carrier.verify_body(body, source, txid, request['signedHash']), 'wrong selected transaction body')
    if 'readyBatchPermit' in request or request.get('tag') == 'TB1RDY03':
        require('readyBatchPermit' in request and is_ready(txs[1]), 'missing Ready permit or carrier')
        check_ready_permit(before, request, [request])
    # A pre-choice carry journal has neither field. Its exact signed body
    # remains readable, but no new ROLE submission uses the txid-only wire.
    if 'roleKeyChoice' in request or request.get('tag') == 'TB1KEY02':
        require(request.get('tag') == 'TB1KEY02' and is_role_key(txs[1]), 'missing ROLE key carrier')
        check_role_key_choice(before, request, [request])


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

    def beat(self, before, steps, request=None):
        txid = request['transactionId'] if request else None
        wire = None
        if request and request.get('tag') == 'TB1RDY03':
            wire = check_ready_permit(before, request, [request])
        elif request and request.get('tag') == 'TB1KEY02':
            wire = check_role_key_choice(before, request, [request])
        attempt = self.directory/f"carry-{before['sink']}.json"
        journal = self.path.with_suffix('.submitted-child')

        def submitted():
            if not request or not os.path.lexists(journal):
                return False
            raw = read(journal, private=True)
            require(len(raw) == 128, 'invalid native child record')
            return raw[:64].hex() == before['sink']

        if request:
            require(not submitted() and not os.path.lexists(self.path.with_suffix('.submitted-child.tmp')),
                    'prior native submission requires reconciliation')
            issue_once(attempt, request)
            self.check()
        else:
            require(not os.path.lexists(attempt), 'transaction attempt on this parent requires reconciliation')
        grant = linked_permit(self.path, wire) if wire is not None else permit(self.path, before, txid)
        with grant:
            for step in range(steps):
                target = self.stamp + HEARTBEAT_INTERVAL_MS
                # The private Rust clock also enforces the original 100x wall ceiling.
                while self.origin + 100*(time.time_ns()//1_000_000 - self.origin) <= target + 1000:
                    self.check()
                    time.sleep(.025)
                current = self.fleet()
                if current != before or submitted():
                    break
                if request and step:
                    fresh = pending(self.peers, before['sink'], txid)
                    require(all(request[k] == v for k, v in fresh.items()), 'pending transaction changed')
                    if submitted():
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
                    if submitted() or self.peers[0].call('getBlockDagInfo', {})['sink'] != before['sink']:
                        break
                    time.sleep(.1)
                if submitted():
                    break
                current = self.fleet()
                if current != before:
                    break
            else:
                raise TimeoutError('clock step limit reached without a selected child')
            # Native rechecks the frozen Ready or ROLE permit after journaling.
            while wire is not None and current == before:
                require(read(self.path, private=True) == wire and submitted(), 'changed frozen permit or journal')
                current = self.fleet()
                if current == before:
                    time.sleep(.1)
        # Ordinary permits are withdrawn before waiting for selection.
        while current == before:
            current = self.fleet()
            if current == before:
                time.sleep(.1)
        verify_child(before, current, transactions=2 if request else 1)
        require(read(journal, private=True).hex() == before['sink']+current['sink'],
                'selected heartbeat differs from the native submission journal')
        if 'firstExecV4Daa' in self.after.get('tb1Generation', {}):
            from testnet12_tb1_first_exec import active_at, observe
            from testnet12_paid_producer import _view
            at = active_at(self.after)
            if current['daa'] == at - 1 or before['daa'] < at <= current['daa']:
                require(self.fleet(synced=True) == current, 'changed first EXEC parent')
                replies = list(self.pool.map(lambda p: _view(p, 'model-allocation', ''), self.peers))
                checked = observe(self.after, current, replies)
                require(self.fleet(synced=True) == current, 'first EXEC cut moved')
                self.record(firstExec=checked, replies=replies)
        return current

    def transaction(self, parent, virtual, txid, steps, *, receipt=False, signed_hash=None):
        require(digest64(parent) and digest64(txid) and uint(virtual) and uint(steps) and 1 <= steps <= 60
                and (signed_hash is None or digest64(signed_hash)), 'invalid parent, transaction or clock bounds')
        self.barrier()
        point = self.fleet(synced=True)
        scope = dict(genesis=self.after['genesis'], rulesId=self.after['tb1Generation']['id'],
                     commit=self.cfg['build']['commit'], peers=self.connected['peers'], importEpochs=self.epochs,
                     parent=parent, virtualDaa=virtual, transactionId=txid)
        self.record(scope=scope, receiptOnly=receipt, publicMeasurement=False)
        attempt = self.directory/f'carry-{parent}.json'
        included = self.directory/f'included-{parent}.json'
        before = dict(sink=parent, virtual=virtual)
        if receipt:
            request = document(attempt)
            require(point['sink'] != parent and all(request[k] == v for k, v in scope.items())
                    and (signed_hash is None or request['signedHash'] == signed_hash), 'different transaction attempt')
            if included.exists():
                child = document(included)
            else:
                # A process may have stopped after submission, before observing
                # the native child. Never infer inclusion from this pointer.
                journal = read(self.path.with_suffix('.submitted-child'), private=True).hex()
                require(len(journal) == 256 and journal[:128] == parent, 'no matching submitted child')
                child = dict(sink=journal[128:])
        else:
            require(point['sink'] == parent and point['virtual'] == virtual, 'different selected parent or virtual DAA')
            require(not os.path.lexists(attempt), 'transaction permit already attempted for this parent')
            request = dict(scope, **pending(self.peers, parent, txid))
            if request.get('tag') == 'TB1RDY03':
                request['readyBatchPermit'] = ready_batch_permit(before, [request], txid)
            elif request.get('tag') == 'TB1KEY02':
                request['roleKeyChoice'] = role_key_choice(before, [request])
            require(signed_hash is None or request['signedHash'] == signed_hash, 'different expected signed hash')
            require(self.fleet(synced=True) == point, 'parent changed during pool inspection')
            child = self.beat(point, steps, request)
            point = child
        for peer in self.peers:
            inclusion(peer, before, child, request)
        require(self.fleet(synced=True) == point, 'changed selection during inclusion review')
        if not receipt:
            issue_once(included, child)
        self.record(includedBlock=child['sink'], signedHash=request['signedHash'], matchingPeers=4)
        receipts = [carrier.receipt(peer, parent, point['sink'], txid, request['signedHash']) for peer in self.peers]
        accepted = receipts[0]
        require(receipts.count(accepted) == 4 and (accepted is None or
                (accepted['sources'] == [child['sink']] and accepted['parent'] == child['sink']))
                and self.fleet(synced=True) == point, 'different receipt, source or final selection')
        result = dict(output=str(self.output), selected=point, matchingSyncedPeers=4, transactionId=txid,
                      includedBlock=child['sink'], signedHash=request['signedHash'], receipt=accepted,
                      state='Accepted' if accepted else 'IncludedAcceptanceUnconfirmed',
                      resendAuthorized=False, privateClock=True, publicMeasurement=False)
        self.record(final=result)
        return result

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
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument('--target-daa', type=int, help='exact selected header DAA')
    mode.add_argument('--transaction-id', '--txid', help='one pending transaction on an explicitly pinned parent')
    parser.add_argument('--parent', help='exact selected parent for the transaction')
    parser.add_argument('--virtual-daa', type=int, help='exact candidate DAA for the transaction')
    parser.add_argument('--signed-hash', help='optional additional pin for the exact signed transaction')
    parser.add_argument('--receipt', action='store_true', help='check the original transaction without issuing a permit')
    parser.add_argument('--max-blocks', type=int, help='required for --target-daa, including repeated selected DAA')
    parser.add_argument('--steps-per-block', type=int, default=60, help='one to sixty clock intervals per child')
    parser.add_argument('--timeout', type=int, required=True, help='monotonic deadline in seconds')
    args = parser.parse_args()
    require(0 < args.timeout < 2**63, 'invalid timeout')
    if args.transaction_id is None:
        require(args.max_blocks is not None and args.parent is None and args.virtual_daa is None
                and args.signed_hash is None and not args.receipt, 'expected only --target-daa and --max-blocks')
    else:
        require(args.max_blocks is None and args.parent and args.virtual_daa is not None,
                'transaction mode requires --parent and --virtual-daa and permits at most one child')
    os.umask(0o077)
    with ExitStack() as stack:
        progress = Progress(local, args.root, stack, args.timeout)

        def stop(*_):
            progress.interrupted = True

        for sig in (signal.SIGINT, signal.SIGTERM):
            stack.callback(signal.signal, sig, signal.signal(sig, stop))
        try:
            if args.transaction_id is None:
                result = progress.advance(args.target_daa, args.max_blocks, args.steps_per_block)
            else:
                result = progress.transaction(args.parent, args.virtual_daa, args.transaction_id, args.steps_per_block,
                                              receipt=args.receipt, signed_hash=args.signed_hash)
        except Exception as exc:
            progress.record(failure=str(exc))
            raise
        print(canonical(result).decode(), flush=True)


if __name__ == '__main__':
    main()
