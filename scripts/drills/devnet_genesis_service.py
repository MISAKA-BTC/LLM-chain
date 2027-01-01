"""Read-only RFC-0020 observations for a direct first term. No wire or activation rules."""
from hashlib import sha256
import json
from devnet_tb1_handover import identity
from devnet_verification import evidence_digest, require, unique, text

START = 'direct/start.json'
HISTORY = 'direct/selected.json'
INTAKE = 'direct/second-job.json'
CASES = ('A01','A02','A03','A04','A05','A09')


def read(root, data, doc, path):
    pins = {p['path']:p['sha256'] for p in doc['sources']}
    require(path in pins and evidence_digest(root,path) == pins[path], 'missing direct-service evidence')
    raw = (root/path).read_bytes()
    require(sha256(raw).hexdigest() == pins[path], 'changed direct-service evidence')
    record = json.loads(raw,object_pairs_hook=unique)
    require(record['genesis'] == data['directGenesis'] and record['launchSha256'] == data['launchSha256']
            and record['ledgerSha256'] == data['sourceLedgerSha256'], 'different initial service')
    return record


def bound_observers(start, peers, labels=None, *, live=False):
    """The launch pins node labels. The fleet learns actual p2pIds only after boot."""
    records = start['peers']
    require(type(peers) is list and len(peers) == 8 and all(map(text,peers)) and len(set(peers)) == 8
            and type(records) is dict and len(records)==8 and all(map(text,records)),
            'need the same eight direct observers')
    ids = start.get('peerIds',{p:p for p in records})
    require(type(ids) is dict and ids.keys()==records.keys() and all(map(text,ids.values()))
            and set(ids.values())==set(peers), 'different direct peer identities')
    if labels is not None:
        require(type(labels) is list and len(labels)==8 and all(map(text,labels)) and set(labels)==set(records),
                'different direct peer labels')
        # Only a live RPC read has topology order. Shutdown bundles sort the p2pIds.
        if live and 'peerIds' in start:
            require([ids[p] for p in labels]==peers, 'direct peer changed topology position')
    return {ids[label]:row for label,row in records.items()}


def verify(root, data, bundle, doc):
    case = doc['case']
    if case not in CASES:
        return
    start = read(root,data,doc,START)
    peers = bundle['peers']
    records = bound_observers(start,peers)
    require(bundle['genesis'] == data['directGenesis'], 'different direct genesis')
    head = records[peers[0]]
    require(all(json.dumps(records[p],sort_keys=True,allow_nan=False) ==
                json.dumps(head,sort_keys=True,allow_nan=False) for p in peers) and head['mode'] == 'direct'
            and all(identity(head[k]) for k in ('assignment','configuration','parent','child','root',
                                                 'paymentAuthority','reservations','startTransaction'))
            and head['parent'] != head['child'] and head['startConsumed'] is True
            and head['legacyRecoveryUsed'] is False, 'unconfirmed direct start')
    seats = head['registrations']
    require(type(seats) is list and len(seats) == 4 and all(map(identity,seats))
            and len(set(seats)) == 4, 'expected four distinct seat registrations')
    if case == 'A09':
        chain = doc['generations']
        require(chain[0]['assignment'] == head['assignment'] and chain[0]['startKind'] == 'direct'
                and all(item['startKind'] == 'normal' for item in chain[1:]),
                'recovery or standby counted as an ordinary handover')
        return
    if case != 'A01':
        require(doc['assignment'] == head['assignment'], 'not the initial assignment')
    if case != 'A05':
        return

    # Count selected children, never Blue increments or elapsed wall time.
    history = read(root,data,doc,HISTORY)
    resident = read(root,data,doc,RESIDENT)
    observed = native_series(history,start,resident,history['scope'],peers,2)
    first, second = doc['finals']
    for item,original in zip((first,second),observed,strict=True):
        require(all(item[k] == v for k,v in original.items()), 'different native selected Final')
    for name, keys in (('A02',('job',)), ('A03',('job','claim')), ('A04',('claim','finalBlock'))):
        previous = bundle['observations'].get(name)
        if previous is not None and 'status' not in previous:
            require(all(previous[k] == first[k] for k in keys), 'initial Job and Final disagree')
    for fields in (('execFreeze','panelFreeze'),('execRelease','panelRelease')):
        refs = [j[k] for j in (first,second) for k in fields]
        require(all(map(identity,refs)) and len(set(refs)) == 4, 'reused EXEC or PANEL records')

RESIDENT = 'direct/resident.json'
DIRECT_PAIR = 'W10 initial resident paid Finals'


