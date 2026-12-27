"""Read-only checks for the paired, non-deferred G14 award (RFC 0015/0016).

The funding coin and its change are not a spendable miner payout. Compare
their actual virtual UTXOs separately from the selected accounting state.
"""
from hashlib import sha3_512

from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_trial_progress import canonical
from t13_order_watch import amount


def point_id(txid, index):
    require(digest64(txid) and uint(index) and index < 2**32, 'invalid funding outpoint')
    return f'{txid}:{index}'


def check_debit(coin, debit, kind, value, claim):
    """Derive the change ID independently of the JSON view, including zero-change spends."""
    txid, index, total = coin
    burn = kind == 'expiry'
    key, slot = ('spentTransactionId', 'spentIndex') if burn else ('sourceTransactionId', 'sourceIndex')
    field = dict(service='amountSompi', reserve='reserveSompi', expiry='burnedSompi')[kind]
    require(point_id(debit[key], debit[slot]) == point_id(txid, index)
            and 0 < amount(debit[field]) == value <= total, 'wrong debit or original funding coin')
    left = total - value
    change = debit['remainder']
    if left == 0:
        require(change is None, 'unexpected zero-value change')
        return None
    domain = f'MISAKA/MOE3/{kind}-remainder/v2'.encode('ascii')
    expected = sha3_512(domain + bytes.fromhex(txid) + index.to_bytes(4, 'big') + bytes.fromhex(claim)).hexdigest()
    require(isinstance(change, dict) and amount(change['sompi']) == left
            and point_id(change['transactionId'], change['index']) == point_id(expected, 0),
            'invalid MOE3 change')
    return expected, 0, left


def ordinary(doc):
    # These optional sections are attached only to other acceptance contracts.
    return (uint(doc['version']) and doc['version'] == 1 and doc['kind'] == 'palwMoe3Award'
            and doc['minimalReviewSettlement'] is None
            and all(key not in doc for key in ('deferredCustody', 'fundingEvidence',
                                               'currentCustodyOutput', 'workerForfeiture', 'gc2Reward')))


