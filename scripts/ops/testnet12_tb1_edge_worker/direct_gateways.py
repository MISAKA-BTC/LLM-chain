"""Isolated W10 owner and review gateways, nodes 5 through 8.

resident['gateways'] = {version:1,model:{path,sha256},limits:[...]}.
Version 2 pins the local catalog for all six classes in a long session.
The four entries contain LIMITS only, in owner / three reviewer order.
The owner continues to use the original Job key and journal. The review
operators use their own Genesis operator keys. No key is copied. The
selected lease, signed policies and worker settings do not exist at stage().
"""
from hashlib import blake2b, sha256, sha3_512
import os
from pathlib import Path

from paid_direct_genesis import MAX_WIRE, direct_wire
from paid_direct_genesis import JOB_SIGNERS, MANIFEST, base, operator_id
from protected_claim_observation import hash64, require, unsigned
from testnet12_exec_carriers import network_domain
from testnet12_mad2_payments import canonical, private_directory, retained, sync_directory
from . import direct_launch as launch, direct_resident as resident
from .direct_holder import HOLDER_OPTIONS, PEERS

PLAN = 'direct-gateways-plan.json'
MARKER = 'direct-gateway-v1.json'
READY = 'direct-gateway-ready-v1'
EXTENSION = 'minimal-miner-successors-v3.json'
LIMITS = {'not_before_daa','expires_daa','drain_until_daa','maximum_duties',
          'maximum_signed_bytes','maximum_retry_bytes'}
APPROVAL = 4096+4627  # palw_minimal_review_v1::MAX_APPROVAL_BYTES


def _names(i):
    kind = 'miner' if i==4 else 'review'
    return (f'minimal-{kind}-gateway.json',f'minimal-{kind}-worker.json',
            'autonomous-minimal-owner-policy-v2.json' if i==4 else 'autonomous-minimal-review-policy-v2.json')


def _flag(root, i):
    return f"--palw-tb1-custody-dir={root/f'node-{i+1}'/'gateway'}"


def _seed(root, i):
    return (root/'node-1'/'keys'/JOB_SIGNERS[0] if i==4
            else root/f'node-{i+1}'/'keys'/f'bond-{i}-operator.seed')


def _public(path, executable):
    private_directory(path.parent)
    meta = launch.regular(path)
    require(meta.st_uid == os.geteuid() and meta.st_nlink == 1 and meta.st_size == 32
            and meta.st_mode & 0o777 == 0o600,'invalid gateway key custody')
    seed = resident._read(path,32)
    require(len(seed)==32 and any(seed),'missing gateway signer')
    return base._derive_public_key(executable,seed)