def native_digest(value):
    return sha256(json.dumps(value,sort_keys=True,separators=(',',':'),allow_nan=False).encode()).hexdigest()


def direct_order(finals, blocks, assignment):
    """A different predicate from eligible-after / successor-of, never their fallback."""
    require(len(finals) in (1,2) and len(blocks) == len(set(blocks)) and all(map(identity,blocks)),
            'invalid or duplicate selected block')
    order = {block:i for i,block in enumerate(blocks)}
    previous = -1
    for item in finals:
        require(item['assignment'] == assignment and item['jobAccepted'] is True
                and previous < order[item['jobBlock']] < order[item['finalBlock']],
                'Job must be accepted after the preceding selected Final')
        previous = order[item['finalBlock']]+1
        require(previous < len(blocks) and blocks[previous] == item['committingChild'],
                'Final must have its own selected committing child before a new Job')
    for keys in (('job',),('claim',),('finalBlock',),('execFreeze','panelFreeze'),
                 ('execRelease','panelRelease'),('execRound','panelRound'),('reservation',),('work',)):
        values = [item[k] for item in finals for k in keys]
        require(all(map(identity,values)) and len(set(values)) == len(values), 'reused Job or randomness')
    if len(finals) == 2:
        first,second = finals
        require(second['previousFinal'] == first['finalBlock'] and first['sequence'] < second['sequence']
                and all(first[k] == second[k] for k in ('lease','profile','model','decision')),
                'wrong first-term continuation')


def target_offers(cycle,scope):
    require(len(cycle['offers']) <= 1, 'more than one offer in the signed initial cycle')
    subjects = []
    for offer in cycle['offers']:
        require(identity(offer['id']) and identity(offer['class']) and identity(offer['model'])
                and offer['lease']==scope['lease'] and offer['profile']==scope['profile']
                and offer['sequence']==cycle['sequence'], 'foreign offer in authorized resident cycle')
        if offer['class'] == scope['model']:
            require(offer['model'] == scope['decision'], 'first model has a different opening')
            subjects.append(offer)
        else:
            require(scope['otherDecisions'].get(offer['class']) == offer['model']
                    and offer['model'] != scope['decision'], 'unapproved concurrent model')
    return subjects


