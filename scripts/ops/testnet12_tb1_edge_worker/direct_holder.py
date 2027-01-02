"""Attach one ordinary Holder to each W10 Genesis seat, before launch.

The immutable public grant specifies profile, archive limits and four seats
(port, payer, inputs and operation limits). The launch pins the grant. Only
the lease and worker policy IDs are selected later. Nothing staged here is
a signed mandate or evidence of inclusion or Final.
"""
from hashlib import blake2b, sha256
import json
import os
from pathlib import Path

from devnet_verification import unique
from paid_direct_genesis import base
from protected_claim_observation import hash64, require, unsigned
from tb1_paid_limits import CEILINGS
from testnet12_exec_carriers import network_domain
from testnet12_mad2_payments import canonical, private_directory, retained, sync_directory
from . import direct_launch as launch
from .direct_readback import readback

DECLARED = 'direct-holder-v1.json'
READY = 'direct-holder-ready-v1'
FEES = 'common-fees.json'
OPERATION = 'autonomous-operation-policy-v1.json'
ARCHIVE = 'managed-court-archives-v1.json'
PEERS = 'successor-peers.json'
PACKETS = ('fast-cycle-resident.packet', 'minimal-randomness-resident-v2.packet',
           'resident-job-v2.packet', 'resident-cycle-lease-v1.packet')
LIMITS = {'not_before_daa', 'expires_daa', 'drain_until_daa', 'maximum_actions',
          'maximum_fee_per_action_sompi', 'maximum_total_fees_sompi', 'maximum_reserved_input_sompi',
          'maximum_signed_bytes', 'maximum_retry_bytes', 'confirmed_change'}
HOLDER_OPTIONS = {'--palw-tb1-custody-dir', '--palw-tb1-holder-dir', '--palw-tb1-enroll-dir',
                  '--palw-tb1-standby', '--palw-tb1-duty-transfer', '--private-probe-extra-tb1-holder',
                  '--private-probe-enroll-tb1-holder', '--configfile', '--config-file'}
ZERO = '0'*128


def _point(entry):
    return dict(transactionId=hash64(entry['transactionId']), index=unsigned(entry['index'],32))


def _limits(row):
    limits = row['limits']
    require(set(limits) in (LIMITS,LIMITS | {'service_income'}) and set(row) == {'port','payer','inputs','limits'},
            'unknown Holder grant field')
    for key in LIMITS - {'confirmed_change'}:
        unsigned(limits[key])
    count = limits['maximum_actions']
    change = limits['confirmed_change']
    if change is not None:
        require(set(change) == {'maximum_depth','maximum_outputs','maximum_total_sompi'}
                and 0 < unsigned(change['maximum_depth']) <= 131072
                and 0 < unsigned(change['maximum_outputs']) <= 131072
                and unsigned(change['maximum_total_sompi']) > 0, 'invalid finite Holder change')
    inputs = row['inputs']
    require(type(inputs) is list and 0 < len(inputs) <= 131072
            and 0 < count <= min(131072,len(inputs)+(change['maximum_outputs'] if change else 0))
            and limits['not_before_daa'] < limits['expires_daa'] <= limits['drain_until_daa'] < 2**64-1
            and 0 < limits['maximum_fee_per_action_sompi'] <= limits['maximum_total_fees_sompi']
            <= limits['maximum_reserved_input_sompi']
            and 0 < 5*limits['maximum_signed_bytes'] <= limits['maximum_retry_bytes'],
            'unfunded or invalid Holder time, input or byte limit')
    for coin in inputs:
        require(set(coin) == {'transactionId','index','availableSompi','matureDaa','capSompi'}
                and unsigned(coin['availableSompi']) > unsigned(coin['capSompi']) >= limits['maximum_fee_per_action_sompi']
                and unsigned(coin['matureDaa']) <= limits['not_before_daa'], 'late or insufficient Holder input')
    amount = unsigned(sum(c['availableSompi'] for c in inputs))
    require(limits['maximum_total_fees_sompi'] <= sum(c['capSompi'] for c in inputs)
            and limits['maximum_total_fees_sompi'] < amount <= limits['maximum_reserved_input_sompi'],
            'Holder fees exceed stock or its reservation')
    # Income is never part of the stock used to qualify a new session.
    # Even if every authorized income output arrives, the original signed
    # input and action ceilings still apply to the combined portfolio.
    if 'service_income' in limits:
        income = limits['service_income']
        require(type(income) is dict and set(income)=={'from_block','maximum_outputs','maximum_sompi'}
                and hash64(income['from_block']) != ZERO and 0 < unsigned(income['maximum_outputs']) <= count
                and 0 < unsigned(income['maximum_sompi']) <= limits['maximum_reserved_input_sompi']-amount,
                'unbounded or unfunded Holder income authority')
    return limits


