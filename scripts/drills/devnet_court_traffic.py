"""RFC-0020 direct Court observations. Evidence reader, never a traffic generator."""
from devnet_verification import require
from devnet_tb1_handover import identity

CASES = ('B04','B08','B09','B10','B11','B13','B14','D11')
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


def measurement(row, scenario, peers):
    require(row['kind']=='measured' and identity(row['claim']) and identity(row['window']),
            'missing selected Court receipt or substituted estimates')
    traffic = row['traffic']
    require(set(traffic)==set(KINDS), 'incomplete Court traffic breakdown')
    for entry in traffic.values():
        require(bool(count(entry['count']))==bool(count(entry['bytes'])), 'missing encoded body volume')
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
        require(row['emptyCache'] is True and count(row['attempts'])>=2 and traffic['directReply']['count']>0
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
        require(bodies and sum(count(b['bytes']) for b in bodies)==size, 'missing complete witness sizes')
        for b in bodies:
            require(b['bytes']>0, 'empty witness')
            if b['bytes']>TARGET:
                require(b['necessary'] and count(b['reducibleBytes'])<=count(b['duplicateBytes'])<=b['bytes'],
                        'missing large witness analysis')
    if scenario in ('concurrent','restart','reorg'):
        require(count(row['duplicateDebits'])==0 and row['heldDisputes'] is True
                and identity(row['individualState']) and row['individualState']==row['batchState'],
                'different payment, refund or balance after recovery')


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