def _records(root, native, topology, plan, *, staged, check_model=True, service=None):
    private_directory(root)
    config = plan['gateways']
    raw = canonical(config)
    pin = dict(path=str(root/PLAN),sha256=sha256(raw).hexdigest())
    profile = hash64(plan['profile'])
    activation = native['minimalGc2Activation']
    from . import direct_models
    fleet = service is not None and 'longRunLimits' in service['launch']
    require(set(config)=={'version','model','limits'} and unsigned(config['version'])==(2 if fleet else 1)
            and type(config['limits']) is list and len(config['limits'])==4
            and len(topology['node'])==8 and native['network']=='devnet-1'
            and activation['publicDeployment'] is False and activation['minimalProfileId']==profile
            and native['genesis']==activation['genesis'] and native['bondCount']==8,
            'expected one W10 owner and three independent review workers')
    if staged:
        require(pin==topology['directGateways'] and launch._session_input(root,pin,1<<20)==raw,
                'changed gateway plan')
    slots = len(plan['job']['original_fee_inputs']) if 'continuationSha256' in plan else 2
    if fleet:
        counts = service['launch']['longRunLimits']['modelJobCounts']
        require('continuationSha256' in plan and counts==service['pin']['modelJobCounts']
                and set(counts)==set(service['models']) and all(unsigned(n)>0 for n in counts.values())
                and plan['model']==service['firstModel'] and slots==counts[plan['model']],
                'changed model coverage or initial Job allowance')
        direct_models.verify(root,native,service,config['model'],check_files=check_model)
        slots = sum(counts.values())
    else:
        path = Path(config['model']['path'])
        require(not (path.name.startswith(direct_models.PREFIX) and path.name.endswith('.json')),
                'unexpected catalog for a single-model gateway')
        if check_model:
            launch.pinned(config['model'])
    minimal = launch._json(root,topology['minimalGc2Activation'],65536)['release']['minimal']
    require(topology['minimalGc2Activation']==dict(path=activation['inputPath'],sha256=activation['inputSha256'])
            and minimal['genesis']==native['genesis'],'wrong Minimal release')
    facts = unsigned(minimal['profile']['meter']['max_facts_bytes'],32)
    wire = launch.document(root/MANIFEST,MAX_WIRE)
    require(direct_wire(wire) and sha256(wire).hexdigest()==native['manifestSha256']
            and facts >= 128,'different direct Genesis or invalid meter')
    holder = launch._json(root,topology['directHolder'],4<<20)
    port = unsigned(holder['seats'][0]['port'],16)
    endpoint = f'127.0.0.1:{port}'
    peer = resident._document(resident._read(root/'node-1'/'keys'/PEERS))
    require(port>=1024 and peer['listen']==endpoint and holder['profile']==profile,
            'gateway must deliver only to the funded first collector')
    seen, rows = set(), []
    executable = base.check_genesis_openssl()
    for i,limits in enumerate(config['limits'],4):
        home = root/f'node-{i+1}'
        private_directory(home)
        args = topology['node'][i]['argv']
        require([a for a in args if a.split('=',1)[0] in HOLDER_OPTIONS]==([_flag(root,i)] if staged else [])
                and [a for a in args if a.split('=',1)[0]=='--appdir']==[f"--appdir={home/'p2-db'}"]
                and '--archival' in args and '--utxoindex' in args, 'missing or duplicate gateway custody')
        require(set(limits)==LIMITS and all(unsigned(v) >= 0 for v in limits.values()),'unknown gateway limits')
        minimum = APPROVAL+(facts+20 if i==4 else 8)
        require(limits['not_before_daa'] <= unsigned(plan['job']['not_before_daa'])
                < unsigned(plan['job']['expires_daa']) <= limits['expires_daa'] <= limits['drain_until_daa'] < 2**64-1
                and slots <= limits['maximum_duties'] <= 4096
                and minimum*limits['maximum_duties'] <= limits['maximum_signed_bytes']
                and limits['maximum_signed_bytes']*20 <= limits['maximum_retry_bytes'],
                'gateway cannot cover its original time, replay or retry envelope')
        public = _public(_seed(root,i),executable)
        offset = 10644+5184*(i+1)
        require(len(public)==2592 and any(public) and public not in seen
                and (i==4 or wire[offset:offset+2592]==public), 'different Genesis review signer or repeated gateway key')
        seen.add(public)
        address = blake2b(public,key=b'kaspa-pq-v2/address/mldsa87').hexdigest()
        marker = dict(version=1,genesis=hash64(native['genesis']),profile=profile,seat=i,planSha256=pin['sha256'])
        gateway = dict(version=2 if i==4 else 3,genesis=marker['genesis'],profile=profile,collectors=[endpoint])
        worker = dict(version=gateway['version'],genesis=marker['genesis'],profile=profile,model=config['model']['path'])
        if i==4:
            worker.update(owner=address,ownerSeed=str(_seed(root,i)))
        else:
            worker.update(operator=operator_id(public).hex(),workerSeed=str(_seed(root,i)))
        policy = dict(version=3 if i==4 else 2,network=network_domain('devnet-1',native['genesis']).hex(),
                      genesis=native['genesis'],consensus_params=native['consensusParamsId'],
                      consensus_schedule=native['consensusScheduleId'],gc2_profile=hash64(native['isolatedGc2']['profileId']),
                      fast_final_profile=profile,worker=address,**limits)
        directory = home/'gateway'
        stage_dir = home/'direct-gateway-setup'
        if staged:
            private_directory(directory)
            require(resident._read(directory/MARKER,4096)==canonical(marker),'gateway marker mismatch')
        else:
            require(not os.path.lexists(directory) and not os.path.lexists(stage_dir),'existing gateway or signing records')
        rows.append((i,directory,stage_dir,marker,gateway,worker,policy,public))
    return pin,rows


def stage(root, paid, installed, topology, *, plan, service=None):
    """Call after direct_holder.stage, before final launch pins. No signatures."""
    require('directGateways' not in topology and 'directGateways' not in paid['launch']
            and all(paid['launch'][k]==installed[k] for k in launch.IDENTITY),
            'repeated staging or different W10 identity')
    pin,rows = _records(root,installed,topology,plan,staged=False,service=service)
    retained(root/PLAN,canonical(plan['gateways']))
    for i,directory,_,marker,*_ in rows:
        directory.mkdir(mode=0o700)
        retained(directory/MARKER,canonical(marker))
        topology['node'][i]['argv'].append(_flag(root,i))
    topology['directGateways'] = paid['launch']['directGateways'] = pin
    return pin