def _policy(native, profile, row):
    genesis = hash64(native['genesis'])
    limits = _limits(row).copy()
    income = limits.pop('service_income',None)
    require(income is None or (native.get('splitGenesis') is True and income['from_block']==genesis),
            'income must start at the same W14 Genesis')
    return dict(version=1, network=network_domain('devnet-1', genesis).hex(), genesis=genesis,
                consensus_params=native['consensusParamsId'], consensus_schedule=native['consensusScheduleId'],
                gc2_profile=hash64(native['isolatedGc2']['profileId']), fast_final_profile=hash64(profile),
                payer=hash64(row['payer']), change_recipient=row['payer'], fee_plan=ZERO,
                authorized_sources=[_point(c) for c in row['inputs']], service_income=income, **limits)


def _archive(genesis, limits):
    require(set(limits) == {'maximum_total_claims','maximum_live_claims','maximum_payload_bytes_per_claim'}
            and 0 < unsigned(limits['maximum_live_claims']) <= min(128,unsigned(limits['maximum_total_claims']))
            and limits['maximum_total_claims'] <= 4096 and unsigned(limits['maximum_payload_bytes_per_claim']) > 0,
            'invalid Holder archive limits')
    return dict(version=1, genesis=genesis, pairs=[dict(directory='direct-archive', backup='direct-backup')], **limits)


def _allocation(root, native):
    from .direct_allocation import f
    def read(name):
        return json.loads(launch.document(root/name, 4<<20),object_pairs_hook=unique)
    original = read('direct-allocation.json')
    result = read('direct-allocation-confirmed.json')
    require(result['kind']=='confirmed' and result['planSha256']==f.pin(original)
            and original['identity']['genesis']==native['genesis']
            and original['identity']['manifestSha256']==native['manifestSha256']
            and original['identity']['sourceCommit']==native['build']['sourceCommit']
            and len(original['lanes'])==4
            and canonical(result['ready'])==canonical([row['ready'] for row in original['lanes']])
            and canonical(result['registrations'])==canonical([row['registration'] for row in original['lanes']]),
            'missing or different selected W10 allocation')
    rows = []
    for i,lane in enumerate(original['lanes']):
        script = f.script(lane['readyAddress'])
        require(unsigned(lane['seat']) == i and len(script)==142 and script.startswith('000076c440')
                and script.endswith('88a6'), 'different Holder allocation script or seat')
        rows.append(dict(payer=hash64(script[10:-4]),inputs=lane['ready']))
    return rows


def grant_from_allocation(root, native, *, profile, archive, ports, limits):
    """Keep all original outpoints, amounts, caps and maturity cutoffs."""
    rows = _allocation(root,native)
    return dict(version=1,profile=profile,archive=archive,
                seats=[dict(row,port=port,limits=cap) for row,port,cap in zip(rows,ports,limits,strict=True)])