def native_series(history, start, resident, scope, peers, count):
    """Replay a compacted set of eight equal native reads, including the parent path."""
    from tb1_selected_series import latency_reader
    latency = latency_reader()
    from protected_claim_observation import hash64, unsigned
    body = history['selected']
    blocks, tip = body['blocks'], body['tip']
    sources = history['observers']
    require(type(scope['peers']) is list, 'missing direct launch labels')
    records = bound_observers(start,peers,scope['peers'])
    require(count in (1,2) and type(sources) is dict and set(peers)==set(sources),
            'expected eight bound direct observers')
    head = records[peers[0]]
    require(all(native_digest(row)==native_digest(head) for row in records.values())
            and head['mode'] == 'direct' and head['startConsumed'] is True and head['legacyRecoveryUsed'] is False
            and len(set(head['registrations'])) == len(head['registrations']) == 4
            and all(map(identity,head['registrations']))
            and all(identity(head[k]) for k in ('parent','child','root','assignment','configuration',
                                                'startTransaction','paymentAuthority','reservations')),
            'unverified direct initial authority')
    require(native_digest(history['scope'])==native_digest(scope) and identity(body['activation'])
            and identity(body['nativePostStateRoot']), 'unbound selected state')
    for source in (history,start,resident):
        require(source['genesis'] == scope['genesis'] and source['launchSha256'] == scope['launchSha256']
                and source['ledgerSha256'] == scope['ledgerSha256'], 'different selected series session')
    grant = resident['resident']
    extension = scope['continuationSha256']
    if extension is not None:
        import re
        require(isinstance(extension,str) and re.fullmatch('[0-9a-f]{64}',extension) and int(extension,16),
                'missing explicit continuation authority')
    require(grant['kind'] == 'resident-ready' and grant['planSha256'] == scope['residentSha256']
            and grant['assignment'] == head['assignment'] and grant['initialSourceAnchor'] == head['parent']
            and grant['order']['stopAfterPair'] is (extension is None) and grant['order']['template'] == hash64(grant['template'])
            and grant['order']['genesis'] == scope['genesis'] and grant['lease'] == hash64(scope['lease'])
            and blocks[:2] == [head['parent'],head['child']] and blocks[-1] == tip['block']
            and all(identity(tip[k]) for k in ('block','palwCommitment')) and scope['baseline'] in blocks,
            'different selected start, template or worker checkpoint')
    first,end = (unsigned(grant[k]) for k in ('firstSequence','endSequenceExclusive'))
    initial_end = min(unsigned(grant['leaseEndSequenceExclusive']),end)
    require(2 <= end-first == unsigned(scope['slots']) and initial_end == scope['initialEnd']
            and first+2 <= initial_end and 1 <= len(body['cycles']) <= initial_end-first
            and (extension or initial_end == end == first+len(body['cycles'])),
            'incomplete search of authorized initial cycles')
    common = native_digest(body)
    for peer, record in sources.items():
        require(text(peer) and record['selectedSha256'] == common and unsigned(record['importEpoch']) >= 0,
                'inconsistent observer path or native state')
    index = {b:i for i,b in enumerate(blocks)}
    path = {b:({},) for b in blocks}
    for point in body['points']:
        require(point['block'] in path and not path[point['block']][0]
                and point['parent'] == blocks[index[point['block']]-1], 'unselected or duplicated receipt header')
        path[point['block']] = (point,)
    require(path[head['child']][0]['palwCommitment']==head['root'], 'different direct start header commitment')
    cycles,claims = {},body['claims']
    jobs = []
    for seq,c in enumerate(body['cycles'],first):
        lease = c['lease']
        require(c['sequence'] == str(seq) and lease['roleAssignment'] == head['assignment']
                and lease['id'] == grant['lease'] and lease['profile'] == scope['profile']
                and lease['firstSequence'] == str(first)
                and latency.amount(lease['endSequenceExclusive']) == grant['leaseEndSequenceExclusive']
                and c['offersComplete'] is True and c['directStartBlock'] == head['parent'], 'cycle outside the authorized first lease')
        latency.contract(c,3)
        cycles[grant['lease'],seq] = c
        for offer in target_offers(c,scope):
            require(latency.amount(offer['reservedRewardSompi']) > 0, 'unfunded Job')
            jobs.append((seq,c,offer))
    require(count <= len(jobs) <= 2 and (len(body['cycles']) == initial_end-first or len(jobs)==2),
            'unexpected first-term Job count')
    finals = []
    for seq,cycle,offer in jobs[:count]:
        request = dict(lease=grant['lease'],sequence=seq,offer=hash64(offer['id']),
                       job=hash64(offer['job']),model=scope['decision'])
        row = latency.receipts(request,cycles,claims,path,('directStartBlock',head['parent']))
        require(all(k in row for k in ('directStart','leaseAccepted','jointReady','job','exec','original',
                                        'claim','panel','approval','final')), 'incomplete selected milestones')
        claim = claims[row['claim']]
        original,approval = claim['original'],claim['dualApproval']
        require(claim['ownerWorkAdmissionPending'] is False and claim['failedReview'] is None
                and claim['workFaultId'] is None and original['model'] == scope['model']
                and len(original['fourRoots']) == 4 and all(map(identity,original['fourRoots']))
                and identity(offer['originalFeePaid']) and identity(claim['nativeFinal']['id'])
                and original['ccu'] == approval['ccu'] and 0 < latency.amount(original['ccu'],128) <= latency.amount(original['jobMaximumCcu'],128)
                and len(approval['approvalIds']) == len(set(approval['approvalIds'])) == 2
                and all(map(identity,approval['approvalIds'])) and len(set(approval['operators'])) == 3,
                'missing accepted independent Minimal replay or public window')
        # Native Final and the later Court terminal are intentionally separate.
        window = claim['publicWindow']
        if window is not None:
            require(window['claim'] == row['claim'] and window['approval'] == approval['id']
                    and window['originalBlock'] == original['block'] and identity(window['supply'])
                    and latency.amount(window['closedMs'])-latency.amount(window['openedMs']) == 21_600_000,
                    'wrong original public window')
        roles = {r['role']:r for r in claim['reviews']}
        require(len(claim['reviews']) == 2 and set(roles) == {'G14','GateC'}
                and approval['operators'][0] == original['minerOperator'], 'wrong replay owners')
        for i,role in enumerate(('G14','GateC')):
            review = roles[role]
            require(review['acceptedReplayRowPresent'] is True and approval['allocations'][i] == review['allocation']['id']
                    and review['selectedReviewer']['operator'] == approval['operators'][i+1]
                    and review['selectedReviewer']['panel'] == review['allocation']['selectedCandidate']
                    and review['allocation']['candidateSet'] == claim['candidateSet']['id']
                    and review['allocation']['randomness'] == review['randomness']
                    and review['randomness']['candidateSet'] == claim['candidateSet']['id']
                    and review['randomness']['role'] == role, 'foreign Minimal replay approval')
        require(len({hash64(v['selectedReviewer']['controlGroup']) for v in roles.values()}) == 2
                and len({hash64(v['randomness']['round']) for v in roles.values()}) == 2
                and len({hash64(v['randomness']['certificate']) for v in roles.values()}) == 2,
                'shared review owner or reused randomness')
        sequence = [index[row[k]] for k in ('directStart','leaseAccepted','jointReady','job','exec',
                                             'original','panel','approval','final')]
        require(sequence == sorted(set(sequence)) and index[scope['baseline']] < index[row['exec']]
                and index[row['final']] < len(blocks)-1, 'uncommitted or out-of-order paid Final')
        committing = blocks[index[row['final']]+1]
        require(identity(path[committing][0]['palwCommitment']) and path[committing][0]['parent'] == row['final'],
                'missing selected Final committing child')
        release = {c['purposeIndex']:c for c in cycle['certificates']}
        final = dict(job=offer['id'],jobAccepted=True,assignment=head['assignment'],jobBlock=row['job'],
                     claim=row['claim'],finalBlock=row['final'],committingChild=committing,
                     committedRoot=path[committing][0]['palwCommitment'],execFreeze=release[0]['freeze'],
                     panelFreeze=release[1]['freeze'],execRelease=row['exec'],panelRelease=row['panel'],
                     execRound=row['execRound'],panelRound=row['panelRound'],reservation=row['reservation'],
                     work=original['work'],sequence=seq,lease=grant['lease'],profile=scope['profile'],
                     model=scope['model'],decision=scope['decision'],g14Claim=row['claim'],finalClaim=row['claim'],
                     paid=True,nativeReplayApproved=True,peers={p:[row['claim'],row['final']] for p in peers})
        from paid_direct_genesis import EDGE_VERSIONS
        if scope.get('carriage',{}).get('version') in EDGE_VERSIONS:
            # The offer identifies the debit, not its selected acceptance point.
            # Bind both points to this import epoch before publishing a milestone.
            paid = claim.get('originalPayment')
            require(type(paid) is dict and paid['claim']==row['claim'] and paid['offer']==offer['id']
                    and paid['transaction']==offer['originalFeePaid']==claim['offer']['originalFeePaid']
                    and identity(paid['transactionHash']) and paid['source']['block']==row['original']
                    and 0 < latency.amount(paid['feeSompi']) <= latency.amount(paid['maximumFeeSompi'])
                    and all(prev['originalPayment']['transaction']!=paid['transaction'] for prev in finals),
                    'unbound W12 Original debit')
            for point in (paid['source'],paid['accepted']):
                header = path.get(point['block'],({},))[0]
                require(header and all(latency.amount(point[k])==unsigned(header[k]) for k in ('blue','daa')),
                        'unselected W12 Original debit header')
            elapsed = latency.amount(paid['acceptedClockMs'])-latency.amount(cycle['cycleStartMs'])
            require(index[row['original']] < index[paid['accepted']['block']] < index[row['panel']]
                    and 210_000 <= elapsed <= 240_000, 'late or out-of-order W12 Original debit')
            final['originalPayment'] = paid
        if finals:
            final.update(previousFinal=finals[0]['finalBlock'])
        finals.append(final)
    direct_order(finals,blocks,head['assignment'])
    if 'carriage' in scope or 'carriage' in body:
        from tb1_control_history import verify as verify_carriage
        verify_carriage(scope,body,head,finals,grant)
    return finals