def _binding(marker,packets):
    return sha256(canonical(marker)+b''.join(sha256(p).digest() for p in packets)).digest()


def _check(row, lease, plan):
    i,directory,stage_dir,marker,gateway,worker,policy,public = row
    names = _names(i)
    require(not any(os.path.lexists(directory/name) for name in (
        *_names(5 if i==4 else 4),'gc2-panel-gateway.json','common-fees.json','ready-fees.json',
        'successor-peers.json','direct-holder-v1.json','managed-court-archives-v1.json','role-key-relay-v1.json')),
        'foreign duty in gateway custody')
    if not os.path.lexists(directory/READY):
        require(not os.path.lexists(stage_dir/'ready') and not os.path.lexists(directory/'direct-gateway-installed-v1')
                and not any(os.path.lexists(directory/name) for name in (*names,EXTENSION)),
                'lost gateway activation or incomplete installation')
        return False
    private_directory(stage_dir)
    packets = [resident._read(directory/name,size) for name,size in zip(names,(4096,8192,32768),strict=True)]
    ready = _binding(marker,packets)
    require(launch.document(directory/READY,32)==ready==launch.document(stage_dir/'ready',32)
            and os.path.samefile(stage_dir/'ready',directory/READY)
            and packets[0]==canonical(gateway),'changed gateway activation')
    installed = directory/'direct-gateway-installed-v1'
    require(not os.path.lexists(installed) or launch.document(installed,32)==ready,'different gateway mount')
    saved = hash64(resident._document(resident._read(stage_dir/'lease.json'))['lease'])
    require(lease is None or lease==saved,'gateway lease changed')
    if i==4:
        worker = dict(worker,leases=[saved])
    require(canonical(worker)==packets[1],'different gateway worker')
    cfg = sha3_512(b'MISAKA/autonomous-worker-configuration/v1'+packets[1]).hexdigest()
    signed = resident._document(packets[2])
    require(canonical(signed['terms'])==canonical(dict(policy,worker_configuration=cfg))
            and signed['verification_key_hex']==public.hex()
            and packets[2]==resident._read(stage_dir/'worker-policy.signed',32768)
            and sha256(packets[2]).digest()==resident._read(stage_dir/'worker-policy.verified',32),
            'changed worker policy or signing record')
    extra = (_extension(plan,_bound(directory.parent.parent,plan),signed['terms']) if i==4 else None)
    if extra:
        data = resident._read(directory/EXTENSION,32768)
        require(data==resident._read(stage_dir/'miner-successors.signed',32768)
                and sha256(data).digest()==resident._read(stage_dir/'miner-successors.verified',32)
                and canonical(resident._document(data)['terms'])==canonical(extra)
                and resident._document(data)['verification_key_hex']==public.hex(),'changed miner successor permission')
    else:
        require(not os.path.lexists(directory/EXTENSION),'unexpected miner successor permission')
    return True


def validate(root, manifest, topology, pin):
    auth = manifest['directService']
    plan = launch._json(root,dict(path=str(root/'direct-resident-plan.json'),sha256=auth['residentSha256']),32<<20)
    service = launch._json(root,dict(path=str(root/'direct-service-plan.json'),sha256=auth['serviceSha256']),32<<20)
    require(plan['servicePlanSha256']==auth['serviceSha256'] and manifest['directGateways']==topology['directGateways']
            ==service['launch']['directGateways'] and service['launch']['directHolder']==topology['directHolder'],
            'different gateway launch or service plan')
    _,rows = _records(root,pin,topology,plan,staged=True,service=service)
    for row in rows:
        _check(row,None,plan)
    return plan['gateways']


def _inspect(cli, i, stage_dir, name, kind, data):
    path = stage_dir/name
    retained(path,data)
    info = resident._call(cli,i,'inspect','--kind',kind,'--input',path)
    require(info['path']==str(path) and canonical(info['terms'])==data
            and resident._read(path,8192)==data,'native inspection changed gateway settings')
    return resident._receipt(info,kind,False)


def _extension(plan, origin, terms):
    job = plan['job']
    maximum = unsigned(job['maximum_successor_generations'],16)
    if maximum==0:
        return None
    require('continuationSha256' in plan and maximum <= plan['lease']['maximum_successor_generations'],
            'missing original owner successor mandate')
    fields = ('genesis','consensus_params','consensus_schedule','worker_configuration','not_before_daa','expires_daa')
    return dict(version=3,**{key:terms[key] for key in fields},profile=plan['profile'],owner=terms['worker'],
                scope=dict(initial_assignment=hash64(origin['assignment']),initial_authority=hash64(origin['initialAuthority']),
                           maximum_successor_generations=maximum,first_sequence=plan['lease']['first_sequence'],
                           end_sequence_exclusive=plan['lease']['end_sequence_exclusive']))


