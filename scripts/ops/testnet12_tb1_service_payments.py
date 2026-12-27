"""Read selected G14 service payments at a fixed private tip (RFC 0015/0016).

The header commits its parent's queue. The scheduled batch pays up to
eight entries in byte order, before new credits at this block. A second
award to the same payload can share a single output with the first one.
"""
from hashlib import blake2b, sha3_512

from paid_devnet_resume import read_committed_court_rows
from protected_claim_observation import chain_read
from testnet12_reopen_claims import parent_opening
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_trial_fleet import verify_selected_body
from testnet12_tb1_trial_progress import block, carrier, decode, LIFECYCLE
from t13_order_watch import amount


def selected(peer, key, *, body=False):
    require(digest64(key), 'missing selected payment block')
    data = block(peer, key, body)
    h, v = data['header'], data['verboseData']
    require(h['hash'] == v['hash'] == key and v['isChainBlock'] is True
            and uint(h['daaScore']) and uint(h['blueScore']), 'service block outside selected history')
    if body:
        verify_selected_body(data, dict(sink=key, daa=h['daaScore'], blue=h['blueScore'], timestamp=h['timestamp']))
    return data


def panel_direction(award, execute, approval):
    """Read the direction signed at EXEC for the one actor who actually approved."""
    def tagged(body, key, tag):
        require(body['header']['hash'] == key, 'wrong direction block')
        return [carrier.raw(tx['payload']) for tx in body['transactions'][1:]
                if tx['subnetworkId'] == LIFECYCLE and tx['payload'].startswith(tag.hex())]

    lot, = tagged(approval, award['g14'], b'G14LOT01')
    replay, = tagged(approval, award['g14'], b'TB1RPL01')
    actor = sha3_512(b'MISAKA/private/TB1/PANEL/actor/v1'+replay[8:2600]).digest()
    bond = lot[584:652]
    require(len(lot)==12522 and len(replay)==7227 and any(replay[2600:])
            and lot[136:200].hex()==award['claim'] and lot[200:264].hex()==award['original']
            and lot[520:584]==actor and lot[676:3268]==replay[8:2600]
            and any(lot[-9254:-4627]) and any(lot[-4627:]), 'wrong G14 duty or approval')
    directions = tagged(execute, award['exec'], b'TB1PAY01')
    require(len(directions)==3 and len({p[8:2600] for p in directions})==3
            and len({p[2600:2668] for p in directions})==3
            and all(len(p)==11986 and any(p[-9254:-4627]) and any(p[-4627:]) for p in directions),
            'missing or repeated EXEC payment direction')
    payee, = (p for p in directions if p[8:2600]==replay[8:2600])
    label = bond[:64].hex()+':'+str(int.from_bytes(bond[64:], 'little'))
    require(payee[2600:2668]==bond and award['receipt']['miner']!=label, 'wrong Panel bond or self-payment')
    return dict(actor=actor.hex(), bond=label, payload=payee[2668:2732].hex())


def bft_plan(award, source_rows, award_rows):
    """Open the original service period at source, including any BMR1 binding at issue."""
    r = award['receipt']
    prefix = b'BMR1/QF1/1/'
    binding = award_rows.get(prefix+b'\x0f'+bytes.fromhex(award['claim']))
    if binding is None:
        policy = None
        period = amount(award['fundingOutput']['sourceDaa'])//64
        key = b'MOE3f'+period.to_bytes(8,'big')
    else:
        require(len(binding)==72, 'invalid service period binding')
        policy = binding[:64].hex()
        period = int.from_bytes(binding[64:], 'little')
        key = prefix+b'\x0a'+binding[:64]+period.to_bytes(8,'big')
    data = source_rows.get(key)
    require(r['bftPaid'] is (data is not None), 'selected BFT plan differs from allocation')
    seats = []
    if data is not None:
        n = int.from_bytes(data[136:140], 'little')
        require(1<=n<=64 and len(data)==140+64*n and data[:64].hex()==r['bftAuthority']
                and digest64(r['bftAuthority']) and int.from_bytes(data[128:136],'little')==period,
                'different original authority or malformed service plan')
        base, remainder = divmod(amount(r['bftSompi']),n)
        for i in range(n):
            payee = data[140+i*64:204+i*64].hex()
            require(digest64(payee),'empty BFT beneficiary')
            seats.append(dict(payload=payee,sompi=base+int(i<remainder)))
    else:
        require(r['bftHeldSompi']==r['bftSompi'], 'missing held BFT share')
    return dict(period=period, policy=policy, bft=seats, bftHeldSompi=amount(r['bftHeldSompi']))


