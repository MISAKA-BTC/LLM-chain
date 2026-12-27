"""Native history and process-local measurements for the interrupted IBD drill."""
from hashlib import sha256
import re
import time

from testnet12_tb1_fork_fleet import delta
from testnet12_tb1_restore_fleet import canonical, require

COUNTERS = {
    'consensusMetrics': ('nodeHeadersProcessedCount','nodeBodiesProcessedCount',
                         'nodeTransactionsProcessedCount','nodeChainBlocksProcessedCount','nodeMassProcessedCount'),
    'processMetrics': ('diskIoReadBytes','diskIoWriteBytes'),
    'bandwidthMetrics': ('p2pBytesRx','p2pBytesTx'),
}


def metrics(peer, pid):
    start = time.monotonic_ns()
    raw = peer.call('getMetrics', dict(processMetrics=True, connectionMetrics=False, bandwidthMetrics=True,
                                       consensusMetrics=True, storageMetrics=False, customMetrics=False))
    values = {k: raw[g][k] for g, keys in COUNTERS.items() for k in keys}
    require(all(type(v) is int and v >= 0 for v in values.values()), 'invalid native counter')
    return dict(start=start, end=time.monotonic_ns(), pid=pid, counters=values,
                rss=raw['processMetrics']['residentSetSize'], cpu=raw['processMetrics']['cpuUsage'])


def summary(rows):
    require(len(rows) >= 2, 'missing process samples')
    for a, b in zip(rows, rows[1:]):
        require(a['pid'] == b['pid'] and a['start'] <= a['end'] < b['start'] <= b['end'], 'mixed epochs')
        require(a['counters'].keys() == b['counters'].keys()
                and all(a['counters'][k] <= v for k,v in b['counters'].items()), 'counter reset')
    diff = {k: v-rows[0]['counters'][k] for k,v in rows[-1]['counters'].items()}
    elapsed = (rows[-1]['end']-rows[0]['start'])/1e9
    native = {}
    if any('os' in r for r in rows):
        require(all('os' in r and r['os']['epoch']==rows[0]['os']['epoch'] for r in rows), 'OS process changed')
        for key in ('cpuNs','diskRead','diskWrite'):
            require(all(a['os'][key]<=b['os'][key] for a,b in zip(rows,rows[1:])), 'OS counter reset')
            native[key] = rows[-1]['os'][key]-rows[0]['os'][key]
        native['maxRSS'] = max(r['os']['rss'] for r in rows)
    return dict(native=native,pid=rows[0]['pid'], samples=len(rows), seconds=elapsed, delta=diff,
                maxGapNs=max(b['start']-a['end'] for a,b in zip(rows,rows[1:])),
                sampledMaxRSS=max(x['rss'] for x in rows), sampledMaxCPU=max(x['cpu'] for x in rows),
                bodiesPerObservedSecond=diff['nodeBodiesProcessedCount']/elapsed)


def history(peer, genesis, target):
    """Do not silently compare just the first page or derive block counts from DAA."""
    chain, accepted, seen = [], [], {genesis}
    here = genesis
    while here != target:
        page = delta(peer, here)
        add = page['addedChainBlockHashes']
        records = page['acceptedTransactionIds']
        require(not page['removedChainBlockHashes'] and add and not seen.intersection(add)
                and len(set(add)) == len(add) and [r['acceptingBlockHash'] for r in records] == add
                and (target not in add or target == add[-1]), 'unexpected selected history')
        chain.extend(add)
        accepted.extend(records)
        seen.update(add)
        here = add[-1]
    return dict(hashes=chain, accepted=accepted)


def body(peer, block_hash):
    b = peer.call('getBlock', dict(hash=block_hash, includeTransactions=True))['block']
    v = b['verboseData']
    txs = b['transactions']
    require(b['header']['hash'] == v['hash'] == block_hash and type(v['isHeaderOnly']) is bool,
            'wrong header')
    require(v['isHeaderOnly'] == (not txs)
            and [tx['verboseData']['transactionId'] for tx in txs] == v['transactionIds'], 'wrong body index')
    if not txs:
        return None
    txs = [{k:v for k,v in tx.items() if k!='verboseData'} for tx in txs]
    return sha256(canonical([b['header'], txs])).hexdigest()


def result(first_log, final_log, total, retained, processed):
    def counts(log):
        return [int(v) for v in re.findall(r'IBD: (\d+) missing block bodies to sync from peer ', log)]
    def completed(log):
        return len(re.findall(r'IBD with peer [^\n]+ completed successfully', log))
    require(counts(final_log) == [total-retained] and completed(final_log)==1
            and processed == total-retained, 'replay work differs from missing bodies')
    if first_log is not None:
        require(counts(first_log)==[total] and not completed(first_log)
                and 0 < retained < total, 'no interrupted import')
    else:
        require(retained==0, 'nonempty control')
    return dict(total=total, retained=retained, imported=processed, completed=True)


def usage(darwin, pid, exe, published):
    record = darwin.read(dict(pid=pid,executable=str(exe)),published)
    return dict(epoch=record.proc_start_abstime,rss=record.resident_size,
                cpuNs=darwin.base.ns(record.user_time+record.system_time),
                diskRead=record.diskio_bytesread,diskWrite=record.diskio_byteswritten)


def resolution_result(first, last, total, interrupt, reopened, stats):
    """All bodies durable; selected history unfinished until the new process."""
    at_open = reopened['metrics']['counters']
    require(interrupt['bodies']==total and 0<interrupt['applied']<total
            and re.findall(r'IBD: (\d+) missing block bodies to sync from peer ',first)==[str(total)]
            and 'virtual resolution was not completed' in first and 'completed successfully' not in first,
            'not interrupted in virtual resolution')
    require('Consensus startup: re-evaluating persisted body tips' in last
            and 'missing block bodies to sync' not in last
            and not reopened['missing'] and len(reopened['retained'])==total
            and at_open['nodeChainBlocksProcessedCount']>0 and at_open['nodeBodiesProcessedCount']==0
            and at_open['p2pBytesRx']==0 and at_open['p2pBytesTx']==0
            and stats['delta']['nodeBodiesProcessedCount']==0, 'offline virtual recovery not established')
    return dict(total=total, retained=total, imported=0, offlineApplied=at_open['nodeChainBlocksProcessedCount'],
                completed=True)
