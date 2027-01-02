"""RFC-0020 direct Court observations. Evidence reader, never a traffic generator."""
import json
import os
import re
import time
from devnet_verification import require, text, unique, evidence_digest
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
    from paid_model_admission_fleet import expected_ids
    expected_ids([BASE, *result], initial=plan.get("genesisModels"))
    require(BASE not in result and all(map(identity,result)), 'different Court model set')
    return result


def count(x):
    require(type(x) is int and 0 <= x < 2**64, 'unobserved or invalid Court counter')
    return x


def capture(observer, index):
    """One private stdout file per actual long-run node start, including resumes."""
    plan = observer.plan
    require(type(index) is int and 0 <= index < 8 and models(plan), 'expected long Court fleet')
    name = f'court-node-{index}-{time.time_ns()}.log'
    header = dict(node=index,session=plan['session'],genesis=plan['genesis'],
                  launchSha256=observer.digest,commit=plan['sourceCommit'],binarySha256=plan['nodeBinary']['sha256'])
    raw = (json.dumps(header,sort_keys=True)+'\n').encode()
    stream = open(observer.ledger.parent/name,'xb',opener=lambda path,flags: os.open(path,flags,0o600))
    try:
        stream.write(raw)
        stream.flush()
        return stream
    except BaseException:
        stream.close()
        raise


FRAME = re.compile(rb'\[palw-tb1-holder\] court-direct claim=([0-9a-f]{128}) tip=([0-9a-f]{128}) counts=(\{.*\})\r?\n$')
COUNTERS = {'attempts','contactedRoutes','sentBytes','receivedBytes','reservedMs','directBudgetMs',
            'verifiedItems','missingItems','badOpenings','badSignatures','malformedReplies','transportErrors','timeouts'}


def resident_frame(raw):
    """Parse a single holder observation, never a peer-supplied request or reply."""
    match = FRAME.search(raw)
    require(match and len(raw)<=4096, 'missing or incomplete resident Court observation')
    claim,tip = (match[i].decode('ascii') for i in (1,2))
    report = json.loads(match[3],object_pairs_hook=unique)
    require(type(report) is dict and set(report)==COUNTERS|{'window','byteLimit'}
            and type(report['byteLimit']) is bool and all(map(identity,(claim,tip,report['window']))),
            'unbound Court observation')
    for key in COUNTERS:
        count(report[key])
    attempts = report['attempts']
    require(0 < report['reservedMs'] and report['contactedRoutes']<=min(attempts,8)
            and bool(attempts)==bool(report['contactedRoutes'])
            and (not attempts or report['directBudgetMs']>0)
            and (attempts or not (report['sentBytes'] or report['receivedBytes']))
            and (not report['verifiedItems'] or report['sentBytes'] and report['receivedBytes']),
            'impossible resident transfer counters')
    return claim,tip,report


def resident_frames(stream):
    """Yield offsets for the suite writer without copying the node log or any packet."""
    stream.seek(0)
    while True:
        offset=stream.tell()
        row=stream.readline(4097)
        if not row:
            return
        # Long, unrelated console output cannot grow the observer's buffer.
        if b'[palw-tb1-holder] court-direct ' in row:
            claim,tip,report=resident_frame(row)
            yield claim,report['window'],dict(path=os.path.basename(stream.name),offset=offset,tip=tip),report
        while row and not row.endswith(b'\n'):
            row=stream.readline(4097)


def check_resident(root, data, pins, checked, used, sample):
    # A row can cover other traffic too. A frame's full signed transfer is
    # a lower bound on the row, never evidence of a peer's actual reception.
    refs=sample.get('residentFrames')
    require(type(refs) is list and refs, 'missing native Court observations')
    sent=received=verified=attempts=0
    for ref in refs:
        path,offset = ref['path'],count(ref['offset'])
        name = re.fullmatch(r'court-node-([0-7])-[0-9]+[.]log',path)
        require(name and path in pins and offset>0, 'foreign Court log')
        if path not in checked:
            require(evidence_digest(root,path)==pins[path], 'changed Court log')
            checked.add(path)
        key=(pins[path],offset)
        require(key not in used, 'reused direct exchange')
        used.add(key)
        with (root/path).open('rb') as stream:
            header=json.loads(stream.readline(4096),object_pairs_hook=unique)
            require(type(header) is dict and type(header.get('node')) is int
                    and header==dict(node=int(name[1]),session=data['session'],genesis=data['directGenesis'],
                                 launchSha256=data['launchSha256'],commit=data['commit'],binarySha256=data['binarySha256']),
                    'different resident Court run')
            stream.seek(offset-1)
            require(stream.read(1)==b'\n', 'incomplete resident Court line')
            claim,tip,report=resident_frame(stream.readline(4097))
        require((claim,tip,report['window'])==(sample['claim'],ref['tip'],sample['window']),
                'different Claim, tip or opening window')
        sent=count(sent+report['sentBytes'])
        received=count(received+report['receivedBytes'])
        attempts=count(attempts+report['attempts'])
        verified=count(verified+report['verifiedItems'])
    require(count(sent+received)<=sample['directWireBytes'], 'direct byte total omits signed frames')
    if sample['scenario']=='normal':
        require(verified and attempts<=count(sample['attempts']), 'unconfirmed normal acquisition')