def service_plan(award, source_rows, award_rows, panel):
    return dict(bft_plan(award, source_rows, award_rows),
                panel=dict(panel, sompi=amount(award['receipt']['panelSompi'])))


def queue(peer, header):
    root, rows = parent_opening(peer, dict(block=header['hash'],palwCommitment=header['palwStateRoot']),
                                'pending-payouts-v32')
    require(len(rows)<=1024 and list(rows)==sorted(rows), 'oversize or reordered payout queue')
    result = {}
    for k, raw in rows.items():
        value = int.from_bytes(raw[64:],'little')
        require(len(raw)==72 and value>0, 'invalid native payout row')
        result[k] = raw[:64].hex(), value
    return root, result


def payout_key(payload):
    raw = blake2b(bytes.fromhex(payload), key=b'misaka-palw/state-v2/panel-payout/v1').digest()
    return b'\xfe'+raw[1:]


def credits(plan, before, after):
    """Do not assign pre-existing pooled balances to the current award."""
    totals = {}
    for share in [plan['panel'], *plan['bft']]:
        if share['sompi']:
            payee = share['payload']
            totals[payee] = totals.get(payee,0)+share['sompi']
    carry = dict(list(before.items())[8:])
    result = {}
    for payee, due in totals.items():
        k = payout_key(payee)
        prior, old = carry.get(k,(payee,0))
        require(prior==payee and k not in result and after.get(k)==(payee,old+due),
                'missing, redirected or ambiguous service credit')
        result[k] = dict(payload=payee, creditSompi=due, carriedSompi=old)
    return result


def batch_index(coin, rows):
    expected = [('000076c440'+payload+'88a6', value) for payload,value in list(rows.values())[:8]]
    outputs = [(out['scriptPublicKey'],out['value']) for out in coin['outputs']]
    starts = [end-len(expected) for end in (len(outputs),len(outputs)-1)
              if end>=len(expected) and outputs[end-len(expected):end]==expected]
    require(expected and len(starts)==1, 'missing or ambiguous scheduled payout batch')
    return starts[0]


def coverage(peer, point, accepting):
    """A positive DAA result alone does not identify an equal-DAA child."""
    daa, blue = accepting['daaScore'], accepting['blueScore']
    reply = peer.call('getPalwSettlement',dict(daaScore=daa))
    require(reply['available'] is True and uint(reply['daaScore']) and reply['daaScore']==daa
            and uint(reply['sinkDaa']) and reply['sinkDaa']==point['daa'] and type(reply['settled']) is bool,
            'stale service settlement cut')
    retired = reply.get('dnsRetiredAt')
    safe = None
    if retired is None:
        require(reply.get('nativeSettlement') is None, 'missing native settlement retirement')
        require(uint(reply['safeFrontierBlueScore']) and uint(reply['safeFrontierDaa']), 'missing service frontier')
        covered = reply['settled'] and reply['safeFrontierBlueScore']>=blue and reply['safeFrontierDaa']>=daa
    else:
        snapshot = reply['nativeSettlement']
        require(uint(retired) and retired<=point['daa'] and isinstance(snapshot,dict)
                and snapshot['generation']==point['sink']
                and uint(snapshot['retirementDaa']) and snapshot['retirementDaa']==retired
                and digest64(snapshot['policyId']), 'wrong settlement generation or retirement')
        if snapshot['safe'] is not None:
            safe = selected(peer,snapshot['safe'])['header']
        if safe:
            require(safe['daaScore']<=point['daa'] and safe['blueScore']<=point['blue'], 'safe block past selected tip')
        covered = bool(safe and safe['daaScore']>daa)
        require(reply['settled'] is covered, 'native safe block differs from service settlement')
        if covered:
            require(safe['blueScore']>blue, 'native safe block precedes acceptance')
    return dict(acceptingBlock=accepting['hash'], acceptingBlue=blue, acceptingDaa=daa,
                covered=covered, safeDaa=safe['daaScore'] if safe else None, frontier=reply)