def _bound(root, plan):
    origin = resident._document(resident._read(root/'direct-resident-origin.json'))
    require(origin['kind']=='resident' and canonical(plan)==resident._pin(root/'direct-resident-plan.json',origin['planSha256']),
            'different gateway resident plan or start')
    return origin


def authorize(root,plan,lease_id,cli,guard):
    """After the selected start and identical native lease derivations on four Holders."""
    guard()
    lease_id = hash64(lease_id)
    origin = _bound(root,plan)
    service = resident._document(resident._pin(root/'direct-service-plan.json',plan['servicePlanSha256']))
    manifest = service['launch']
    topology = launch._json(root,manifest['topology'],1<<20)
    native = resident._document(resident._read(root/'after.json'))
    require(all(native[k]==manifest[k] for k in launch.IDENTITY)
            and manifest['directGateways']==topology['directGateways'] and manifest['directHolder']==topology['directHolder'],
            'gateway activation outside pinned launch')
    new = any(not os.path.lexists(root/f'node-{i+1}'/'gateway'/READY) for i in range(4,8))
    _,rows = _records(root,native,topology,plan,staged=True,check_model=new,service=service)
    pending = [row for row in rows if not _check(row,lease_id,plan)]
    if not pending:
        return
    source = root/'node-1'/'keys'/'direct-resident'/'native-lease.json'
    lease = resident._call(cli,0,'inspect','--kind','native-lease','--input',source)
    derived = lease['terms']['derived_lease']
    require(resident._receipt(lease,'native-lease',False)==lease_id and derived['version']==3
            and derived['role_epoch']==1 and derived['profile']==plan['profile']
            and derived['source_anchor']==origin['initialSourceAnchor'] and derived['role_assignment']==origin['assignment']
            and all(resident._document(resident._read(root/f'node-{i+1}'/'keys'/'direct-resident'/'native-lease.json'))
                    ['derived_lease']==derived for i in range(4)), 'different gateway lease or selected authority')
    raw = resident._pin(root/'direct-job-materials.borsh',plan['materialsSha256'])
    require(raw[705:3297]==rows[0][-1] and raw[321:385].hex()==plan['model'],
            'gateway accounting owner or model differs from approved Job')
    prepared = []
    for row in pending:
        i,directory,stage_dir,marker,gateway,worker,policy,public = row
        guard()
        stage_dir.mkdir(mode=0o700,exist_ok=True)
        private_directory(stage_dir)
        retained(stage_dir/'lease.json',canonical(dict(lease=lease_id)))
        kind = 'miner' if i==4 else 'review'
        if i==4:
            worker = dict(worker,leases=[lease_id])
        gateway_raw,worker_raw = canonical(gateway),canonical(worker)
        names = _names(i)
        _inspect(cli,i,stage_dir,names[0],kind+'-gateway',gateway_raw)
        cfg = _inspect(cli,i,stage_dir,names[1],kind+'-worker-settings',worker_raw)
        require(cfg==sha3_512(b'MISAKA/autonomous-worker-configuration/v1'+worker_raw).hexdigest(),
                'different worker byte identity')
        terms = dict(policy,worker_configuration=cfg)
        _,packet = resident._grant(cli,guard,i,stage_dir,'worker-policy',terms,[_seed(root,i)])
        require(resident._document(packet)['verification_key_hex']==public.hex(),'worker signer differs from original')
        extension = _extension(plan,origin,terms) if i==4 else None
        if extension:
            _,extension = resident._grant(cli,guard,i,stage_dir,'miner-successors',extension,[_seed(root,i)])
            require(resident._document(extension)['verification_key_hex']==public.hex(),'successor owner changed')
        prepared.append((row,(gateway_raw,worker_raw,packet),extension))
    # Do not expose any worker before all remaining grants have been inspected.
    guard()
    for row,packets,extension in prepared:
        i,directory,stage_dir,marker,*_ = row
        require(resident._read(directory/MARKER,4096)==canonical(marker),'changed marker before gateway activation')
        for name,raw in zip(_names(i),packets,strict=True):
            retained(directory/name,raw)
        if extension:
            retained(directory/EXTENSION,extension)
    for row,packets,_ in prepared:
        guard()
        i,directory,stage_dir,marker,*_ = row
        retained(stage_dir/'ready',_binding(marker,packets))
        os.link(stage_dir/'ready',directory/READY,follow_symlinks=False)
        sync_directory(directory)
        require(_check(row,lease_id,plan),'gateway failed after activation')