def settlement(view):
    """Compare principal attributed to original service units, not carrier fees.

    CaseC op12 spends one C coin with a distinct output per first receipt.
    Older diagnostic data using 32-byte transaction IDs and shared outputs
    can be read separately. Never combine the two formats.
    """
    require(type(view) is dict, 'missing Court settlement observation')
    units = view.get('units')
    outputs = view.get('outputs')
    require(type(units) is list and units and type(outputs) is list, 'missing service or selected outputs')
    remaining = {}
    native = view.get('contract') == 'CaseC/op12'
    require(native or 'contract' not in view, 'unknown settlement contract')
    receipts = set()
    for out in outputs:
        tx = out['transactionId']
        index = count(out['index'])
        amount = count(out['sompi'])
        valid = identity(tx) if native else type(tx) is str and re.fullmatch('[0-9a-f]{64}',tx) and int(tx,16)
        require(valid and index < 2**32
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
            require(identity(item['receipt']) and paid>0 and held==0
                    and (not native or item['receipt'] not in receipts), 'missing or repeated earned service receipt')
            receipts.add(item['receipt'])
        for field,amount,owner in (('payment',paid,item['recipient']),('return',refund,item['payer'])):
            point=item.get(field)
            if not amount:
                require(point is None, 'unearned output')
                continue
            require(type(point) is dict and type(point.get('transactionId')) is str, 'missing selected outpoint')
            key=point['transactionId'],count(point['index'])
            require(key in remaining, 'unknown or already consumed payment')
            recipient,left=remaining[key]
            require(owner==recipient and amount<=left and (not native or field!='payment' or amount==left),
                    'wrong payee, shared op12 output or overdrawn payment')
            if amount==left:
                del remaining[key]
            else:
                remaining[key]=(recipient,left-amount)
        # Packing can change the selected outpoints, never the underlying
        # fulfilled unit or the receipt used to recognize its payment.
        by_unit[unit]=dict(terms=item['terms'],payer=item['payer'],recipient=item['recipient'],
                           receipt=item.get('receipt') if item['status']=='fulfilled' else None,
                           status=item['status'],reserved=reserved,paid=paid,refund=refund,held=held)
        selected[unit]=(item.get('receipt'),item.get('payment'),item.get('return'))
        totals=[count(a+b) for a,b in zip(totals,amounts,strict=True)]
    require(not remaining and totals==[count(view[k]) for k in ('reserved','paid','refund','held')],
            'unattributed payment, wrong total or wrong remaining principal')
    return by_unit,selected


def case_payments(view, *, batch):
    """Verify selected op12 receipt ordering, consent group and gross amount."""
    require(view.get('contract')=='CaseC/op12', 'missing original CaseC contract')
    ledger = settlement(view)
    groups = {}
    seen = set()
    returned = set()
    for row in view['units']:
        if row['refund']:
            returned.add(row['return']['transactionId'])
        scope = (row['request'],row['result'],row['terms'],row['payer'],row['recipient'])
        key = (row['request'],row['result'],count(row['unit']))
        require(all(map(identity,scope)) and key not in seen, 'missing or duplicate CaseC unit')
        seen.add(key)
        ledger[0][row['obligation']].update(request=key[0],result=key[1],unit=key[2])
        if row['status']!='fulfilled':
            continue
        groups.setdefault(row['payment']['transactionId'],[]).append((scope,row))
    require(returned.isdisjoint(groups), 'op12 cannot issue a separate refund')
    require(groups and any(len(g)>1 for g in groups.values()) == batch,
            'missing individual or batched payments')
    for group in groups.values():
        ordered = sorted(group,key=lambda e:e[1]['unit'])
        require(all(scope==ordered[0][0] and row['payment']['index']==index
                    for index,(scope,row) in enumerate(ordered)), 'mixed CaseC obligations or reordered op12 outputs')
    return ledger


def measurement(row, scenario, peers, *, native=False):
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
    if native:
        require(count(row.get('directChargeSompi'))==0, 'ordinary private acquisition cannot create a charge')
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
        def read_settlement(view, batch=True):
            return case_payments(view,batch=batch) if native else settlement(view)
        individual,_ = read_settlement(row.get('individual',{}),False)
        batched = read_settlement(row.get('batched',{}))
        require(individual==batched[0] and any(item['paid'] for item in individual.values()),
                'different fulfilment, unobserved service payment or substituted terms')
        if scenario in ('restart','reorg'):
            require(read_settlement(row.get('restored',{}))==batched,
                    'changed or missing restored payment outputs')
        if scenario=='reorg':
            for mode in ('pruned','archival'):
                restored=row.get(mode,{})
                require(read_settlement(restored)==batched,
                        'different IBD service receipts')


def verify(root,data,bundle,doc):
    from devnet_genesis_service import read
    if doc['case'] not in CASES or 'courtModels' not in data:
        return
    evidence = read(root,data,doc,PATH)
    require(all(evidence[k]==data[k] for k in ('session','commit','binarySha256'))
            and len(data['courtModels']) == (5 if data.get('paidModelProfile') == 'W15' else 6) and sorted(evidence['models'])==data['courtModels'],
            'different Court candidate, session or model')
    pins = {src['path']:src['sha256'] for src in doc['sources']}
    seen,checked,used = set(),set(),set()
    claims = {}
    for model, rows in evidence['models'].items():
        require(set(rows)==set(SCENARIOS), 'missing Court scenario')
        for scenario, path in rows.items():
            require(path not in seen, 'reused Court trace')
            seen.add(path)
            sample=read(root,data,doc,path)
            require(sample['model']==model and sample['scenario']==scenario, 'wrong Court trace')
            measurement(sample,scenario,bundle['peers'],native=data.get('courtReceiptPolicy')=='original-contract-v1')
            require(claims.setdefault(sample['claim'],model)==model, 'Claim reused across models')
            if scenario=='normal' or 'residentFrames' in sample:
                check_resident(root,data,pins,checked,used,sample)