def read_outputs(peer, point, coins):
    keys = sorted(coins)
    for i in range(0,len(keys),64):
        batch = keys[i:i+64]
        reply = peer.call('getPalwAcceptanceReads',dict(reserveBlocks=[],outpoints=batch))
        require(reply['available'] is True and reply['sink']==point['sink']
                and uint(reply['virtualDaa']) and reply['virtualDaa']==point['virtual']
                and [row['outpoint'] for row in reply['outpoints']]==batch, 'moved or incomplete service UTXOs')
        for row in reply['outpoints']:
            coin = coins[row['outpoint']]
            require(type(row['present']) is bool, 'unknown service output state')
            if row['present']:
                require(row['isCoinbase'] is True and uint(row['amount']) and row['amount']==coin['value']
                        and uint(row['blockDaaScore']) and row['blockDaaScore']==coin['acceptingDaa']
                        and uint(row['scriptVersion']) and row['scriptVersion']==0
                        and row['scriptHex']=='76c440'+coin['payload']+'88a6', 'wrong service UTXO')
            # Absence may mean a subsequent spend. Never certify it as received or reinvested.
            coin['utxo'] = row


def payments(peer, point, award):
    """Called between the paired supervisor's synchronized eight-node tip checks."""
    r = award['receipt']
    start = r['block']
    path = chain_read(peer,start,4096,tip=point['sink'])
    blocks, groups = path['addedChainBlockHashes'], path['acceptedTransactionIds']
    require(blocks and blocks[0]==award['acceptingBlock'] and len(groups)==len(blocks)
            and [g['acceptingBlockHash'] for g in groups]==blocks, 'wrong service payment chain')
    panel = panel_direction(award,selected(peer,award['exec'],body=True),selected(peer,award['g14'],body=True))
    body = selected(peer,start,body=True)
    source = selected(peer,r['source'])['header']
    require(body['verboseData']['selectedParentHash']==r['source']
            and source['daaScore']==amount(award['fundingOutput']['sourceDaa']), 'award service source changed')
    header = body['header']
    def court(h):
        return read_committed_court_rows(peer,dict(block=h['hash'],parentStateRoot=h['palwStateRoot']))
    root, rows = queue(peer,header)
    plan, pending, coins, batches, openings = None, {}, {}, [], []
    for i,(key,group) in enumerate(zip(blocks,groups,strict=True)):
        child = selected(peer,key,body=True)
        h = child['header']
        ids = group['acceptedTransactionIds']
        require(child['verboseData']['selectedParentHash']==header['hash']
                and h['blueScore']>header['blueScore'] and h['daaScore']>=header['daaScore']
                and len(ids)==len(set(ids)) and set(ids)==set(body['verboseData']['transactionIds'])
                and carrier.chained(header['acceptedIdMerkleRoot'],ids)==h['acceptedIdMerkleRoot'],
                'broken service payment acceptance')
        if i==1:
            require(h['palwStateRoot']==award['root'], 'payment child differs from retained award state')
        after_root, after = queue(peer,h)
        openings.append(dict(block=header['hash'],before=root,after=after_root,
                             accepting=key,acceptedRoot=h['acceptedIdMerkleRoot']))
        scheduled = list(rows)[:8]
        if not i:
            plan = service_plan(award,court(header),court(h),panel)
            if scheduled:
                batch_index(body['transactions'][0],rows)
            pending = credits(plan,rows,after)
        else:
            due = pending.keys() & set(scheduled)
            if due:
                coin = body['transactions'][0]
                first = batch_index(coin,rows)
                batch = coverage(peer,point,h)
                batches.append(dict(batch,block=header['hash'],firstOutput=first))
                for k in sorted(due):
                    index = first+scheduled.index(k)
                    label = coin['verboseData']['transactionId']+':'+str(index)
                    credit = pending.pop(k)
                    require(label not in coins, 'duplicate service payment')
                    coins[label] = dict(credit, value=rows[k][1], paymentBlock=header['hash'],
                                        acceptingBlock=key, acceptingDaa=h['daaScore'], covered=batch['covered'])
            for k in pending:
                require(k in after and rows[k][0]==after[k][0] and rows[k][1]<=after[k][1],
                        'unscheduled service credit lost')
        if not pending:
            break
        body,header,root,rows = child,h,after_root,after
    read_outputs(peer,point,coins)
    present = bool(coins) and not pending and all(v['utxo']['present'] for v in coins.values())
    return dict(plan=plan,openings=openings,batches=batches,outputs=coins,
                awaitingAcceptance=list(pending.values()),allocatedOutputsPresent=present,
                allocatedOutputsCovered=present and all(v['covered'] for v in coins.values()),
                signingAuthorized=False,settlementVerified=False)


