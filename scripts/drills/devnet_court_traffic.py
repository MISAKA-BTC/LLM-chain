"""RFC-0020 direct Court observations. Evidence reader, never a traffic generator."""
import re
from devnet_verification import require, text
from devnet_tb1_handover import identity

CASES = ('A05','B04','B08','B09','B10','B11','B13','B14','D11')
SCENARIOS = ('normal','mismatch','refusal','minerStopped','concurrent','reorg','restart')
PATH = 'court/traffic.json'
KINDS = ('directRequest','directReply','publicRequest','publicReply','evidence','receipt','settlement')
TARGET = 1_000_000


def models(plan):
    if 'directService' not in plan or 'longRunLimits' not in plan:
        return None
    from paid_model_admission_fleet import BASE
    result = sorted(plan['longRunLimits']['modelJobCounts'])
    require(len(result)==6 and BASE not in result and all(map(identity,result)), 'different Court model set')
    return result


def count(x):
    require(type(x) is int and 0 <= x < 2**64, 'unobserved or invalid Court counter')
    return x


def settlement(view):
    """Compare principal attributed to original service units, not carrier fees.

    A single selected ordinary output may cover multiple fulfilments. Its
    contributions must partition the entire amount. Never count one amount per
    receipt. Transaction identifiers may differ between equivalent packings.
    """
    require(type(view) is dict, 'missing Court settlement observation')
    units = view.get('units')
    outputs = view.get('outputs')
    require(type(units) is list and units and type(outputs) is list, 'missing service or selected outputs')
    remaining = {}
    for out in outputs:
        tx = out['transactionId']
        index = count(out['index'])
        amount = count(out['sompi'])
        require(type(tx) is str and re.fullmatch('[0-9a-f]{64}',tx) and int(tx,16) and index < 2**32
                and identity(out['recipient']) and amount and (tx,index) not in remaining,
                'repeated or invalid selected payment output')
        remaining[tx,index] = (out['recipient'],amount)
    by_unit = {}
    selected = {}
    totals = [0,0,0,0]
    for item in units:
        unit = item['obligation']
        require(identity(unit) and unit not in by_unit and identity(item['payer']) and identity(item['recipient'])
                and identity(item['terms']), 'changed or repeated Court obligation')
        reserved,paid,refund,held = amounts = tuple(count(item[k]) for k in ('reserved','paid','refund','held'))
        require(reserved and reserved==paid+refund+held and item['status'] in ('fulfilled','pending','disputed','refunded'),
                'invalid reservation or service balance')
        if item['status'] in ('pending','disputed'):
            require(held==reserved, 'unresolved service was spent')
        elif item['status']=='refunded':
            require(refund==reserved, 'incomplete returned principal')
        else:
            require(identity(item['receipt']) and paid>0 and held==0, 'missing earned service receipt')
        for field,amount,owner in (('payment',paid,item['recipient']),('return',refund,item['payer'])):
            point=item.get(field)
            if not amount:
                require(point is None, 'unearned output')
                continue
            require(type(point) is dict and type(point.get('transactionId')) is str, 'missing selected outpoint')
            key=point['transactionId'],count(point['index'])
            require(key in remaining, 'unknown or already consumed payment')
            recipient,left=remaining[key]
            require(owner==recipient and amount<=left, 'wrong payee or overdrawn payment')
            if amount==left:
                del remaining[key]
            else:
                remaining[key]=(recipient,left-amount)
        by_unit[unit]=dict(terms=item['terms'],payer=item['payer'],recipient=item['recipient'],
                           status=item['status'],reserved=reserved,paid=paid,refund=refund,held=held)
        selected[unit]=(item.get('receipt'),item.get('payment'),item.get('return'))
        totals=[count(a+b) for a,b in zip(totals,amounts,strict=True)]
    require(not remaining and totals==[count(view[k]) for k in ('reserved','paid','refund','held')],
            'unattributed payment, wrong total or wrong remaining principal')
    return by_unit,selected


