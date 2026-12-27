"""TB1 batch checks and single-use empty permits for an isolated hub and seven leaves.

The caller owns RPC connections, ClockLog objects, the session deadline,
the exclusive session lock, transaction permits and clock writes. Persist the
exact pending() result before granting its transactionId. Recheck pending
after any wait and retain the original even on a partial or failed carry.
"""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from copy import deepcopy
import os
import time
from threading import Lock

import testnet12_tb1_trial_edge as edge
import testnet12_tb1_trial_progress as progress
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_isolated_holders import tb

carrier = progress.carrier
role_key_choice = progress.role_key_choice
NODES = 8
COINBASE = '01' + '00'*19
LIFECYCLE = progress.LIFECYCLE
# Initial paid recovery and the ordinary isolated v4 Holder packets.
TAGS = frozenset('TB1RCV03 TB1KEY02 TB1CHO01 TB1RDY03 TB1VSP03 TB1CRF01 TB1HCR01 '
                 'TB1EBK01 TB1JRD03 TB1JRD02 TB1SFR01 TB1REL03 TB1CRA01 TB1CRT01 TB1PCF01'.split())


class PendingPropagation(ValueError):
    """A checked leaf transaction has not arrived at the hub yet."""


def check_generation_clock(point, committee):
    """Allow a certified successor to start after the predecessor stops signing.

    The selected clock chooses the RPC stage. The next candidate uses the
    virtual DAA. Neither clock may reopen a missed certificate deadline.
    This is a driver guard only. The node still verifies every carrier.
    """
    current = committee['currentGeneration']
    phase = current['stage']
    selected, candidate = point['daa'], point['virtual']
    deadline = current['roleDeadlineExclusiveDaa']
    require(committee['selectedTip'] == point['sink'] and committee['nowDaa'] == selected
            and committee['selectedTipBlueScore'] == point['blue']
            and uint(selected) and uint(candidate) and uint(deadline) and selected <= candidate
            and current['signingAuthorized'] is False, 'changed selected TB1 clock')
    if phase in ('AwaitingRoleFreeze', 'AwaitingRolePublication', 'AwaitingSuccessorKeys', 'AwaitingCertificate'):
        require(candidate < deadline, 'uncertified ROLE deadline reached')
        return
    require(phase in ('WaitingForService', 'RecheckSuccessorStart'), 'unavailable TB1 successor')
    successor = current['successor']
    require(isinstance(successor, dict) and 'refusal' not in successor
            and successor.get('keysRegistered') == 4
            and all(digest64(successor.get(k)) for k in ('authority', 'assignment', 'certificateBlock', 'resultBlock'))
            and successor['assignment'] != current['assignment'], 'incomplete successor certificate')
    start, end = successor['serviceFromDaa'], successor['serviceUntilExclusive']
    require(uint(start) and uint(end) and start < end and candidate < end, 'successor service expired')
    if phase == 'RecheckSuccessorStart':
        require(selected >= max(start, deadline), 'premature successor start review')


def _transaction(tx, *, tags=TAGS):
    txid = carrier.transaction_hash(tx, identifier=True)
    signed = carrier.transaction_hash(tx)
    meta = tx['verboseData']
    require(txid == meta['transactionId'] and signed == meta['hash'], 'different transaction ID or signed hash')
    tag = carrier.raw(tx['payload'])[:8].decode('ascii')
    if tag == 'TB1KEY02':
        require(progress.is_role_key(tx), 'expected common ROLE key carrier')
    if tag == 'TB1RDY03':
        require(progress.is_ready(tx), 'expected common Ready carrier')
    keys = progress.inputs(tx)
    require(tx['subnetworkId'] == LIFECYCLE and tag in tags and keys and len(set(keys)) == len(keys)
            and all(entry['signatureScript'] for entry in tx['inputs']), 'expected signed isolated TB1 carrier')
    row = dict(transactionId=txid, signedHash=signed, inputs=keys, tag=tag)
    if tag in ('TB1EBK01', 'TB1JRD03'):
        row['edge'] = edge.decode(tx)
    return row