def compare_services(terminal):
    """Pooled beneficiaries may share a vout. Never count its face value twice."""
    funding = {row['outpoint'] for award in terminal for row in award['outputs']}
    paid, credited = {}, {}
    for award in terminal:
        for label, coin in award['servicePayments']['outputs'].items():
            facts = {k:v for k,v in coin.items() if k not in ('creditSompi','carriedSompi')}
            require(label not in funding and paid.setdefault(label,facts)==facts, 'inconsistent pooled service output')
            credited[label] = credited.get(label,0)+coin['creditSompi']
            require(credited[label]<=coin['value'], 'reused service payment')


def coinbase_policy(peer, point, genesis):
    answer = peer.call('getPalwFenceSchedule', dict(view='fence-schedule', key=''))
    require(answer['available'] is True and answer['found'] is True and uint(answer['nowDaa'])
            and answer['nowDaa'] == point['virtual'], 'stale coinbase clock')
    doc = decode(answer['viewJson'].encode())
    policy = doc.get('coinbaseSpendPolicy')
    require(doc['kind'] == 'palwFenceSchedule' and doc['network'] == 'devnet-1'
            and uint(doc['version']) and doc['version'] == 1 and uint(doc['nowDaa'])
            and doc['nowDaa'] == point['virtual'] and uint(point['virtual']) and point['daa'] <= point['virtual']
            and isinstance(policy, dict) and digest64(genesis) and policy['genesis'] == genesis
            and all(uint(policy[k]) for k in ('baseDaa', 'longDaa', 'withoutAnchorDaa'))
            and policy['baseDaa'] > 0 and policy['withoutAnchorDaa'] == max(policy['baseDaa'], policy['longDaa']),
            'missing or inconsistent coinbase age policy')
    return policy


def paid_opening_policy(peers, point, genesis, count):
    """The paid G1/G5-G6 isolated preset, never the generic Devnet defaults."""
    require(count in (4, 8) and len(peers) == len(set(map(id, peers))) == count,
            'incomplete paid policy observers')
    # This is a fixture expectation for this exact launcher, not a consensus rule.
    expected = dict(genesis=genesis, baseDaa=1, longDaa=600, withoutAnchorDaa=600)
    policies = [coinbase_policy(peer, point, genesis) for peer in peers]
    require(all(policy == expected for policy in policies), 'unexpected paid coinbase policy')
    return policies[0]


def coinbase_age(peer, point, genesis, result):
    """The resident worker's no-anchor age predicate alone grants no spending authority."""
    policy = coinbase_policy(peer, point, genesis)
    ages = {}
    for label, coin in result['outputs'].items():
        row = coin['utxo']
        accepted = coin['acceptingDaa']
        require(uint(accepted) and accepted <= point['daa'] and label == row['outpoint']
                and type(row['present']) is bool and (not row['present'] or
                    (row['isCoinbase'] is True and uint(row['blockDaaScore']) and row['blockDaaScore'] == accepted)),
                'different service coinbase origin')
        at = accepted + policy['withoutAnchorDaa']
        require(uint(at), 'coinbase age would overflow')
        ages[label] = dict(acceptedDaa=accepted, eligibleDaa=at, present=row['present'],
                           oldEnough=point['virtual'] >= at)
    complete = bool(ages) and not result['awaitingAcceptance'] and all(a['present'] for a in ages.values())
    latest = max(a['eligibleDaa'] for a in ages.values()) if complete else None
    return dict(selected=point['sink'], virtualDaa=point['virtual'], policy=policy, outputs=ages,
                latestDaa=latest, allPresentAndOldEnough=complete and point['virtual'] >= latest,
                signingAuthorized=False, settlementVerified=False)