def allocation(doc, selected_daa):
    """Mirror AwardReceipt::check_conservation and the user view's burn representation."""
    r = doc['receipt']
    require(ordinary(doc) and isinstance(r, dict)
            and uint(selected_daa) and uint(r['deadlineDaa']), 'not an ordinary selected award')
    gross, lp, miner = (amount(r[k+'Atoms'], 128) for k in ('gross', 'lp', 'miner'))
    total, purchase, cash, panel, bft, held, unused = (
        amount(r[k+'Sompi']) for k in ('coinbase', 'purchase', 'lp', 'panel', 'bft', 'bftHeld', 'unallocated'))
    require(total > 0 and cash == total//5 and panel == bft == total//20
            and purchase + cash + panel + bft == total and gross == lp + miner,
            'unbalanced nominal award or POSITION')
    paid = r['bftPaid']
    disposition = ('noAllocation' if bft == 0 else 'allocatedToPayout' if paid
                   else 'closedHeldAtSource' if selected_daa > r['deadlineDaa'] else 'heldAtSource')
    require(type(paid) is bool and held == (0 if paid else bft)
            and r['serviceDisposition'] == disposition, 'inconsistent BFT allocation or outstanding amount')
    terminal, burn = r['marketTerminal'], doc['marketBurn']
    if terminal is None:
        require(gross == unused == 0 and burn is None, 'pending purchase already spent')
        state = 'pending'
    elif gross:
        require(digest64(terminal) and burn is None and unused == 0
                and min(lp, miner) > 0 and lp == gross * cash // purchase, 'wrong filled POSITION split')
        state = 'filled'
    else:
        require(digest64(terminal) and selected_daa > r['deadlineDaa'], 'premature market expiry')
        if burn is not None:
            require(burn['block'] == terminal and amount(burn['deadlineDaa']) == r['deadlineDaa']
                    and amount(burn['burnedSompi']) == purchase + cash and unused == 0,
                    'inconsistent burn or duplicate allocation')
            state = 'burned'
        else:
            require(unused == purchase + cash, 'unallocated market funds missing')
            state = 'unallocated'
    return state, panel + bft - held, purchase + cash


def funding_path(doc, state, service, market):
    f = doc['fundingOutput']
    claim, r = doc['claim'], doc['receipt']
    require(digest64(claim) and digest64(doc['selectedBlock']), 'invalid claim or selected block')
    coin = f['transactionId'], f['index'], amount(f['outputSompi'])
    require(coin[2] >= amount(r['coinbaseSompi']), 'award exceeds source')
    trail = {point_id(*coin[:2]): coin[2]}
    svc, reserve, burn = (doc[k] for k in ('serviceFunding','marketReserveFunding','marketBurn'))
    if f['sourcePolicy'] == 'original-v1':
        require(svc is None and reserve is None and burn is None, 'v2 debit against original funding')
        return trail, coin
    require(f['sourcePolicy'] == 'market-expiry-burn-v2' and state != 'unallocated'
            and (svc is not None) == bool(service) and (reserve is not None) == (state == 'filled'),
            'inconsistent expiry policy or missing debit')
    for kind, debit, value, field, block in (
        ('service', svc, service, 'awardBlock', r['block']),
        ('reserve', reserve, market, 'marketFillBlock', r['marketTerminal']),
        ('expiry', burn, market, 'block', r['marketTerminal']),
    ):
        if debit is None:
            continue
        require(coin and debit[field] == block and digest64(block), 'wrong debit block')
        if kind != 'expiry':
            require(debit['applied'] is (block != doc['selectedBlock']), 'wrong debit application point')
        coin = check_debit(coin, debit, kind, value, claim)
        if coin:
            label = point_id(*coin[:2])
            require(label not in trail, 'duplicate funding remainder')
            trail[label] = coin[2]
    return trail, coin


def observe(peer, point, doc, script, award_daa, *, prior=None):
    r, f = doc['receipt'], doc['fundingOutput']
    require(doc['selectedBlock'] == point['sink'] and digest64(doc['root']) and uint(award_daa)
            and award_daa <= point['daa'] and r and f, 'missing award or wrong accounting tip')
    state, service, market = allocation(doc, point['daa'])
    # The slot carries the original liability horizon. It is not the quote deadline
    # or evidence that all Court/settlement obligations were discharged.
    liability = amount(r['consumedExecSlot']['liabilityUntilDaa'])
    trail, coin = funding_path(doc, state, service, market)
    if prior is not None:
        old = prior['receipt']
        fixed = ('miner','deadlineDaa','bftAuthority','bftPaid','panelSompi','bftSompi','purchaseSompi','lpSompi',
                 'coinbaseSompi','source','work','model','block','reservation','consumedExecSlot')
        if old['marketTerminal'] is not None:
            fixed += ('marketTerminal','grossAtoms','lpAtoms','minerAtoms','unallocatedSompi')
        require(canonical([old[k] for k in fixed]) == canonical([r[k] for k in fixed])
                and canonical(f) == canonical(prior['fundingOutput']) and prior['claim'] == doc['claim']
                and prior['accounting']['awardDaa'] == award_daa, 'changed accepted award economics')
    # A v2 remainder inherits the original UTXO's acceptance height, even after a later debit.
    credited = point['daa'] if prior is None else prior['accounting']['fundingAcceptedDaa']
    require(uint(credited) and award_daa <= credited <= point['daa'], 'invalid funding acceptance DAA')
    end = r['marketTerminal']
    if end is not None:
        body = peer.call('getBlock', dict(hash=end, includeTransactions=False))['block']
        daa = body['header']['daaScore']
        require(body['verboseData']['isChainBlock'] is True and body['header']['hash'] == end
                and uint(daa) and award_daa <= daa <= point['daa']
                and (daa <= r['deadlineDaa']) == (state == 'filled'), 'market terminal outside signed window')
    answers = peer.call('getPalwAcceptanceReads', dict(reserveBlocks=[], outpoints=sorted(trail)))
    items = answers['outpoints']
    require(answers['available'] is True and answers['sink'] == point['sink']
            and uint(answers['virtualDaa']) and answers['virtualDaa'] == point['virtual']
            and len(items) == len(trail) and {item['outpoint'] for item in items} == trail.keys(),
            'incomplete award UTXOs or stale tip')
    for item in items:
        left = bool(coin and item['outpoint'] == point_id(*coin[:2]))
        require(item['present'] is left, 'missing or duplicated funding balance')
        if left:
            require(uint(item['blockDaaScore']) and item['blockDaaScore'] == credited, 'wrong funding acceptance DAA')
            require(item['isCoinbase'] is True and uint(item['amount']) and item['amount'] == coin[2]
                    and uint(item['scriptVersion']) and item['scriptVersion'] == 0 and item['scriptHex'] == script.hex(),
                    'different award amount or change destination')
    frontier = peer.call('getPalwSettlement', dict(daaScore=award_daa))
    require(frontier['available'] is True and uint(frontier['sinkDaa']) and frontier['sinkDaa'] == point['daa']
            and uint(frontier['daaScore']) and frontier['daaScore'] == award_daa
            and type(frontier['settled']) is bool, 'unavailable or stale settlement observation')
    return dict(awardDaa=award_daa, fundingAcceptedDaa=credited, liabilityUntilDaa=liability,
                selected=point['sink'], root=doc['root'], market=state,
                marketBurn=doc['marketBurn'], serviceFunding=doc['serviceFunding'],
                marketReserveFunding=doc['marketReserveFunding'], receipt=r, fundingOutput=f,
                outputs=sorted(items, key=lambda x:x['outpoint']), frontier=frontier,
                payoutVerified=False, settlementVerified=False)


def before_award(doc, claim, point):
    """Capture an explicit empty accounting record. Missing RPC rows are not negative evidence."""
    require(digest64(claim) and digest64(point['sink']) and doc['claim'] == claim
            and doc['selectedBlock'] == point['sink'] and digest64(doc['root'])
            and ordinary(doc)
            and all(doc[key] is None for key in ('receipt','fundingOutput',
                                                 'serviceFunding','marketReserveFunding','marketBurn')),
            'not the same unawarded claim')
    return dict(claim=claim, selected=point['sink'], root=doc['root'], receiptPresent=False,
                fundingPresent=False, settlementVerified=False)


def final_cut(fleet, point, claim):
    from testnet12_tb1_trial_progress import decode

    def read(peer):
        reply = peer.call('getPalwFenceSchedule', dict(view='moe3-award',key=claim))
        require(reply['available'] is True and reply['found'] is True and uint(reply['nowDaa'])
                and reply['nowDaa'] == max(point['virtual'], point['daa']+1), 'missing pre-award view')
        return before_award(decode(reply['viewJson'].encode()), claim, point)

    ids = list(fleet.ids)
    require(len(set(ids)) == len(ids) == 8 and fleet.fleet(synced=True) == point
            and list(fleet.epochs) == [0]*8, 'unconfirmed Final tip')
    rows = fleet._all(read)
    require(len(rows) == 8 and len(set(map(canonical,rows))) == 1 and fleet.fleet(synced=True) == point
            and list(fleet.ids) == ids and list(fleet.epochs) == [0]*8, 'different Final accounting observations')
    return dict(rows[0], observers=ids, genesis=fleet.after['genesis'])