def _selected_body(peer, point):
    return verify_selected_body(progress.block(peer, point['sink'], True), point)


def verify_selected_body(body, point):
    key = point['sink']
    header, meta, txs = body['header'], body['verboseData'], body['transactions']
    require(meta['isChainBlock'] is True and meta['hash'] == header['hash'] == key
            and header['daaScore'] == point['daa'] and header['blueScore'] == point['blue']
            and header['timestamp'] == point['timestamp'] and txs and txs[0]['subnetworkId'] == COINBASE
            and not txs[0]['inputs'] and meta['transactionIds'] == [t['verboseData']['transactionId'] for t in txs]
            and len(set(meta['transactionIds'])) == len(txs)
            and carrier.verify_body(body, key, meta['transactionIds'][0], txs[0]['verboseData']['hash']),
            'wrong selected header or transaction body')
    return body


PAID_TAGS = frozenset(('TB1EXC01 FOW1MP01 TB1PAY01 TB1PNC01 TB1ORG01 MOE2REF1 MOE2REF2 '
                       'FOW1PR01 G14SUP02 TB1RPL01 G14LOT01 FOW1FN01 TB1QFW01 MOE3PAY1').split())


MODEL_PREFIXES = (bytes.fromhex('0100af0100'), bytes.fromhex('01008c'), b'MAD2AU01', b'MAD2BD01',
                  b'MAD2PR02', b'MAD2HX01', b'MAD2QC03')


def reviewed(tx, transaction):
    """An attached private lane authenticates originals. Recheck the wire independently."""
    if transaction is _transaction:
        return _transaction(tx)
    row = transaction(tx)
    tag = row['tag']
    if tag in ('WALLET01', 'MODEL001'):
        wallet = tag == 'WALLET01'
        tid = carrier.transaction_hash(tx, identifier=True)
        signed = carrier.transaction_hash(tx)
        keys = progress.inputs(tx)
        require(tx['subnetworkId'] == ('00'*20 if wallet else LIFECYCLE)
                and len(tx['outputs']) == (2 if wallet else 1)
                and (tx['payload'] == '' if wallet else carrier.raw(tx['payload']).startswith(MODEL_PREFIXES))
                and len(keys) == 1 and tx['inputs'][0]['signatureScript']
                and tx['verboseData']['transactionId'] == tid and tx['verboseData']['hash'] == signed
                and row == dict(transactionId=tid, signedHash=signed, inputs=keys, tag=tag),
                'different setup transaction')
    else:
        require(row == _transaction(tx, tags=TAGS | PAID_TAGS), 'different reviewed transaction')
    return row


def _pool(peer, sponsor=None, transaction=_transaction):
    entries = peer.call('getMempoolEntries', dict(includeOrphanPool=True, filterTransactionPool=False))['mempoolEntries']
    result = {}
    for entry in entries:
        require(progress.non_orphan(entry), 'orphan or ambiguous mempool entry')
        row = reviewed(entry['transaction'], transaction)
        if sponsor is not None:
            sponsor.inspect(entry['transaction'],row)
        txid = row['transactionId']
        require(txid not in result, 'duplicate mempool entry')
        result[txid] = row
    return result


class _ReceiptReads:
    """Share immutable block/page reads across a batch, always reread the live sink."""

    def __init__(self, peer):
        self.peer = peer
        self.cache = {}

    def call(self, method, params=None):
        if method == 'getBlockDagInfo':
            return self.peer.call(method, params)
        require(method in ('getBlock', 'getVirtualChainFromBlock'), 'unexpected receipt read')
        key = (method, tuple(sorted(params.items())))
        if key not in self.cache:
            self.cache[key] = self.peer.call(method, params)
        return self.cache[key]