def _records(root, native, topology, grant, *, staged, publishing=False):
    original, wire = launch.profile(root)
    fixed = readback(native, wire)
    launch.check_custody(root)
    require(original == topology['profile'] and native['network'] == 'devnet-1'
            and native['manifestSha256'] == original[2] and not native.get('recoveryDaa')
            and len(topology['node']) == 8 and set(grant) == {'version','profile','archive','seats'}
            and unsigned(grant['version']) == 1 and type(grant['seats']) is list and len(grant['seats']) == 4,
            'required W10 topology or Holder grant missing')
    seats = grant['seats']
    for seat,binding in zip(seats,_allocation(root,native),strict=True):
        require(all(canonical(seat[k]) == canonical(v) for k,v in binding.items()),'different original Holder funding')
    archive = _archive(native['genesis'],grant['archive'])
    ports = [p for n in topology['node'] for p in n['ports'].values()]
    listen = [unsigned(s['port'],16) for s in seats]
    require(len(set(ports+listen)) == len(ports)+4 and min(listen) >= 1024,
            'overlapping Holder or node listeners')
    endpoints = {hash64(r['keys'][0]):f'127.0.0.1:{p}' for r,p in zip(fixed['registrations'],listen,strict=True)}
    require(len(endpoints) == 4 and len({hash64(s['payer']) for s in seats}) == 4
            and not {s['payer'] for s in seats}.intersection(r['payer'] for r in fixed['registrations']),
            'reused Holder endpoint or payer')
    records, seen = [], set()
    for i,node in enumerate(topology['node']):
        home = root/f'node-{i+1}'
        keys = home/'keys'
        flag = f'--palw-tb1-custody-dir={keys}'
        args = node['argv']
        wanted = [flag] if staged and i < 4 else []
        if staged and i >= 4 and 'directGateways' in topology:
            wanted = [f"--palw-tb1-custody-dir={home/'gateway'}"]
        require([a for a in args if a.split('=',1)[0] in HOLDER_OPTIONS] == wanted
                and [a for a in args if a.split('=',1)[0] == '--appdir'] == [f"--appdir={home/'p2-db'}"]
                and (home/'p2-db').resolve(strict=True) == home/'p2-db' and (home/'p2-db').is_dir()
                and '--utxoindex' in args and '--archival' in args, 'wrong Holder owner, archive or node store')
        if i >= 4:
            require(not any(os.path.lexists(keys/k) for k in (DECLARED,READY,PEERS,OPERATION)),
                    'unexpected extra initial Holder')
            continue
        row = seats[i]
        require(fixed['registrations'][i]['bond']['index'] == i, 'different seat order')
        require('service_income' not in row['limits'] or (i==0 and publishing),
                'only the W14 resident Job payer may use earned income')
        policy = _policy(native, grant['profile'], row)
        for point in policy['authorized_sources']:
            key = canonical(point)
            require(key not in seen, 'repeated Holder fee source')
            seen.add(key)
        peers = dict(listen=f'127.0.0.1:{listen[i]}',endpoints=endpoints,require_enrollment_tcp=True)
        declaration = dict(version=1, seat=i, policy=policy)
        require(len(canonical(declaration)) < (1<<20)-16384, 'operation policy exceeds native bound')
        layout = archive
        if publishing:
            from . import direct_publication
            layout = direct_publication.archive(i,archive)
        records.append((keys,flag,{DECLARED:declaration, PEERS:peers, ARCHIVE:layout}))
    return records


def _payer(keys, payer, executable):
    seed = keys/'ready-fee.seed'
    meta = launch.regular(seed)
    require(meta.st_mode & 0o777 == 0o600 and meta.st_uid == os.geteuid() and meta.st_nlink == 1 and meta.st_size == 32,
            'invalid Holder key custody')
    public = base._derive_public_key(executable,launch.document(seed,32))
    require(len(public)==2592 and blake2b(public,key=b'kaspa-pq-v2/address/mldsa87').hexdigest()==payer,
            'Holder payer differs from ready-fee.seed')


def stage(root, paid, installed, topology, grant, *, publishing=False):
    """Before sealing the topology: install public limits, never a signature."""
    require(all(paid['launch'][k] == installed[k] for k in launch.IDENTITY)
            and all(topology.get(k)==v for k,v in paid['topology'].items())
            and all(n['argv'][:17] == ['--paid-devnet-node', *paid['profile'], *paid['flags']] for n in topology['node']),
            'different W10 profile or activation')
    records = _records(root, installed, topology, grant, staged=False, publishing=publishing)
    executable = base.check_genesis_openssl()
    for keys,_,docs in records:
        _payer(keys,docs[DECLARED]['policy']['payer'],executable)
        require(not any(os.path.lexists(keys/name) for name in
                        (READY,FEES,OPERATION,'common-fees-next.json','direct-holder-installed-v1','ready-fees.json')),
                'cannot stage over existing Holder authority')
    launch.local.free_ports(dict(ports=[list(n['ports'].values()) for n in topology['node']], candidates=grant['seats']))
    raw = canonical(grant)
    path = root/'direct-holder-grant.json'
    retained(path,raw)
    for keys,_,docs in records:
        for name in ('direct-archive','direct-backup'):
            (keys/name).mkdir(mode=0o700,exist_ok=True)
            private_directory(keys/name)
        if publishing and keys.parent.name == 'node-1':
            from .direct_publication import BACKUP
            archive_dir = keys.parent/BACKUP
            archive_dir.mkdir(mode=0o700,exist_ok=True)
            private_directory(archive_dir)
        for name,doc in docs.items():
            retained(keys/name,canonical(doc))
    for (_,flag,_),node in zip(records,topology['node'][:4],strict=True):
        node['argv'].append(flag)
    pin = dict(path=str(path),sha256=sha256(raw).hexdigest())
    topology['directHolder'] = paid['launch']['directHolder'] = pin
    return pin


