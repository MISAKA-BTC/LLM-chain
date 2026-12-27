"""Read-only accounting for a selected, single-parent TB1 role history.

Use only after the trial handover audit and original input checks. The
initial set includes the inactive coins too. Confirm every live outpoint,
every spent input and every subsequent change output on each observer.
"""
from hashlib import sha256

from testnet12_mad2_payments import canonical
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_trial_progress import outpoint


def fee_ledger(coins, chain, expected_fees, through):
    """Walk *accepted* payments up to a retained child, never a sender's intent."""
    require(uint(through) and uint(expected_fees), 'invalid checkpoint or fees')
    ledger = {}
    for row in coins:
        label = outpoint(row['outpoint'])
        entry = row['utxoEntry']
        require(label not in ledger and uint(entry['amount']) and entry['amount'] > 0
                and uint(entry['blockDaaScore']) and type(entry['isCoinbase']) is bool,
                'invalid initial UTXO inventory')
        ledger[label] = dict(entry)
    initial = sum(row['amount'] for row in ledger.values())
    amounts = [0]*8
    counts = [0]*8
    changes = set()
    reused = 0
    for tid, (block, tx) in chain.transactions.items():
        child = chain.accepted[tid]
        if chain.blue(child) > through:
            continue
        row = chain.rows[tid]
        source, = row['inputs']
        output, = tx['outputs']
        txin, = tx['inputs']
        label = tid+':0'
        require(digest64(tid) and label not in ledger and row['transactionId'] == tid
                and source == outpoint(txin['previousOutpoint']) and ledger.get(source)
                and uint(row['bond']) and row['bond'] < 8 and chain.blue(block) < chain.blue(child),
                'missing, repeated or unconfirmed role input')
        entry = ledger[source]
        value = output['value']
        fee = row['fee']
        require(not entry['isCoinbase'] and uint(fee) and fee > 0 and uint(value) and value > 0
                and entry['amount'] == value+fee and output['scriptPublicKey'] == entry['scriptPublicKey'],
                'different fee, amount or change recipient')
        if source in changes:
            require(chain.blue(chain.accepted[source.split(':')[0]]) < chain.blue(block),
                    'spent change before separate confirmation')
            reused += 1
        changes.add(label)
        ledger[source] = None
        ledger[label] = dict(entry, amount=value, blockDaaScore=chain.daa(child))
        amounts[row['bond']] += fee
        counts[row['bond']] += 1
    remaining = sum(row['amount'] for row in ledger.values() if row is not None)
    require(initial-remaining == sum(amounts) == expected_fees and coins, 'unreconciled role balances')
    return ledger, dict(inputs=len(coins), outpoints=len(ledger), spent=sum(counts), feesSompi=sum(amounts),
                        initialSompi=initial, remainingSompi=remaining, fees=amounts, counts=counts,
                        confirmedChangeUses=reused)


def read_coins(peer, tip, ledger):
    labels = sorted(ledger)
    require(labels and digest64(tip['sink']) and uint(tip['virtual']), 'empty or unstamped role inventory')
    observed = []
    for offset in range(0, len(labels), 64):
        batch = labels[offset:offset+64]
        reply = peer.call('getPalwAcceptanceReads', dict(reserveBlocks=[], outpoints=batch))
        require(reply['available'] is True and reply['sink'] == tip['sink']
                and uint(reply['virtualDaa']) and reply['virtualDaa'] == tip['virtual']
                and [r['outpoint'] for r in reply['outpoints']] == batch, 'unstable or incomplete UTXO observation')
        for row in reply['outpoints']:
            expected = ledger[row['outpoint']]
            require(row['present'] is (expected is not None), 'unexpected spent or live role output')
            if expected is not None:
                require(uint(row['amount']) and row['amount'] == expected['amount']
                        and row['isCoinbase'] is expected['isCoinbase'] and uint(row['blockDaaScore'])
                        and row['blockDaaScore'] == expected['blockDaaScore']
                        and uint(row['scriptVersion']) and row['scriptVersion'] < 65536
                        and f"{row['scriptVersion']:04x}"+row['scriptHex'] == expected['scriptPublicKey'],
                        'wrong role amount, script, coinbase flag or accepting DAA')
            observed.append(row)
    return observed


def isolated_prefix(reference, offline, retain, opening, stopped_epoch, *, resolution):
    """A graceful shutdown can persist more bodies than the last live sample."""
    count = len(retain)
    total = len(reference['hashes'])
    rows = opening['counters']
    require(type(resolution) is bool and 0 < count <= total and (count == total) == resolution
            and len(reference['accepted']) == total and len(set(reference['hashes'])) == total
            and offline['hashes'] == reference['hashes'][:count]
            and offline['accepted'] == reference['accepted'][:count]
            and [r['acceptingBlockHash'] for r in offline['accepted']] == offline['hashes']
            and [h for h, _ in retain] == offline['hashes']
            and all(isinstance(value, str) and len(value) == 64 and bytes.fromhex(value).hex() == value
                    for _, value in retain), 'not a continuous retained selection')
    require(opening['os']['epoch'] != stopped_epoch and all(uint(rows[key]) and rows[key] == 0
            for key in ('nodeBodiesProcessedCount', 'p2pBytesRx', 'p2pBytesTx')),
            'network or import activity before local recovery')
    applied = rows['nodeChainBlocksProcessedCount']
    require(uint(applied) and applied <= count and (not resolution or applied > 0), 'no offline resolution')
    return dict(retained=count, missing=total-count, localApplied=applied,
                prefixSHA256=sha256(canonical(retain)).hexdigest())


def check_acceptance(history, chain):
    """Match each archived payment once, at its accepting child on the linear path."""
    hashes = history['hashes']
    index = {h: i for i, h in enumerate(hashes)}
    require(len(index) == len(hashes) and hashes and chain.transactions
            and [r['acceptingBlockHash'] for r in history['accepted']] == hashes,
            'ambiguous selected history')
    seen = set()
    for i, group in enumerate(history['accepted']):
        for tid in group['acceptedTransactionIds']:
            if tid not in chain.transactions:
                continue
            block, _ = chain.transactions[tid]
            require(tid not in seen and i > 0 and index.get(block) == i-1
                    and group['acceptingBlockHash'] == chain.accepted[tid],
                    'wrong or repeated role acceptance')
            seen.add(tid)
    require(seen == chain.transactions.keys(), 'missing role acceptance')
    return len(seen)