class Fleet:
    transaction = staticmethod(_transaction)

    def __init__(self, peers, after, ids, logs, origin, check):
        require(after['network'] == 'devnet-1' and digest64(after['genesis']) and after['genesis'] != tb.GENESIS
                and after['build']['privateIntegrationConfig'] is True and after['build']['privateIntegrationClock'] is True
                and after['shortCourtProfile'] is False and uint(origin) and origin > 0, 'expected isolated paid devnet')
        require(len(peers) == len(ids) == len(logs) == NODES and len(set(ids)) == NODES
                and len(set(map(id, peers))) == len(set(map(id, logs))) == NODES
                and all(isinstance(key, str) and key for key in ids), 'expected eight distinct nodes and clock logs')
        self.peers, self.ids, self.logs = tuple(peers), tuple(ids), tuple(logs)
        self.after, self.origin, self.check = after, origin, check
        self.epochs = None
        self._pool = None
        self._reading = Lock()

    @contextmanager
    def observers(self):
        """One pool per connected fleet. Never share outstanding calls or results."""
        require(self._pool is None, 'already observing this fleet')
        with ThreadPoolExecutor(NODES) as pool:
            self._pool = pool
            try:
                yield
            finally:
                self._pool = None

    def _read_all(self, read, targets):
        require(self._reading.acquire(blocking=False), 'overlapping observer rounds')
        try:
            if self._pool is None:
                with ThreadPoolExecutor(NODES) as pool:
                    return list(pool.map(read, targets))
            pending = []
            try:
                for target in targets:
                    pending.append(self._pool.submit(read, target))
                return [job.result() for job in pending]
            finally:
                # A failed RPC must not outlive the round or race the next reader.
                for job in pending:
                    if not job.cancel() and not job.cancelled():
                        job.exception()
        finally:
            self._reading.release()

    def barrier(self, stamp):
        require(uint(stamp) and stamp >= self.origin, 'invalid clock target')
        deadline = time.monotonic() + 10
        while True:
            self.check()
            confirmed = [log.confirmed(self.origin, stamp) for log in self.logs]
            if all(confirmed):
                return
            if time.monotonic() >= deadline:
                raise TimeoutError(f'partial clock acknowledgement {confirmed}')
            time.sleep(.025)

    def _all(self, read):
        self.check()
        rows = self._read_all(read, self.peers)
        self.check()
        return rows

    def fleet(self, *, synced=False):
        def observe(i):
            return progress.sample(self.peers[i], self.after, self.ids, i)
        while True:
            self.check()
            rows = self._read_all(observe, range(NODES))
            epochs = [r[0] for r in rows]
            require(self.epochs in (None, epochs), 'observer import epoch changed')
            self.epochs = epochs
            self.check()
            if all(stable and point == rows[0][2] and (ready or not synced) for _, ready, point, stable in rows):
                return rows[0][2]
            time.sleep(.1)

    def _scope(self, before):
        return dict(genesis=self.after['genesis'], peers=list(self.ids), importEpochs=list(self.epochs),
                    parent=before['sink'], virtualDaa=before['virtual'])

    @contextmanager
    def empty_permit(self, request_dir, path, before):
        """Use one private request directory for both empty and transaction attempts.

        Hold the session lock throughout. For example::

            with fleet.empty_permit(request_dir, path, before) as watch:
                for step in range(steps):
                    advance_bounded_clock_step()
                    if watch.poll() is not None:
                        break
            result = fleet.reconcile_empty(request_dir, path, before)

        Stop on Unresolved. Never upgrade or repeat this permit. Only after
        EmptyChildConfirmed may the caller recheck pending on the new parent,
        persist it via issue_once(request_dir / f"request-{child['sink']}.json",
        pending) and grant that batch once. Do not sign or resend arrivals.
        """
        watch = _EmptyWatch(self, request_dir, path, before)
        require(self.fleet() == before, 'different empty permit parent')
        seen, _, _ = self._observed()
        require(not seen and self.fleet() == before, 'pending transaction or changed empty permit parent')
        watch.reserve()
        with progress.permit(path, before):
            yield watch

    def reconcile_empty(self, request_dir, path, before):
        """Observe a withdrawn empty permit. Absence of a native record never proves cancellation."""
        watch = _EmptyWatch(self, request_dir, path, before)
        child = watch.observe(active=False)
        result = dict(state='Unresolved', selected=before, pending=None, resendAuthorized=False, signingAuthorized=False)
        if child is None:
            return result
        watch.unused(child)
        seen, _, _ = self._observed()
        watch.remember(seen)
        pending = self.pending(child) if seen else None
        current = {row['transactionId']: row for row in pending['transactions']} if pending else {}
        watch.remember(current)
        for file in watch.late.iterdir():
            require(file.suffix == '.json' and file.stem in current and current[file.stem] == progress.document(file),
                    'missing or changed late TB1 original')
        require(self.fleet() == child, 'changed selection after empty permit')
        watch.confirm(child, active=False)
        watch.unused(child)
        return dict(result, state='EmptyChildConfirmed', selected=child, pending=pending)

    def _observed(self):
        sponsor = getattr(self,'duty_balances',None) or getattr(self,'sponsor_audit',None)
        # The hub alone reads the native journal. Other observers must return
        # the same full transaction hashes before a permit can be issued.
        if hasattr(self, 'refresh_paid'):
            self.refresh_paid()
        inspect = getattr(self, 'pool_transaction', self.transaction)
        pools = self._all(lambda peer: _pool(peer, sponsor if peer is self.peers[0] else None, inspect))
        seen, spent = {}, set()
        for pool in pools:
            for txid, row in pool.items():
                if txid in seen:
                    require(row == seen[txid], 'different signed transaction across peers')
                else:
                    require(spent.isdisjoint(row['inputs']), 'conflicting batch inputs')
                    spent.update(row['inputs'])
                    reserved = row.get('edge', {}).get('reserved', ())
                    require(spent.isdisjoint(reserved), 'conflicting reserved inputs')
                    spent.update(reserved)
                    seen[txid] = row
        require(all(key.split(':')[0] not in seen for key in spent), 'dependent batch inputs')
        return seen, spent, set(pools[0])

    def pending(self, before, expected=None, *, anchor=None, frozen_ready=None, frozen_role=None):
        """Return the reviewed rows in ID order. A live ROLE poll additionally
        reports late leaf keys for retention only. It cannot grant them.
        """
        require(self.fleet(synced=True) == before, 'different parent before batch')
        seen, spent, hub = self._observed()
        if frozen_role is not None:
            # Probe only an already issued choice. All permitted originals must
            # still be at the hub. A late key is a future candidate, never an
            # alternative under this permit. Inspect the full union for input
            # conflicts, changed witnesses and parent spends even in this case.
            require(frozen_ready is None and expected is None and anchor in frozen_role
                    and role_key_choice(before, list(frozen_role.values())) is not None, 'invalid frozen ROLE keys')
            require(all(txid not in seen or seen[txid] == row for txid, row in frozen_role.items()),
                    'changed permitted ROLE key')
            require(frozen_role.keys() <= hub, 'missing requested heartbeat transaction')
            if any(seen[k]['tag'] != 'TB1KEY02' for k in seen.keys() - hub):
                raise PendingPropagation('TB1 transaction not yet at hub')
        elif frozen_ready is not None:
            # Keep cross-peer conflict and witness checks above. A late leaf
            # must not hold up a permit that cannot include it.
            require(all(txid not in seen or seen[txid] == row for txid, row in frozen_ready.items()),
                    'changed permitted Ready batch')
            require(frozen_ready.keys() <= hub, 'missing requested heartbeat transaction')
            seen = {txid: seen[txid] for txid in frozen_ready}
        elif set(seen) != hub:
            raise PendingPropagation('TB1 transaction not yet at hub')
        if expected is not None:
            require({k: row['signedHash'] for k, row in seen.items()} == expected, 'unexpected TB1 batch')
        if not seen:
            require(anchor is None and self.fleet(synced=True) == before, 'empty batch or changed parent')
            return None
        edge.review(self, before, seen)
        if anchor is None:
            anchor = min(seen)
        require(anchor in seen, 'missing requested heartbeat transaction')

        def check_parent(peer):
            body = _selected_body(peer, before)
            require(seen.keys().isdisjoint(body['verboseData']['transactionIds'])
                    and all(spent.isdisjoint(progress.inputs(tx)) for tx in body['transactions']),
                    'parent contains batch transaction or competing inputs')
        self._all(check_parent)
        require(self.fleet(synced=True) == before, 'changed parent during batch review')
        return dict(**self._scope(before), transactionId=anchor, transactions=[seen[k] for k in sorted(seen)])

    def _review(self, before, child, request, selected, *, receipts):
        require(self.fleet(synced=True) == selected, 'different selected point before batch review')
        require(all(request[k] == v for k, v in self._scope(before).items()), 'different batch parent or session')
        planned = {r['transactionId']: r for r in request['transactions']}
        require(len(planned) == len(request['transactions']) and request['transactionId'] in planned, 'invalid batch journal')
        choice = 'roleKeyChoice' in request
        if choice:
            progress.check_role_key_choice(before, request, request['transactions'])
        if 'readyBatchPermit' in request or all(row['tag'] == 'TB1RDY03' for row in planned.values()):
            progress.check_ready_permit(before, request, request['transactions'])

        def inspect(peer):
            reads = _ReceiptReads(peer) if receipts else peer
            body = _selected_body(reads, child)
            header, meta, txs = body['header'], body['verboseData'], body['transactions']
            progress.verify_child(before, child, transactions=len(txs))
            require(header['powAlgoId'] == 8 and header['parentsByLevel'][0] == [before['sink']]
                    and meta['selectedParentHash'] == before['sink'], 'different carrier parent')
            included = meta['transactionIds'][1:]
            if choice:
                require(len(included) == 1 and included[0] in planned, 'expected one permitted ROLE key')
            else:
                require(request['transactionId'] in included, 'permit transaction absent')
            for tx in txs[1:]:
                # The same pinned body will be used for the receipt. A lane
                # callback must never modify the wire seen by that reader.
                wire = deepcopy(tx) if receipts and self.transaction is not _transaction else tx
                row = reviewed(wire, self.transaction)
                require(wire == tx, 'lane modified the selected carrier')
                require(planned.get(row['transactionId']) == row, 'unexpected or changed TB1 carrier')
            result = dict(included=included, notIncluded=sorted(planned.keys()-set(included)), includedBlock=child['sink'],
                          matchingSyncedPeers=NODES, resendAuthorized=False)
            if receipts:
                verified = carrier.batch_receipts(reads, before['sink'], selected['sink'],
                    {txid: row['signedHash'] for txid, row in planned.items() if txid in included})
                result['transactions'] = []
                for txid, row in planned.items():
                    receipt, state = None, 'NotIncluded'
                    if txid in included:
                        receipt = verified[txid]
                        if choice and selected['sink'] != child['sink']:
                            require(receipt is not None, 'missing selected ROLE key acceptance')
                        require(receipt is None or (receipt['parent'] == child['sink'] and receipt['sources'] == [child['sink']]),
                                'unexpected accepting source')
                        state = 'Accepted' if receipt else 'IncludedAcceptanceUnconfirmed'
                    result['transactions'].append(dict(transactionId=txid, signedHash=row['signedHash'],
                                                       state=state, receipt=receipt))
            return result
        results = self._all(inspect)
        require(results.count(results[0]) == NODES and self.fleet(synced=True) == selected,
                'different batch observations or changed selection')
        return results[0]

    def inclusion(self, before, child, request):
        return self._review(before, child, request, child, receipts=False)

    def receipts(self, before, child, request, selected):
        return self._review(before, child, request, selected, receipts=True)


