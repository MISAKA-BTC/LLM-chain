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


def signed_record(tx):
    """Recreate the holder's Borsh Transaction (including witnesses, mass and cached ID)."""
    from hashlib import blake2b
    number, raw = carrier.number, carrier.raw

    def vec(data):
        return number(len(data), 4) + data

    require(len(tx['inputs']) == len(tx['outputs']) == 1, 'expected one native input and one change')
    entry, output = tx['inputs'][0], tx['outputs'][0]
    key = entry['previousOutpoint']
    script = raw(output['scriptPublicKey'])
    tid = carrier.transaction_hash(tx, identifier=True)
    require(len(script) >= 2 and tid == tx['verboseData']['transactionId']
            and carrier.transaction_hash(tx) == tx['verboseData']['hash'], 'different transaction witness or ID')
    body = (number(tx['version'], 2) + number(1, 4) + raw(key['transactionId'], 64) + number(key['index'], 4)
            + vec(raw(entry['signatureScript'])) + number(entry['sequence']) + number(entry['sigOpCount'], 1)
            + number(1, 4) + number(output['value']) + script[:2][::-1] + vec(script[2:])
            + number(tx['lockTime']) + raw(tx['subnetworkId'], 20) + number(tx['gas']) + vec(raw(tx['payload']))
            + number(tx['mass']) + raw(tid, 64))
    return blake2b(body).digest() + body


class SelectedPayments:
    """Diagnostic only. A captured prefix and pinned address index cannot authorize reuse."""
    def __init__(self, installed, chain, sink, originals):
        require(installed['network'] == 'devnet-1' and installed['build']['privateIntegrationConfig'] is True
                and installed['genesis'] != tb.GENESIS and next(iter(chain.blocks)) == installed['genesis']
                and next(reversed(chain.blocks)) == sink, 'wrong isolated ledger or balance point')
        # Selected indexes do not include inputs of unobserved merge bodies.
        known = set(chain.transactions) | {b['verboseData']['transactionIds'][0] for b in chain.blocks.values()}
        require(chain.accepted.keys() <= known, 'unobserved accepted body')
        self.chain = chain
        self.originals = dict(originals)
        self.waiting = 0

    def check(self, action, source, tip, amount, script, change):
        chain = self.chain
        tid, index = source[0].hex(), source[1]
        cut = chain.blue(tip.hex())
        require(tid in chain.transactions and tid in chain.accepted, 'missing selected source')
        key, tx = chain.transactions[tid]
        require(chain.blue(key) <= cut and index < len(tx['outputs']), 'source after reservation')
        output = tx['outputs'][index]
        require(output['value'] == amount and output['scriptPublicKey'] == script, 'different selected source')
        accepted = chain.blue(chain.accepted[tid])
        if change is None:
            require(accepted <= cut and (tid, index) not in chain.spent and action not in self.originals,
                    'unresolved input not confirmed and unspent')
            return
        dest, slot, value = change[:3]
        payment = dest.hex()
        owner, _ = chain.carrier(payment)
        paid = chain.transactions[payment][1]
        require(chain.spent.get((tid, index)) == payment and cut < chain.blue(owner) < chain.blue(chain.accepted[payment])
                and accepted <= chain.blue(owner) and slot == 0 and paid['outputs'][0]['value'] == value
                and paid['outputs'][0]['scriptPublicKey'] == script
                and self.originals.pop(action, None) == signed_record(paid), 'different signed payment or acceptance order')
        # The native holder can see a virtual coin before the selected child
        # commits its acceptance. Do not claim a pre-reservation receipt here.
        self.waiting += int(accepted > cut)

    def finish(self):
        require(not self.originals, 'unmatched signed record')
        return dict(acceptedAfterReservation=self.waiting, diagnosticOnly=True)