def second_intake(history, first):
    """After native_series authenticated the same eight reads, bind Job 2
    without requiring any EXEC result, Claim, award or Final for that Job."""
    from protected_claim_observation import hash64, unsigned
    from tb1_selected_series import latency_reader
    latency = latency_reader()
    body, scope = history['selected'], history['scope']
    jobs = [(cycle,offer) for cycle in body['cycles'] for offer in target_offers(cycle,scope)]
    require(len(jobs)==2 and jobs[0][1]['id']==first['job'], 'missing first or second paid offer')
    cycle,offer = jobs[1]
    ready = cycle['ready']
    block = hash64(offer['accepted']['block'])
    order = {b:i for i,b in enumerate(body['blocks'])}
    points = {p['block']:p for p in body['points']}
    require(order[first['committingChild']] < order[block] < len(order)-1
            and order[cycle['lease']['acceptedBlock']] < order[ready['accepted']['block']] < order[block]
            and latency.amount(offer['sequence']) > first['sequence']
            and unsigned(offer['version'])==2 and offer['minimalReview'] is True
            and hash64(offer['id'])!=first['job'] and hash64(offer['rewardReservation'])!=first['reservation']
            and hash64(offer['feePayer']) and latency.amount(offer['reservedRewardSompi'])>0
            and (offer['originalFeePaid'] is None or identity(offer['originalFeePaid'])),
            'second Job lacks a distinct funded intake after the first committing child')
    for record in (ready['accepted'],offer['accepted']):
        require(all(latency.amount(record[k])==unsigned(points[record['block']][k]) for k in ('blue','daa')),
                'different second Job or Ready header')
    child = body['blocks'][order[block]+1]
    require(points[child]['parent']==block and identity(points[child]['palwCommitment']),
            'missing second Job committing child')
    rounds = [hash64(r['round']) for r in ready['rounds']]
    require(len(rounds)==2 and len(set([first['execRound'],first['panelRound'],*rounds]))==4,
            'second Job reused a signed round')
    if 'carriage' in scope:
        from tb1_control_history import CONTROL
        trace = body['carriage']
        edge = trace['prefix'].index(block)
        if trace['algorithms'][edge-1]==CONTROL:
            from paid_direct_genesis import PAID_VERSIONS
            rows = [row['state'] for row in trace['controls'] if row['edge']==edge]
            require(scope['carriage']['version'] in PAID_VERSIONS and len(rows)==1
                    and rows[0]['purpose']=='job' and rows[0]['round']==rounds[0]
                    and rows[0]['carrier']==block and rows[0]['accepting']==child
                    and rows[0]['authority']==offer['lease'], 'ordinary Job on a control edge')
    return dict(job=offer['id'],request=hash64(offer['job']),jobBlock=block,child=child,
                root=points[child]['palwCommitment'],ready=hash64(ready['id']),readyBlock=ready['accepted']['block'],
                lease=offer['lease'],sequence=latency.amount(offer['sequence']),reservation=offer['rewardReservation'],
                payer=offer['feePayer'],reward=offer['reservedRewardSompi'],rounds=rounds,
                previousFinal=first['finalBlock'])