def measurement(row, scenario, peers):
    require(scenario in SCENARIOS and row['kind']=='measured' and identity(row['claim']) and identity(row['window']),
            'missing selected Court receipt or substituted estimates')
    traffic = row['traffic']
    require(set(traffic)==set(KINDS), 'incomplete Court traffic breakdown')
    for entry in traffic.values():
        require(count(entry['count'])<=count(entry['bytes']) and bool(entry['count'])==bool(entry['bytes']), 'missing encoded body volume')
    per_peer = row['receivedBytes']
    require(len(peers)==len(set(peers))==8 and set(per_peer)==set(peers)
            and sum(map(count,per_peer.values()))==count(row['totalReceivedBytes'])
            and row['includesRetriesAndRelays'] is True, 'inconsistent aggregate receive counters')
    direct = sum(traffic[k]['bytes'] for k in KINDS[:2])
    public = sum(traffic[k]['bytes'] for k in KINDS[2:])
    require(count(row['directWireBytes'])>=direct and count(row['publicWireBytes'])>=public
            and row['totalReceivedBytes']>=row['publicWireBytes'], 'missing signed or framed traffic')
    require(count(row['privateBodiesBroadcast'])==0 and count(row['privateFaultSlashes'])==0,
            'private transfer disclosed or used as culpability')
    if scenario=='normal':
        providers=row.get('contactedProviders')
        require(type(providers) is list and all(text(p) for p in providers)
                and 2<=len(set(providers))<=len(providers)==count(row['attempts']) and row['emptyCache'] is True and traffic['directReply']['count']>0
                and traffic['directRequest']['count']>0 and not any(traffic[k]['count'] for k in KINDS[2:5])
                and count(row['individualBytes'])>count(row['batchBytes'])>0,
                'ordinary read, alternate supplier, or actual batching not measured')
    if scenario in ('refusal','minerStopped'):
        require(traffic['publicRequest']['count'] and row['onlyUnresolved'] is True
                and row['withinOriginalDeadline'] is True, 'missing public fallback')
    if scenario in ('mismatch','concurrent'):
        size = traffic['evidence']['bytes']
        require(size>0 and count(row['decisionUs'])>0 and set(row['rulings'])==set(peers)
                and len(set(row['rulings'].values()))==1 and all(map(identity,row['rulings'].values()))
                and row['independentLocalChecks'] is True, 'unverified local Court decision')
        # Compare individual complete witnesses, never a sum of different cases.
        bodies = row['witnesses']
        require(type(bodies) is list and len(bodies)>=(2 if scenario=='concurrent' else 1)
                and sum(count(b['bytes']) for b in bodies)==size, 'missing complete witness sizes')
        for b in bodies:
            require(b['bytes']>0, 'empty witness')
            if b['bytes']>TARGET:
                require(text(b['necessary']) and count(b['reducibleBytes'])<=count(b['duplicateBytes'])<=b['bytes'],
                        'missing large witness analysis')
    if scenario in ('concurrent','restart','reorg'):
        require(count(row['duplicateDebits'])==0 and row['heldDisputes'] is True
                and identity(row['individualState']) and row['individualState']==row['batchState'],
                'different payment, refund or balance after recovery')
        # State hashes alone cannot distinguish two absent measurements.
        individual,_ = settlement(row.get('individual',{}))
        batched = settlement(row.get('batched',{}))
        require(individual==batched[0] and any(item['paid'] for item in individual.values()),
                'different fulfilment, unobserved service payment or substituted terms')
        if scenario in ('restart','reorg'):
            require(settlement(row.get('restored',{}))==batched,
                    'changed or missing restored payment outputs')
        if scenario=='reorg':
            for mode in ('pruned','archival'):
                restored=row.get(mode,{})
                require(settlement(restored)==batched,
                        'different IBD service receipts')


def verify(root,data,bundle,doc):
    from devnet_genesis_service import read
    if doc['case'] not in CASES or 'courtModels' not in data:
        return
    evidence = read(root,data,doc,PATH)
    require(all(evidence[k]==data[k] for k in ('session','commit','binarySha256'))
            and len(data['courtModels'])==6 and sorted(evidence['models'])==data['courtModels'],
            'different Court candidate, session or model')
    seen = set()
    for model, rows in evidence['models'].items():
        require(set(rows)==set(SCENARIOS), 'missing Court scenario')
        for scenario, path in rows.items():
            require(path not in seen, 'reused Court trace')
            seen.add(path)
            sample=read(root,data,doc,path)
            require(sample['model']==model and sample['scenario']==scenario, 'wrong Court trace')
            measurement(sample,scenario,bundle['peers'])
