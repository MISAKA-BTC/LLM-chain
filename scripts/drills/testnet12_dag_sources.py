"""Read-only source attribution for GC2 merges. The ledger owns admission and credit."""
import hashlib
import json

from testnet12_dag_parallel import digest, require, rows


def source_groups(read, step, ids, record):
    """Align a V1 receipt and V2 origins with the complete, ordered body groups."""
    dest = step['block']
    require(record['chainBlockHeader']['hash'] == dest, 'different accepting header')
    sources = [step['securityParent'], *step['merged']]
    require(len(set(sources)) == len(sources) and dest not in sources, 'duplicate or circular source')
    members = {digest(block): [] for block in sources}
    entries = rows(record['acceptedTransactions'], 65536)
    require(ids and len(ids) == len(entries) == len(set(ids)), 'empty, truncated or repeated acceptance')
    owners = {}
    for txid, tx in zip(ids, entries, strict=True):
        info = tx['verboseData']
        block = info['blockHash']
        require(block in members and digest(info['transactionId']) == txid, 'foreign origin or different V1 order')
        members[block].append(txid)
        owners[txid] = (block, digest(info['hash']))
    require([t for group in members.values() for t in group] == ids, 'out-of-order acceptance groups')
    evidence = []
    for block, expected in members.items():
        # Even a group with no accepted transaction must be explicitly represented.
        hits = []
        if expected:
            body = read(block)['transactions']
            for index, tx in enumerate(body):
                info = tx['verboseData']
                txid = info['transactionId']
                owner = owners.get(txid)
                if owner is None or owner[0] != block:
                    continue
                require(info['blockHash'] == block and info['hash'] == owner[1],
                        'source body differs from accepted transaction')
                hits.append((index, txid, info['hash']))
        require([item[1] for item in hits] == expected, 'source body order or membership differs')
        if block == sources[0]:
            require(hits and hits[0][0] == 0, 'missing execution parent coinbase')
        else:
            require(not hits or hits[0][0] > 0, 'accepted side coinbase')
        evidence.append(dict(block=block, count=len(hits), entries=hits))
    return evidence, owners


def merge_sources(rpc, steps, receipts, read, owners):
    """Request V2 only at merges. Retain the current RPC page and compact per-merge digests."""
    report = dict(merges=0, sideGroups=0, emptySideGroups=0, acceptedSideTransactions=0)
    summary = hashlib.sha256()
    page = {}
    retained = 0
    for i, step in enumerate(steps):
        if not step['merged']:
            continue
        dest = step['block']
        if dest not in page:
            reply = rpc.call('getVirtualChainFromBlockV2', dict(startHash=step['securityParent'],
                             dataVerbosityLevel='Low', minConfirmationCount=0))
            added = rows(reply['addedChainBlockHashes'], 65536)
            data = rows(reply['chainBlockAcceptedTransactions'], 65536)
            require(reply['removedChainBlockHashes'] == [] and added and len(added) == len(data),
                    'removed or incomplete V2 acceptance page')
            page = {}
            for j, (block, entry) in enumerate(zip(added, data, strict=True), i):
                if j >= len(steps):
                    break
                require(block == steps[j]['block'] == entry['chainBlockHeader']['hash'],
                        'V2 acceptance branch differs')
                if steps[j]['merged']:
                    page[block] = entry
        retained += len(receipts[dest])
        require(retained <= 8192, 'merge receipt window exceeds observation bound')
        groups, origins = source_groups(read, step, receipts[dest], page.pop(dest))
        require(dest not in owners, 'duplicate accepting block')
        owners[dest] = origins
        summary.update(bytes.fromhex(digest(dest)))
        summary.update(hashlib.sha256(json.dumps(groups, sort_keys=True).encode()).digest())
        report['merges'] += 1
        report['sideGroups'] += len(groups)-1
        report['emptySideGroups'] += sum(not g['count'] for g in groups[1:])
        report['acceptedSideTransactions'] += sum(g['count'] for g in groups[1:])
    return dict(**report, sourceSha256=summary.hexdigest() if report['merges'] else None)
