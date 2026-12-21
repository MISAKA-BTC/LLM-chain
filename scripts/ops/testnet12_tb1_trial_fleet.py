"""Read-only TB1 batch checks for an isolated hub and seven leaves.

The caller owns RPC connections, ClockLog objects, the session deadline,
the original request journal and all permit and clock writes. Persist the
exact pending() result before granting its transactionId. Recheck pending
after any wait and retain the original even on a partial or failed carry.
"""
from concurrent.futures import ThreadPoolExecutor
import time

import testnet12_tb1_trial_progress as progress
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_isolated_holders import tb

carrier = progress.carrier
NODES = 8
COINBASE = '01' + '00'*19
LIFECYCLE = '4b' + '00'*19
# Initial paid recovery and the ordinary isolated v4 Holder packets.
TAGS = frozenset('TB1RCV03 TB1KEY02 TB1CHO01 TB1RDY03 TB1VSP03 TB1CRF01 TB1HCR01 '
                 'TB1JRD02 TB1SFR01 TB1REL03 TB1CRA01 TB1CRT01 TB1PCF01'.split())


class PendingPropagation(ValueError):
    """A checked leaf transaction has not arrived at the hub yet."""


def _transaction(tx):
    txid = carrier.transaction_hash(tx, identifier=True)
    signed = carrier.transaction_hash(tx)
    meta = tx['verboseData']
    require(txid == meta['transactionId'] and signed == meta['hash'], 'different transaction ID or signed hash')
    tag = carrier.raw(tx['payload'])[:8].decode('ascii')
    keys = progress.inputs(tx)
    require(tx['subnetworkId'] == LIFECYCLE and tag in TAGS and keys and len(set(keys)) == len(keys)
            and all(entry['signatureScript'] for entry in tx['inputs']), 'expected signed isolated TB1 carrier')
    return dict(transactionId=txid, signedHash=signed, inputs=keys, tag=tag)


def _selected_body(peer, point):
    key = point['sink']
    body = progress.block(peer, key, True)
    header, meta, txs = body['header'], body['verboseData'], body['transactions']
    require(meta['isChainBlock'] is True and meta['hash'] == header['hash'] == key
            and header['daaScore'] == point['daa'] and header['blueScore'] == point['blue']
            and header['timestamp'] == point['timestamp'] and txs and txs[0]['subnetworkId'] == COINBASE
            and not txs[0]['inputs'] and meta['transactionIds'] == [t['verboseData']['transactionId'] for t in txs]
            and len(set(meta['transactionIds'])) == len(txs)
            and carrier.verify_body(body, key, meta['transactionIds'][0], txs[0]['verboseData']['hash']),
            'wrong selected header or transaction body')
    return body


def _pool(peer):
    entries = peer.call('getMempoolEntries', dict(includeOrphanPool=True, filterTransactionPool=False))['mempoolEntries']
    result = {}
    for entry in entries:
        require(progress.non_orphan(entry), 'orphan or ambiguous mempool entry')
        row = _transaction(entry['transaction'])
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
        with ThreadPoolExecutor(NODES) as pool:
            rows = list(pool.map(read, self.peers))
        self.check()
        return rows

    def fleet(self, *, synced=False):
        def observe(i):
            return progress.sample(self.peers[i], self.after, self.ids, i)
        with ThreadPoolExecutor(NODES) as pool:
            while True:
                self.check()
                rows = list(pool.map(observe, range(NODES)))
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

    def pending(self, before, expected=None, *, anchor=None):
        """Return the hub batch in ID order, or None when all eight pools are empty."""
        require(self.fleet(synced=True) == before, 'different parent before batch')
        pools = self._all(_pool)
        seen, spent = {}, set()
        for pool in pools:
            for txid, row in pool.items():
                if txid in seen:
                    require(row == seen[txid], 'different signed transaction across peers')
                else:
                    require(spent.isdisjoint(row['inputs']), 'conflicting batch inputs')
                    spent.update(row['inputs'])
                    seen[txid] = row
        require(all(key.split(':')[0] not in seen for key in spent), 'dependent batch inputs')
        if set(seen) != set(pools[0]):
            raise PendingPropagation('TB1 transaction not yet at hub')
        if expected is not None:
            require({k: row['signedHash'] for k, row in seen.items()} == expected, 'unexpected TB1 batch')
        if not seen:
            require(anchor is None and self.fleet(synced=True) == before, 'empty batch or changed parent')
            return None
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

        def inspect(peer):
            body = _selected_body(peer, child)
            header, meta, txs = body['header'], body['verboseData'], body['transactions']
            progress.verify_child(before, child, transactions=len(txs))
            require(header['powAlgoId'] == 8 and header['parentsByLevel'][0] == [before['sink']]
                    and meta['selectedParentHash'] == before['sink'], 'different carrier parent')
            included = meta['transactionIds'][1:]
            require(request['transactionId'] in included, 'permit transaction absent')
            for tx in txs[1:]:
                row = _transaction(tx)
                require(planned.get(row['transactionId']) == row, 'unexpected or changed TB1 carrier')
            result = dict(included=included, notIncluded=sorted(planned.keys()-set(included)), includedBlock=child['sink'],
                          matchingSyncedPeers=NODES, resendAuthorized=False)
            if receipts:
                reads = _ReceiptReads(peer)
                result['transactions'] = []
                for txid, row in planned.items():
                    receipt, state = None, 'NotIncluded'
                    if txid in included:
                        receipt = carrier.receipt(reads, before['sink'], selected['sink'], txid, row['signedHash'])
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