class _EmptyWatch:
    """Observe arrivals even when only a leaf has the signed transaction."""

    def __init__(self, fleet, directory, path, before):
        progress.private_directory(directory)
        progress.private_directory(path.parent)
        require(digest64(before['sink']) and uint(before['virtual']), 'invalid empty permit parent')
        self.fleet, self.directory, self.path, self.before = fleet, directory, path, dict(before)
        self.request = directory / f"request-{before['sink']}.json"
        self.late = directory / f"late-{before['sink']}"
        self.wire = dict(coinbaseOnlySink=before['sink'], daa=before['virtual'])

    def unused(self, point):
        for name in ('request', 'carry'):
            require(not os.path.lexists(self.directory / f"{name}-{point['sink']}.json"),
                    'prior request on this parent requires reconciliation')

    def pointer(self):
        temporary = self.path.with_suffix('.submitted-child.tmp')
        require(not os.path.lexists(temporary), 'incomplete native child record')
        journal = self.path.with_suffix('.submitted-child')
        pointer = None
        if os.path.lexists(journal):
            identity = journal.lstat()
            raw = progress.read(journal, private=True)
            after = journal.lstat()
            require(len(raw) == 128 and os.path.samestat(identity, after) and identity.st_ctime_ns == after.st_ctime_ns,
                    'invalid or changed native child record')
            pointer = raw.hex()
        require(not os.path.lexists(temporary), 'incomplete native child record')
        return pointer

    def intent(self):
        return dict(**self.fleet._scope(self.before), before=self.before, permit=self.wire)

    def reserve(self):
        self.unused(self.before)
        prior = self.pointer()
        require(prior is None or prior == self.before.get('parent', '') + self.before['sink'],
                'prior native submission requires reconciliation')
        require(not os.path.lexists(self.path), 'active heartbeat permit')
        progress.issue_once(self.request, self.intent())
        self.late.mkdir(mode=0o700)
        progress.sync_directory(self.directory)
        require(self.pointer() == prior, 'native journal changed before empty permit')

    def remember(self, seen):
        progress.private_directory(self.late)
        for txid, row in seen.items():
            file = self.late / f'{txid}.json'
            if not os.path.lexists(file):
                progress.issue_once(file, row)
            require(progress.document(file) == row, 'changed late TB1 original')

    def check(self, active):
        if active:
            require(progress.document(self.path) == self.wire, 'different active heartbeat permit')
        else:
            require(not os.path.lexists(self.path), 'heartbeat permit still active')
        require(progress.document(self.request) == self.intent()
                and not os.path.lexists(self.directory / f"carry-{self.before['sink']}.json"),
                'different empty permit request')

    def confirm(self, child, *, active):
        self.check(active)
        require(self.pointer() == self.before['sink'] + child['sink'], 'different native child record')

    def observe(self, *, active):
        point = self.fleet.fleet()
        self.check(active)
        seen, _, _ = self.fleet._observed()
        self.remember(seen)
        if point == self.before:
            # A native worker can still be between its last permit read and
            # the journal write. Stay on this permit, even if the hub is busy.
            return None
        progress.verify_child(self.before, point)
        self.confirm(point, active=active)

        def inspect(peer):
            body = _selected_body(peer, point)
            header = body['header']
            require(len(body['transactions']) == 1 and header['powAlgoId'] == 8
                    and header['parentsByLevel'][0] == [self.before['sink']]
                    and body['verboseData']['selectedParentHash'] == self.before['sink'], 'different empty carrier')
        self.fleet._all(inspect)
        require(self.fleet.fleet() == point, 'changed empty selection')
        self.confirm(point, active=active)
        return point

    def poll(self):
        """Return None while the original permit is outstanding, otherwise its verified empty child."""
        return self.observe(active=True)