def _budget(service, resident, grant):
    launch_plan = service['launch']
    budget = launch_plan.get('longRunLimits',service)['budgetSompi']
    seat_plan = service['candidates'][unsigned(resident['candidateIndex'])]
    require(unsigned(budget['roles']) <= CEILINGS['roles']
            and grant['profile'] == resident['profile'], 'wrong Holder funding or activation scope')
    seen = {canonical(_point(c)) for m in service['models'].values() for c in m['inputs']}
    for row in seat_plan['registrations']:
        seen.update(canonical(_point(row[k])) for k in ('join','registration','bond'))
    total = unsigned(seat_plan['cumulativeCapSompi'])
    lease = resident['lease']
    for i,seat in enumerate(grant['seats']):
        limits = _limits(seat)
        if 'service_income' in limits:
            require(i==0 and 'longRunLimits' in launch_plan and 'continuationSha256' in resident
                    and limits['service_income']['from_block']==launch_plan['genesis']
                    and limits['service_income']['maximum_outputs'] <=
                        unsigned(launch_plan['longRunLimits']['modelJobCounts'][resident['model']]),
                    'income requires a finite long resident Job grant')
        require(limits['not_before_daa'] <= unsigned(lease['not_before_daa'])
                and limits['expires_daa'] >= unsigned(lease['expires_daa'])
                and limits['drain_until_daa'] >= unsigned(lease['drain_until_daa']),
                'Holder fee window shorter than resident duties')
        total += limits['maximum_total_fees_sompi']
        for coin in seat['inputs']:
            point = canonical(_point(coin))
            require(point not in seen, 'Holder source overlaps a Job, seat, bond or other Holder')
            seen.add(point)
    require(total <= budget['roles'], 'Holder fees and initial seat commitments exceed the shared ROLE ceiling')


def validate(root, manifest, topology, pin):
    """Recheck the sealed files and separate archives on each startup."""
    root = Path(root)
    auth = manifest['directService']
    service = launch._json(root,dict(path=str(root/'direct-service-plan.json'),sha256=auth['serviceSha256']),32<<20)
    resident = launch._json(root,dict(path=str(root/'direct-resident-plan.json'),sha256=auth['residentSha256']),32<<20)
    handle = manifest['directHolder']
    require(handle == topology['directHolder'] == service['launch']['directHolder']
            and handle['path'] == str(root/'direct-holder-grant.json')
            and resident['candidateIndex'] == auth['candidateIndex'] and resident['servicePlanSha256'] == auth['serviceSha256'],
            'Holder grant differs from original session')
    grant = launch._json(root, handle, 4<<20)
    _budget(service,resident,grant)
    executable = base.check_genesis_openssl()
    publishing = 'publication' in resident
    if 'directRegistration' in pin:
        require(publishing and 'gateways' in resident and manifest['sourceProducer']==0,
                'missing paid W10 gateways, publisher or Original producer')
    if publishing:
        from . import direct_gateways, direct_publication, direct_original, direct_operators
        direct_publication.validate(resident,service,grant)
        require(direct_publication.validate_materials(root,resident)==grant['seats'][0]['payer'],
                'review authority does not pay the selected Original')
        private_directory(root/'node-1'/direct_publication.BACKUP)
        direct_gateways.validate(root,manifest,topology,pin)
        direct_original.validate(root,pin,resident,service)
        direct_operators.validate(root,pin,resident,service)
    records = _records(root,pin,topology,grant,staged=True,publishing=publishing)
    for keys,_,docs in records:
        for name in ('direct-archive','direct-backup'):
            private_directory(keys/name)
        for name,doc in docs.items():
            require(launch.document(keys/name,1<<20)==canonical(doc), 'changed Holder settings')
        _payer(keys,docs[DECLARED]['policy']['payer'],executable)
    return grant


def _selected(cli, view, seats, guard):
    """RPC limits each page to 64. Every page must name the same tip."""
    from .direct_fleet import Pending, same
    rows = [(s['payer'],c) for s in seats for c in s['inputs']]
    for i in range(0,len(rows),64):
        group = rows[i:i+64]
        points = [f"{hash64(c['transactionId'])}:{unsigned(c['index'],32)}" for _,c in group]
        snapshots = []
        guard()
        for node in cli.nodes:
            data = cli.rpc(node,'getPalwAcceptanceReads',dict(reserveBlocks=[],outpoints=points))
            if data['sink'] != view['block'] or unsigned(data['virtualDaa']) != view['virtualDaa']:
                raise Pending('Holder fee selection moved')
            require(data['available'] is True and data['reserveBalances'] == []
                    and [c['outpoint'] for c in data['outpoints']] == points, 'incomplete Holder fee read')
            snapshots.append(data['outpoints'])
        for (payer,source),coin in zip(group,same(snapshots),strict=True):
            require(coin['present'] is True and unsigned(coin['amount']) == source['availableSompi']
                    and unsigned(coin['scriptVersion'],16)==0 and coin['scriptHex']=='76c440'+payer+'88a6'
                    and type(coin['isCoinbase']) is bool, 'different or spent Holder source')
            due = unsigned(coin['blockDaaScore'])+(view['coinbaseSpendMaturity'] if coin['isCoinbase'] else 0)
            require(due <= source['matureDaa'], 'late Holder source maturity')
            if view['daa'] < source['matureDaa']:
                raise Pending('Holder maturity')
    guard()


