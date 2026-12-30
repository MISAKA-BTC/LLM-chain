"""Read-only RFC-0020 observations for a direct first term. No wire or activation rules."""
from hashlib import sha256
import json
from devnet_tb1_handover import identity
from devnet_verification import evidence_digest, require, unique, text

START = 'direct/start.json'
HISTORY = 'direct/selected.json'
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


def verify(root, data, bundle, doc):
    case = doc['case']
    if case not in CASES:
        return
    start = read(root,data,doc,START)
    peers = bundle['peers']
    records = start['peers']
    require(bundle['genesis'] == data['directGenesis'] and type(peers) is list and len(peers) == 8
            and all(text(p) for p in peers) and len(set(peers)) == 8
            and type(records) is dict and set(records) == set(peers), 'need the same eight direct observers')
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
    parent = head['child']
    order = {parent:0}
    jobs, finals = {}, {}
    require(type(history['edges']) is list, 'missing selected history')
    for i, edge in enumerate(history['edges'],1):
        child = edge['child']
        require(edge['parent'] == parent and identity(child) and child not in order
                and child != head['parent'], 'discontinuous selected history')
        for field, target in (('acceptedJobs',jobs),('finalClaims',finals)):
            entries = edge[field]
            require(type(entries) is list and all(map(identity,entries)), 'invalid selected transactions')
            for entry in entries:
                require(entry not in target, 'repeated selected transaction')
                target[entry] = child
        order[child] = i
        parent = child
    first, second = doc['finals']
    for job in (first,second):
        require(job['assignment'] == head['assignment'] and job['jobAccepted'] is True
                and jobs[job['job']] == job['jobBlock'] and finals[job['claim']] == job['finalBlock']
                and 0 < order[job['jobBlock']] < order[job['finalBlock']], 'job not in initial term')
    require(order[first['finalBlock']] < order[second['jobBlock']], 'Job accepted before first selected Final')
    for name, keys in (('A02',('job',)), ('A03',('job','claim')), ('A04',('claim','finalBlock'))):
        previous = bundle['observations'].get(name)
        if previous is not None and 'status' not in previous:
            require(all(previous[k] == first[k] for k in keys), 'initial Job and Final disagree')
    for fields in (('execFreeze','panelFreeze'),('execRelease','panelRelease')):
        refs = [j[k] for j in (first,second) for k in fields]
        require(all(map(identity,refs)) and len(set(refs)) == 4, 'reused EXEC or PANEL records')