def checked_snapshots(read_record,scope,peers,mark,pair=None,*,intake_sha256=None):
    start,resident = read_record(START),read_record(RESIDENT)
    require(mark['launchSha256']==scope['launchSha256'] and mark['workerStart']==scope['baseline']
            and mark['qualification'] is False, 'different direct first observation')
    grant = resident['resident']
    scope = dict(scope,lease=grant['lease'],initialEnd=min(grant['leaseEndSequenceExclusive'],grant['endSequenceExclusive']))
    first = read_record('first-paid-final/report.json',32<<20,expected=mark['reportSha256'])
    jobs = native_series(first,start,resident,scope,peers,1)
    require(jobs[0]['claim'] == mark['claim'] and jobs[0]['finalBlock'] == mark['finalBlock'],
            'different first selected receipt')
    if pair is not None and 'intakeSha256' in pair:
        require(pair['intakeSha256'] is not None and (intake_sha256 is None or pair['intakeSha256']==intake_sha256), 'second Job digest changed')
        intake_sha256 = pair['intakeSha256']
    if intake_sha256 is not None:
        require(type(intake_sha256) is str and len(intake_sha256)==64, 'missing second Job digest')
        evidence = read_record(INTAKE,32<<20,expected=intake_sha256)
        require(native_series(evidence,start,resident,scope,peers,1)==jobs
                and all(first['observers'][p]['importEpoch']==evidence['observers'][p]['importEpoch'] for p in peers),
                'different first Final or import epoch at second admission')
        intake = second_intake(evidence,jobs[0])
        if pair is None:
            return intake
    if pair is None:
        return jobs
    require(pair['scope']==DIRECT_PAIR and pair['qualification'] is False
            and pair['launchSha256']==scope['launchSha256'] and pair['workerStart']==scope['baseline']
            and len(pair['reports'])==2 and pair['reports'][0]==mark['reportSha256'],
            'unbound first-term pair')
    second = read_record(HISTORY,32<<20,expected=pair['reports'][1])
    observed = native_series(second,start,resident,scope,peers,2)
    require(observed[:1]==jobs and pair['claims']==[j['claim'] for j in observed]
            and all(first['observers'][p]['importEpoch']==second['observers'][p]['importEpoch'] for p in peers),
            'changed first selected Final, peers or import generation')
    if intake_sha256 is not None:
        require(intake==second_intake(second,observed[0]), 'second paid intake left the selected path')
    return observed