def _ready(keys, identity):
    """Publish only a complete fixed-size marker. Never replace one."""
    data = bytes.fromhex(hash64(identity))
    if os.path.lexists(keys/READY):
        require(launch.document(keys/READY,64) == data, 'different sealed Holder activation')
        return
    temp = keys/'direct-resident'/('activation-'+identity)
    retained(temp,data)
    try:
        os.link(temp,keys/READY,follow_symlinks=False)
    except FileExistsError:
        require(launch.document(keys/READY,64) == data, 'different sealed Holder activation')
    sync_directory(keys)


def authorize(roots, plan, identities, cli, guard, view, *, lease_id=None):
    """Bind only selected cycle grants and use the normal fee signer and journal."""
    from . import direct_resident as resident
    root = roots[0].parent.parent
    require(roots == [root/f'node-{i+1}'/'keys' for i in range(4)] and len(identities)==4
            and len({v for pair in identities for v in pair}) == 8,
            'different Holder custody')
    service = resident._document(resident._pin(root/'direct-service-plan.json',plan['servicePlanSha256']))
    grant = launch._json(root,service['launch']['directHolder'],4<<20)
    _budget(service,plan,grant)
    if 'publication' in plan:
        from . import direct_publication
        direct_publication.validate(plan,service,grant)
        require(hash64(lease_id) and direct_publication.validate_materials(root,plan)==grant['seats'][0]['payer'],
                'different selected payer for publication')
    # A previous activation can already have spent some of these inputs.
    pending = [seat for keys,seat in zip(roots,grant['seats'],strict=True) if not (keys/READY).exists()]
    if pending:
        require(not any((keys/'direct-holder-installed-v1').exists() and not (keys/READY).exists() for keys in roots),
                'lost activation marker after initial Holder mount')
        _selected(cli,view,pending,guard)
    prepared = []
    for i,(keys,(lease,worker),seat) in enumerate(zip(roots,identities,grant['seats'],strict=True)):
        stage_dir = resident._directory(keys)
        policy = _policy(resident._document(resident._read(root/'after.json')),grant['profile'],seat)
        require(launch.document(keys/DECLARED,1<<20)==canonical(dict(version=1,seat=i,policy=policy)),
                'different Holder limits before signing')
        entries = [dict(assignment=hash64(lease if name==PACKETS[-1] else worker),packet=name,outpoint='ordinary-policy')
                   for name in PACKETS]
        if 'publication' in plan:
            entries.extend(direct_publication.entries(cli,i,keys,plan,policy,lease_id,guard))
        common = dict(genesis=policy['genesis'],maximum_fee_sompi=policy['maximum_fee_per_action_sompi'],entries=entries)
        reviewed = stage_dir/FEES
        retained(reviewed,canonical(common))
        info = resident._call(cli,i,'inspect','--kind','common-fees','--input',reviewed)
        require(info['terms']==common, 'changed ordinary fee bindings')
        identity = resident._receipt(info,'common-fees',False)
        if 'publication' in plan:
            direct_publication.payments(cli,i,keys,plan,policy,lease_id,identity,guard)
        if (keys/READY).exists():
            require(launch.document(keys/READY,64)==bytes.fromhex(identity) and (keys/OPERATION).is_file()
                    and launch.document(keys/FEES,1<<20)==canonical(common)
                    and (stage_dir/'operation-policy.signed').is_file(), 'lost existing Holder permission')
        _,signed = resident._grant(cli,guard,i,stage_dir,'operation-policy',dict(policy,fee_plan=identity),[keys/'ready-fee.seed'])
        prepared.append((keys,common,signed,identity))
    guard()
    for keys,common,signed,_ in prepared:
        retained(keys/FEES,canonical(common))
        retained(keys/OPERATION,signed)
    guard()
    for keys,_,_,identity in prepared:
        _ready(keys,identity)
