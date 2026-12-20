"""Read a selected prefix on a running isolated TB1 peer, without advancing its clock."""
import testnet12_selected_carrier as carrier
from testnet12_tb1_continuous_audit import Selected, digest, require, tb


def _check_peer(peer, installed):
    status = peer.call('getPalwNodeStatus', {})
    info = peer.call('getInfo', {})
    require(info['isSynced'] is True and info['p2pId'] and status['importSessionAvailable'] is True
            and status['pruningImportStable'] is True
            and status['genesisHash'] == installed['genesis']
            and status['consensusParamsId'] == installed['consensusParamsId']
            and status['consensusScheduleId'] == installed['consensusScheduleId'],
            'wrong isolated peer or unstable import')
    return info['p2pId'], tb.uint(status['importSessionEpoch'])


def _read(peer, key):
    block = peer.call('getBlock', dict(hash=key, includeTransactions=True))['block']
    meta = block['verboseData']
    require(meta['isChainBlock'] is True and block['header']['hash'] == meta['hash'] == key,
            'block no longer selected')
    # The RPC difficulty approximation is not part of the header. Keep all integer fields.
    meta.pop('difficulty', None)
    txs = block['transactions']
    require(txs and txs[0]['subnetworkId'] == '01' + '00'*19 and meta['transactionIds'] == [tx['verboseData']['transactionId'] for tx in txs],
            'different transaction list')
    coinbase = txs[0]['verboseData']
    require(carrier.verify_body(block, key, coinbase['transactionId'], coinbase['hash']),
            'invalid selected body')
    return block


def read_prefix(peer, installed, start, through, *, page_limit=64):
    """Return a historical prefix, never a claim that the target is still the live tip."""
    require(installed['network'] == 'devnet-1' and installed['build']['privateIntegrationConfig'] is True
            and installed['genesis'] != tb.GENESIS and start != through, 'expected private history')
    digest(start)
    digest(through)
    identity = _check_peer(peer, installed)
    cursor = start
    blocks, groups, seen = [_read(peer, start)], [], {start}
    for _ in range(page_limit):
        page = peer.call('getVirtualChainFromBlock', dict(startHash=cursor, includeAcceptedTransactionIds=True,
                                                         minConfirmationCount=None))
        added, accepts = page['addedChainBlockHashes'], page['acceptedTransactionIds']
        require(page['removedChainBlockHashes'] == [] and added and len(added) == len(accepts),
                'reorg or incomplete acceptance page')
        for key, group in zip(added, accepts, strict=True):
            require(digest(key) not in seen and group['acceptingBlockHash'] == key,
                    'repeated block or mismatched acceptance')
            block = _read(peer, key)
            require(block['verboseData']['selectedParentHash'] == cursor and
                    carrier.chained(blocks[-1]['header']['acceptedIdMerkleRoot'], group['acceptedTransactionIds'])
                    == block['header']['acceptedIdMerkleRoot'], 'broken selected receipt chain')
            groups.append(group)
            blocks.append(block)
            seen.add(key)
            cursor = key
            if cursor == through:
                ledger = dict(blocks=blocks, acceptedTransactionIds=groups)
                Selected(ledger)
                require(_read(peer, through) == block and _check_peer(peer, installed) == identity,
                        'changed observer or target')
                return identity[0], ledger
    raise ValueError('selected prefix exceeds page limit')
