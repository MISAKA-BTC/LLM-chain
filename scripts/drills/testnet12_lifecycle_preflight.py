"""Read-only four-observer paid lifecycle preflight for four or eight candidates. Use --run-directory with an existing
isolated run, --candidate with its fixed binary manifest, and --launch-manifest with
the ordinary paid_autonomous_four manifest. Without live RPC, static findings remain
available. Exit 2 means a prerequisite is missing, refused, or currently unobservable.
No node startup, wallet signing, inference, reservation, or submission is requested.
"""
import argparse
import hashlib
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import shutil
import subprocess

from misaka_wrpc_json import WsRpc
from paid_autonomous_four import (
    check_role_release_argv, check_role_release_metadata, checked_file, observation_indices, prepare, read, role_release_pin,
)
from paid_cycle_capacity import analyze as analyze_cycle_capacity
from palw_devnet_live import native_view
from palw_fleet_pin import SelectionLost, identity, selected as selected_header
from protected_claim_observation import hash64
from rfc12_acceptance_observe import sha256_file

ROOT = Path(__file__).resolve().parents[2]
FLOOR = 12 * 1024**3
ENTRYPOINTS = {
    'model': 'misaka/apps/cli/src/mad2_vote.rs',
    'capital': 'misaka/apps/cli/src/paid_submission/capital.rs',
    'miner.next': 'misaka/apps/cli/src/paid_submission/miner_series.rs',
    'panel': 'misaka/apps/cli/src/paid_submission/selected_replay.rs',
    'final.award': 'misaka/apps/cli/src/paid_submission/selected_award.rs',
    'role.next': 'kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/deferred.rs',
    'restart': 'misaka/apps/cli/src/paid_submission/registration_resume.rs',
    'maturity': 'consensus/core/src/palw_state_v2/moe3_award/maturity.rs',
    'market': 'consensus/core/src/palw_model_market_v1/moe3/trade.rs',
}


def require(ok, why):
    if not ok:
        raise ValueError(why)


def integer(value, label, low=0):
    require(type(value) is int and low <= value < 2**64, f'invalid {label}')
    return value


def point(row):
    txid = row['transactionId']
    require(isinstance(txid, str) and re.fullmatch('[0-9a-f]{128}', txid), 'invalid transaction ID')
    index = integer(row['index'], 'outpoint index')
    require(index < 2**32, 'invalid outpoint index')
    return txid, index


def inspect_candidate(candidate):
    commit = candidate['sourceCommit']
    require(re.fullmatch('[0-9a-f]{40}', commit), 'expected full source commit')
    require('workspace' in candidate and 'nodeBinary' in candidate and 'cliBinary' in candidate, 'candidate lock must pin a single checkout, native node and CLI; a wallet-only correction cannot start four nodes')
    workspace = Path(candidate['workspace'])
    resolved = subprocess.check_output(['git', '-C', workspace, 'rev-parse', '--verify', 'HEAD'], text=True).strip()
    require(resolved == commit, 'candidate checkout does not match manifest')
    for path in ENTRYPOINTS.values():
        subprocess.run(['git', '-C', workspace, 'cat-file', '-e', f'{commit}:{path}'], check=True, capture_output=True)
    node, cli = [checked_file(candidate[name]) for name in ('nodeBinary', 'cliBinary')]
    params = candidate['profile']
    require(len(params) == 4 and params[0] == 'devnet-1' and sha256_file(Path(params[1])) == params[2], 'paid profile mismatch')
    role_args, role_metadata = role_release_pin(candidate.get('roleReleaseV2'), candidate['genesis'])
    native = json.loads(subprocess.check_output([node, '--print-paid-devnet-genesis', *params, *role_args], timeout=90))
    check_role_release_metadata(native, role_metadata)
    require(native['network'] == params[0] and native['manifestSha256'] == params[2] and native['genesis'] == candidate['genesis']
            and native['consensusParamsId'] == candidate['params'] and native['consensusScheduleId'] == candidate['schedule']
            and native['build']['sourceCommit'] == commit and native['build']['privateIntegrationConfig'] is True, 'native candidate pins differ')
    require(commit in subprocess.check_output([cli, '--version'], text=True, timeout=30).split(), 'CLI embedded version differs')
    return dict(commit=commit, genesis=native['genesis'], releaseProfileSha256=sha256_file(Path(params[3])), sourceEntries=ENTRYPOINTS)


def jobs(run, candidate):
    source = read(run/'two-fresh-job-inputs.json')
    plans = read(run/'miner-worker-preparation/requirements-v2.json')
    require(plans['genesis'] == source['genesis'] == candidate['genesis'], 'job package genesis differs')
    require(sha256_file(Path(source['artifact'])) == source['sha256'] and Path(source['tokenizer']).is_file(),
            'local artifact or tokenizer missing/changed')
    require(len(source['jobs']) == len(plans['roles']) >= 2, 'expected at least two separate job plans')
    rows = []
    for item, role in zip(source['jobs'], plans['roles']):
        geometry = item['geometry']
        require(item['sha256'] == role['jobSha256'] == sha256_file(Path(item['job']))
                and Path(item['job']).resolve() == Path(role['job']).resolve(), 'job opening changed')
        require(geometry == role['resourceGeometry'] and geometry['genesis'] == source['genesis']
                and geometry['jobTokenIds'] == role['tokenIds'], 'job geometry differs')
        window = role['window']
        start, panel, final = (integer(window[k], k) for k in ('latestExecCloseDaa', 'panelReleaseDaa', 'latestPossibleFinalDaa'))
        require(start < panel <= final < integer(role['deadlineExclusive'], 'miner deadline'), 'invalid declared original job windows')
        rows.append(dict(sha256=item['sha256'], slot=integer(role['slot'],'slot'), selector=role['selector'],
                         model=geometry['class'], descriptor=geometry['descriptor'], window=window,
                         reservedBytes=integer(geometry['winnerReservedBytes'],'stock',1),
                         directComputeMass=integer(geometry['directComputeMass'],'compute mass',1),
                         directTransientMass=integer(geometry['directTransientMass'],'transient mass',1)))
    require(len({r['sha256'] for r in rows}) == len(rows), 'jobs repeat an input')
    return dict(jobs=rows, artifactSha256=source['sha256'], tokenizerSha256=sha256_file(Path(source['tokenizer'])),
                candidateAtPreparation=source['candidate'], geometryProvenance='retained-inputs-only; native quote required')


def inventory(run, candidate):
    sources = {}
    labels = {}
    for name in ('worker','holder','successor-holder'):
        receipt = read(run/f'{name}-fee-outputs-confirmed.json')
        require(receipt['genesis'] == candidate['genesis'] and len(receipt['nodes']) in (4,8), 'wrong fee allocation provenance')
        for row in receipt['outputs']:
            key = point(row)
            label = row['label']
            require(isinstance(label,str) and label and label not in labels and key not in sources,
                    'duplicate outpoint or purpose across worker/holder generations')
            require(row['address'] and integer(row['amountSompi'], 'allocated amount',1), 'invalid allocation')
            sources[key] = row
            labels[label] = row
    requirements=read(run/'miner-worker-preparation/requirements-v2.json')
    protected={point(p) for p in requirements['protectedOutpoints']}
    require(sources.keys().isdisjoint(protected),'allocated source aliases a protected bond or retained fee input')
    for role in requirements['requirements']:
        row = labels[role['label']]
        require(row['address'] == role['address'] and row['amountSompi'] == role['allocationTargetSompi']
                and 0 < integer(role['feeCapSompi'], 'fee cap') < row['amountSompi'], 'payer, allocation or finite fee cap differs')
    return sources


def quoted_series(report, checkpoint, expected_jobs):
    require(report['outcome'] == 'finite_series_unsigned_preflight' and report['signatures'] == 0
            and report['privateKeyReads'] == 0 and report['submitted'] is False, 'not a native unsigned quote')
    require(report['genesis']==checkpoint['genesis'], 'quote covers a different genesis')
    same_cut((report['sink'], report['stateParent'])==(checkpoint['block'],checkpoint['parent']), 'native quote cut changed')
    require(report['capacity']['stateRoot']==checkpoint['parentStateRoot'] and
            report['capacity']['stateParent']==checkpoint['parent'], 'native quote capacity root differs')
    jobs = report['jobs']
    require(len(jobs) == expected_jobs and len({(json.dumps(j['assignment'],sort_keys=True),j['slot']) for j in jobs}) == len(jobs)
            and [j['job'] for j in jobs] == list(range(len(jobs))), 'native quote omits/repeats a job')
    roots = set()
    for j in jobs:
        require(j['funding'], 'job without reviewed funding inputs')
        for fee in j['funding']:
            key = point(fee['outpoint'])
            require(key not in roots and fee['coinSelection'] == 'exact-authorized-input'
                    and 0 < integer(fee['maximumFeeSompi'], 'fee cap') < integer(fee['inputSompi'],'funding amount'), 'fee alias or unbounded funding')
            roots.add(key)
    return jobs


def ordinary_capacity(capacity, checkpoint, count):
    require(capacity.get('stateParent')==checkpoint['parent'] and capacity.get('stateRoot')==checkpoint['parentStateRoot'],
            'ordinary capacity was not measured on the same selected state')
    require(capacity['status']=='future-demands-pending' and capacity['refusal'] is None and capacity['fullSeriesAdmissionProven'] is False
            and capacity['fixedInputBoundsComplete'] is True and capacity['currentNativeAdmissionStillRequired'] is True
            and capacity['runtimeRecheck']=='ordinary-exec-registration-before-signing' and
            capacity['reservationsCreated']==0 and capacity['signatures']==0,'ordinary series lacks bounded native registration guards')
    rows=capacity['jobs']
    require(len(rows)==count and [j['job'] for j in rows]==list(range(count)), 'ordinary quote omits or repeats a job')
    total=0
    bounds=[]
    rooms=[]
    for j in rows:
        status=j['status']
        require(status in ('selected-state-lower-bound','exact-native-admission') and
                j['selectedCapacityVerified'] is (status=='exact-native-admission') and
                j['currentNativeAdmissionStillRequired'] is True, 'unknown selected-state demand or missing current guard')
        demand=j['minimum']
        stock=integer(demand['stockBytes'],'stock',1)
        limit=integer(j['stockLimitBytes'],'stock limit',1)
        occupied = [j['unassignedBytes'], j['assignedBytes']]
        require(all(isinstance(n, str) and n.isascii() and n.isdecimal() for n in occupied),
                'invalid native stock counter')
        used = sum(map(int, occupied))
        require(0<=used<=limit and stock<=limit-used, 'job stock and current reservations exceed native limit')
        for key in ('compute_mass','transient_mass','verification_units'):
            require(integer(demand['service'][key],key,1)<=integer(j['serviceCapacity'][key],key,1),'service demand exceeds native limit')
        require((j['upper']==demand if status=='exact-native-admission' else j['upper'] is None),
                'ordinary quote conflates future and exact demand')
        bounds.append(dict(job=j['job'],status=status,minimum=demand,registrationStatus=j['registrationStatus']))
        total+=stock;rooms.append(limit-used)
    concurrent=capacity['concurrentLowerBound']
    peak=dict(compute_mass=max(b['minimum']['service']['compute_mass'] for b in bounds),
              transient_mass=max(b['minimum']['service']['transient_mass'] for b in bounds),
              verification_units=sum(b['minimum']['service']['verification_units'] for b in bounds))
    require(capacity['requestedBytes']==total and concurrent['stockBytes']==total and concurrent['service']==peak
            and concurrent['basis']=='if-known-jobs-overlap-at-current-selected-state' and concurrent['knownJobs']==count
            and concurrent['overlapEstablished'] is False and concurrent['selectsNoFutureWindow'] is True,
            'shared stock, verification or Mass does not match the native prospective demand')
    require(capacity['exactJobs']==sum(r['status']=='exact-native-admission' for r in rows),
            'ordinary exact-job count differs from selected registrations')
    return dict(conditional=True,fixedInputBoundsComplete=True,runtimeRecheck=capacity['runtimeRecheck'],
                jobs=bounds,fullSeriesAdmissionProven=False,reservationsCreated=0,stateParent=checkpoint['parent'],
                stateRoot=checkpoint['parentStateRoot'],requestedBytes=total,limitBytes=integer(capacity['limitBytes'],'limit',1),
                currentMinimumRoomBytes=min(rooms),prospectiveOverlap=concurrent,
                allMinimumStockFitsIfConcurrent=total<=min(rooms))


def check_capacity(capacity, checkpoint, count):
    require(isinstance(capacity,dict), 'normal node has no combined native capacity quote for this profile')
    if capacity.get('profile')=='ordinary-paid':
        return ordinary_capacity(capacity,checkpoint,count)
    require(capacity['stateParent'] == checkpoint['parent'] and capacity['stateRoot'] == checkpoint['parentStateRoot']
            and capacity['reservationsCreated'] == 0 and capacity['signatures'] == 0, 'capacity provenance differs')
    require(len(capacity['jobs']) == count and [j['job'] for j in capacity['jobs']] == list(range(count)),
            'combined quote omits or duplicates job')
    require(capacity['refusal'] is None, f"native shared capacity refused: {capacity['refusal']}")
    require(capacity['currentNativeAdmissionStillRequired'] is True, 'ordinary runtime admission guard missing')
    requested = integer(capacity['requestedBytes'],'requested bytes',1)
    limit = integer(capacity['limitBytes'],'stock limit',1)
    require(int(capacity['unassignedBytes']) >= 0 and int(capacity['assignedBytes']) >= 0 and
            requested + int(capacity['assignedBytes']) + int(capacity['unassignedBytes']) <= limit, 'aggregate stock exceeds native limit')
    result=dict(requestedBytes=requested, limitBytes=limit, prospectivePhases=capacity.get('prospectivePhases'),
                stateParent=checkpoint['parent'],stateRoot=checkpoint['parentStateRoot'],reservationsCreated=0)
    if capacity['status']=='future-demands-pending':
        require(0<integer(capacity['unresolvedJobs'],'unresolved jobs')<=count and capacity['fullSeriesAdmissionProven'] is False
                and capacity.get('fixedInputBoundsComplete') is True and capacity.get('runtimeRecheck')=='ordinary-exec-registration-before-signing',
                'conditional wait lacks complete fixed-input bounds or the native ordinary runtime guard')
        bounds=[]
        for row in capacity['jobs']:
            if row['status']=='exact-current-native-demand':
                require(isinstance(row.get('quote'),dict) and row['quote'], 'missing current native demand')
                continue
            minimum=row.get('minimum')
            require(isinstance(minimum,dict) and integer(minimum['stockBytes'],'fixed-job material',1)
                    and all(integer(minimum['service'][key],key,1) for key in ('compute_mass','transient_mass','verification_units')),
                    'pending job omits known service or material bounds')
            bounds.append(dict(job=row['job'],status=row['status'],minimum=minimum))
        require(bounds,'conditional quote does not identify unresolved jobs')
        return dict(result,conditional=True,fixedInputBoundsComplete=True,runtimeRecheck=capacity['runtimeRecheck'],
                    jobs=bounds,fullSeriesAdmissionProven=False)
    require(capacity['status']=='exact-prospective-set-fits' and capacity['fullSeriesAdmissionProven'] is True
            and capacity['unresolvedJobs']==0 and capacity['prospectivePhases'] is not None and
            all(j['status']=='exact-current-native-demand' for j in capacity['jobs']), 'unknown or incomplete native capacity quote')
    return dict(result,conditional=False,fullSeriesAdmissionProven=True)


def node_path(node, flag):
    values=[Path(v.split('=',1)[1]) for v in node['argv'] if v.startswith('--'+flag+'=')]
    require(len(values)==1 and values[0].is_absolute(), f'node needs one absolute {flag}')
    return values[0].resolve()


def distinct_paths(paths, label):
    resolved=[]
    for raw in paths:
        path=Path(raw)
        require(path.is_absolute(), f'{label} path must be absolute')
        path=path.resolve()
        require(all(path!=other and path not in other.parents and other not in path.parents for other in resolved),
                f'{label} paths alias or overlap')
        resolved.append(path)
    return resolved


def configured_nodes(run, candidate=None):
    topology=read(run/'local-nodes.json')
    role_pin=topology.get('roleReleaseV2')
    if candidate is not None:
        require(candidate.get('roleReleaseV2')==role_pin, 'candidate and configured topology ROLE release pins differ')
        if role_pin is not None:
            require(topology.get('profile')==candidate['profile'], 'candidate and configured topology base profiles differ')
    role_args,_=role_release_pin(role_pin, None if candidate is None else candidate['genesis'])
    nodes=topology['node']
    require(isinstance(nodes,list) and len(nodes) in (4,8), 'expected four or eight configured candidate nodes')
    for node in nodes:
        check_role_release_argv(node['argv'], role_args)
        if role_args:
            require(node['argv'][:5]==['--paid-devnet-node', *topology['profile']],
                    'configured node does not select the pinned base profile')
    ports=[integer(node['ports']['json'],'RPC port',1) for node in nodes]
    require(len(set(ports))==len(nodes) and all(p<65536 for p in ports),'candidate RPC ports repeat or are invalid')
    distinct_paths([node_path(n,'appdir') for n in nodes], 'node database')
    distinct_paths([node_path(n,'palw-tb1-custody-dir') for n in nodes], 'holder custody')
    return nodes


def managed_archive_budget(nodes, genesis, job_rows):
    require(job_rows and len(nodes) in (4,8), 'archive budget requires the original jobs and candidate layout')
    require(len(nodes)==4 or len(job_rows)==2, 'eight-candidate archive layout requires the two original jobs')
    expected_pairs=len(job_rows) if len(nodes)==4 else 1
    largest=max(integer(row['reservedBytes'],'job archive bytes',1) for row in job_rows)
    projected={}
    all_paths=[]
    for node in nodes:
        archives=read(node_path(node,'palw-tb1-custody-dir')/'managed-court-archives-v1.json')
        require(archives['genesis']==genesis and
                integer(archives['maximum_live_claims'],'live claim limit',1)>=len(job_rows) and
                integer(archives['maximum_total_claims'],'total claim limit',1)>=len(job_rows) and
                isinstance(archives['pairs'],list) and len(archives['pairs'])==expected_pairs,
                'managed Court archive scope is too small for this finite run')
        require(largest<=integer(archives['maximum_payload_bytes_per_claim'],'archive payload limit',1),
                'managed archive cannot hold an original job')
        # A four-node holder can host two writers; the eight-candidate layout uses
        # one writer per holder. Every declared primary and backup is a real copy.
        for pair in archives['pairs']:
            paths=[pair[name] for name in ('directory','backup')]
            all_paths.extend(paths)
            for path in paths:
                projected[Path(path).resolve()]=largest
    distinct_paths(all_paths,'Court primary/backup')
    return projected


def database_usage(nodes):
    import os
    seen=set()
    rows=[]
    for index,node in enumerate(nodes):
        root=node_path(node,'appdir')
        require(root.is_dir(),'configured candidate database directory missing')
        logical=physical=files=0
        for parent,dirs,names in os.walk(root):
            require(not any((Path(parent)/d).is_symlink() for d in dirs),'database directory contains a symlink')
            for name in names:
                path=Path(parent)/name
                require(not path.is_symlink(),'database file contains a symlink')
                try:
                    stat=path.stat()
                except FileNotFoundError:
                    # A live RocksDB compaction can retire a file during observation.
                    # Volume free space remains the admission bound.
                    continue
                identity=(stat.st_dev,stat.st_ino)
                if identity in seen:
                    continue
                seen.add(identity)
                logical+=stat.st_size
                physical+=stat.st_blocks*512
                files+=1
        rows.append(dict(node=index,path=str(root),logicalBytes=logical,physicalBytes=physical,files=files))
    return rows


def disk_report(run, inputs, nodes=None):
    import hashlib
    import os
    nodes=configured_nodes(run) if nodes is None else nodes
    posted=read(run/'two-fresh-job-inputs.json')
    model=read(run/'smol-devnet-candidate.json')
    acq=run/'model-acquisition-preparation'
    size=Path(posted['artifact']).stat().st_size
    require(size>0 and sha256_file(Path(posted['artifact']))==posted['sha256'], 'fixed model artifact differs')
    projected={}
    if (acq/'policy.json').is_file():
        fetch=read(acq/'policy.json')
        require(fetch['whole_container'] is True and size==fetch['max_file_bytes'],'model storage budget differs')
        domain=hashlib.blake2b((8).to_bytes(8,'little')+b'devnet-1'+bytes.fromhex(posted['genesis']),
                               key=b'misaka-palw/attempt-v2/network-domain/v1').hexdigest()
        cached=Path(fetch['cache_dir'])/domain/model['classId']/(model['inventoryRoot']+'.palwtir')
        served=acq/'provider/containers'/domain/model['classId']/model['inventoryRoot']/'model.palwtir'
        for path in (cached,served):
            if path.is_file():
                require(path.stat().st_size==size and sha256_file(path)==posted['sha256'],'retained model differs')
            else:
                projected[path.resolve()]=size
    archives=managed_archive_budget(nodes,posted['genesis'],inputs['jobs'])
    provider=(run/'panel-worker-preparation/provider/received-material').resolve()
    launch=run/'panel-worker-preparation/provider/panel-provider-launch.json'
    if launch.is_file():
        argv=read(launch)['argv']
        options=[argv[i+1] for i,value in enumerate(argv[:-1]) if value=='--received-material-dir']
        require(len(options)==1 and Path(options[0]).is_absolute() and Path(options[0]).resolve()==provider,
                'Panel provider archive storage differs from the reviewed run')
    distinct_paths([*projected,*archives,provider],'model/Court/provider storage')
    projected.update(archives)
    provider_bytes=sum(integer(row['reservedBytes'],'Panel provider archive bytes',1) for row in inputs['jobs'])
    projected[provider]=provider_bytes
    databases=database_usage(nodes)
    volumes={}
    configured_floor=integer(read(run/'functional-clock-settings.json')['freeFloorBytes'],'local disk floor',1)
    require(configured_floor>=FLOOR,'configured disk reserve below project floor')
    paths=[(run,0),*((Path(row['path']),0) for row in databases),*projected.items()]
    for path,amount in paths:
        existing=path
        while not existing.exists():
            existing=existing.parent
        device=os.stat(existing).st_dev
        slot=volumes.setdefault(device,dict(freeBytes=shutil.disk_usage(existing).free,projectedBytes=0,
                                            floorBytes=configured_floor if device==os.stat(run).st_dev else 0))
        slot['projectedBytes']+=amount
    for row in volumes.values():
        require(row['freeBytes']>=row['projectedBytes']+row['floorBytes'],f'insufficient model/Court/retention space: {row}')
    return dict(volumes=volumes,uniqueMaterialPaths=len(projected),candidateDatabases=databases,
                existingDatabasePhysicalBytes=sum(row['physicalBytes'] for row in databases),
                panelProviderArchive=dict(path=str(provider),projectedBytes=provider_bytes),
                scope='configured floor, all candidate databases, model copies, distinct Court primary/backup paths and the separate Panel provider archive; existing bytes are already charged to measured free space; runtime RSS measured separately')


class CutMoved(ValueError):
    """Discard all ledger observations from this attempt and re-read the fleet."""


def same_cut(ok, message):
    if not ok:
        raise CutMoved(message)


def peer_map(peers, read_one):
    require(len(peers) == 4 and len({id(p) for p in peers}) == 4, 'four distinct connections required')
    with ThreadPoolExecutor(max_workers=4) as pool:
        return list(pool.map(read_one, peers))


def candidate_connections(peers, candidate, deadline=None):
    import ipaddress
    require(len(peers) in (4,8) and len({id(peer) for peer in peers})==len(peers),
            'four or eight distinct candidate connections required')
    def inspect(peer):
        before=identity(peer)
        connected=peer.call('getConnectedPeerInfo')['peerInfo']
        dag=peer.call('getBlockDagInfo')
        after=identity(peer)
        same_cut(before==after,'candidate identity or import generation changed')
        require((before['genesis'],before['params'],before['schedule'])==
                (candidate['genesis'],candidate['params'],candidate['schedule']),'candidate fleet profile mismatch')
        if deadline is not None:
            require(integer(dag['virtualDaaScore'],'candidate virtual DAA')<deadline,'original EXEC window elapsed')
        for row in connected:
            address=row['address']
            require(isinstance(address['ip'],str) and ipaddress.ip_address(address['ip']).is_loopback
                    and integer(address['port'],'connected peer port',1)<65536,
                    'candidate peer address is not an isolated loopback endpoint')
        adjacent=[row['id'] for row in connected]
        require(adjacent and len(set(adjacent))==len(adjacent),'candidate has no peers or duplicate connections')
        return dict(before,connectedPeers=sorted(adjacent),connectedAddresses=[row['address'] for row in connected],
                    virtualDaa=dag['virtualDaaScore'])
    with ThreadPoolExecutor(max_workers=len(peers)) as pool:
        rows=list(pool.map(inspect,peers))
    ids={row['peer'] for row in rows}
    require(len(ids)==len(peers),'candidate peer identities repeat')
    for row in rows:
        adjacent=set(row['connectedPeers'])
        require(adjacent<=ids-{row['peer']},'candidate connects outside the isolated fleet')
        if len(peers)==8:
            require(adjacent==ids-{row['peer']},'eight-candidate full mesh is incomplete')
    reached={rows[0]['peer']}
    while True:
        expanded=reached|{peer for row in rows if row['peer'] in reached for peer in row['connectedPeers']}
        if expanded==reached:break
        reached=expanded
    require(reached==ids,'candidate fleet is disconnected')
    return dict(candidates=len(rows),nodes=rows,fullMesh=all(len(row['connectedPeers'])==len(peers)-1 for row in rows))


def selected(peers, candidate, deadline=None, expected_tip=None):
    def snapshot(peer):
        before = identity(peer)
        dag = peer.call('getBlockDagInfo')
        tip = hash64(dag['sink'])
        if deadline is not None:
            require(integer(dag['virtualDaaScore'], 'virtual DAA') < deadline, 'original EXEC window elapsed')
        same_cut(expected_tip is None or tip == expected_tip, 'selected tip changed')
        try:
            header = selected_header(peer, tip)
        except SelectionLost:
            same_cut(hash64(peer.call('getBlockDagInfo')['sink']) == tip, 'block moved off the selected branch')
            raise
        page = peer.call('getPalwStateCarriage', dict(blockHash=tip, offset=0, limitBytes=1024))
        require(page['available'] and page['offset'] == 0 and page['totalBytes'] > 0, 'selected state carriage unavailable')
        require(page['header']['hash'] == tip and page['parentHeader']['hash'] == header['parent'], 'invalid state carriage')
        after = identity(peer)
        end = peer.call('getBlockDagInfo')
        same_cut(end['sink'] == tip and before == after, 'selected tip or import generation changed')
        if deadline is not None:
            require(integer(end['virtualDaaScore'], 'virtual DAA') < deadline, 'original EXEC window elapsed')
        at = dict(header, genesis=before['genesis'], params=before['params'], schedule=before['schedule'],
                  parentStateRoot=hash64(page['stateRoot']))
        return at, dict(before, sink=tip, virtualDaa=end['virtualDaaScore'])

    observations = peer_map(peers, snapshot)
    checkpoint, nodes = observations[0][0], [node for _, node in observations]
    require(len({n['peer'] for n in nodes}) == 4, 'duplicate peer identity')
    require(all((n['genesis'], n['params'], n['schedule']) ==
                (candidate['genesis'], candidate['params'], candidate['schedule']) for n in nodes), 'fleet profile mismatch')
    same_cut(all(n['sink'] == nodes[0]['sink'] for n in nodes), 'four selected tips differ')
    require(all(cp == checkpoint for cp, _ in observations), 'different state roots or headers for one block')
    return dict(checkpoint=checkpoint, nodes=nodes, observedAt=datetime.now(timezone.utc).isoformat())


def initial_vss_history(peers, checkpoint, run, openings):
    """Check elapsed EXEC and PANEL cuts for the initial duty on the selected parent chain."""
    first, second = openings['jobs'][:2]
    selector = second['selector']
    if not isinstance(selector, dict) or 'successor_of_initial_duty' not in selector:
        return None
    calendar = read(run/'initial-setup/recovery-calendar-court-and-two-payments.json')
    receipt = read(run/'four-node-funded-recovery.json')
    duty = hash64(first['selector'])
    require(calendar['genesis'] == receipt['genesis'] == checkpoint['genesis']
            and calendar['dutyAssignment'] == selector['successor_of_initial_duty'] == duty
            and len(receipt['reviews']) == 4
            and all(r == receipt['reviews'][0] and r['approvedAssignment'] == calendar['assignment']
                    and r['dutyAssignment'] == duty for r in receipt['reviews']),
            'initial VSS calendar differs from the four-node funded recovery')
    rounds = calendar['proposal']['rounds']
    required = {}
    for purpose in ('PANEL', 'EXEC'):
        scores = rounds[purpose]['vssAndFreezeBlue']
        require(isinstance(scores, list) and len(scores) == 6
                and all(integer(v, 'VSS Blue', 1) for v in scores) and scores == sorted(set(scores)),
                'invalid initial VSS schedule')
        # Four phase boundaries and the Ready cutoff must actually be present.
        for blue in scores[:5]:
            required.setdefault(blue, []).append(purpose)
    tip_blue = integer(checkpoint['blue'], 'selected Blue')
    require(tip_blue < rounds['EXEC']['vssAndFreezeBlue'][5]
            and integer(checkpoint['daa'], 'selected DAA') < integer(rounds['EXEC']['releaseFromDaa'], 'EXEC release'),
            'initial EXEC close elapsed on the selected fleet')
    elapsed = sorted(b for b in required if b <= tip_blue)
    pending = sorted(b for b in required if b > tip_blue)
    def trace(peer):
        current = checkpoint
        found = {}
        for wanted in reversed(elapsed):
            while current['blue'] > wanted:
                previous = selected_header(peer, hash64(current['parent']))
                require(integer(previous['blue'], 'parent Blue') < current['blue'],
                        'non-decreasing selected VSS history')
                current = previous
            require(current['blue'] == wanted,
                    f"missing selected {'/'.join(required[wanted])} VSS cut at Blue {wanted}")
            found[str(wanted)] = hash64(current['block'])
        return found
    views = peer_map(peers, trace)
    require(all(v == views[0] for v in views), 'different selected VSS cuts across observers')
    return dict(assignment=duty, selectedBlocks=views[0], futureBlue=pending)


def fresh_ledgers(peers, pin, sources, requested):
    addresses = sorted({r['address'] for r in sources.values()})
    def read_one(peer):
        utxos = peer.call('getUtxosByAddresses',{'addresses':addresses}).get('entries',[])
        found = {}
        for r in utxos:
            key=point(r['outpoint'])
            if key in requested:
                require(key not in found, 'duplicate selected UTXO')
                coin=r['utxoEntry']; row=sources[key]; fee=requested[key]
                require(r['address']==row['address'] and coin['amount']==row['amountSompi']==fee['inputSompi']
                        and coin['isCoinbase'] is False and coin['blockDaaScore']==fee['acceptingDaa']
                        and coin['scriptPublicKey']==fee['scriptPublicKey'], 'quoted payer script, value, or accepting DAA differs')
                found[key]=row['label']
        require(len(found)==len(requested),'required fee inputs missing, consumed, or not allocated')
        return found
    observations=peer_map(peers,read_one)
    require(all(v==observations[0] for v in observations),'ledger funding disagreement')
    return dict(selectedQuoteInputs=len(requested),block=pin['checkpoint']['block'])


def role_funding_at_cut(peers, checkpoint, run, candidates, launch_data):
    launch,nodes,_,_,all_details=launch_data
    required=set()
    for item,details in zip(launch['workers'],all_details):
        if item['command']!='follow-paid-claim':
            continue
        require(details['stage'] in ('replay','final','award') and details['fundingInputs'],'missing inspected role funding')
        required.update(point(p) for p in details['fundingInputs'])
        output=Path(item['outputPacket'])
        require(not output.exists() and output.parent.is_dir(),'fresh role outbox is absent or already contains a signed packet')
        require(integer(item['watchUntilDaa'],'watch deadline')>checkpoint['daa'],'follower deadline passed')
    holder_roots={k for k,row in candidates.items() if row['label'].startswith('holder2.')}
    require(required and holder_roots and required.isdisjoint(holder_roots),'follower and deferred holder sources alias')
    required.update(holder_roots)
    require(required<=candidates.keys(),'inspected roles require unallocated sources')
    addresses=sorted({candidates[k]['address'] for k in required})
    def check_fees(peer):
        found=set()
        for row in peer.call('getUtxosByAddresses',{'addresses':addresses}).get('entries',[]):
            k=point(row['outpoint'])
            if k not in required: continue
            actual=row['utxoEntry']; approved=candidates[k]
            require(k not in found and actual['isCoinbase'] is False and actual['amount']==approved['amountSompi']
                    and row['address']==approved['address'],'role payer or source changed')
            found.add(k)
        require(found==required,'role or successor fee source absent from selected ledger')
    peer_map(peers,check_fees)
    producer=read(run/'claim-worker-launch/source-producer.json')
    index=launch['sourceProducer']
    require(index==producer['node'],'source producer index differs')
    payout=[v.split('=',1)[1] for v in nodes[index]['argv'] if v.startswith('--palw-producer-pay-address=')]
    require(len(payout)==1,'source producer lacks its unique tracked payout')
    strict=read(Path(producer['strictPolicy']))
    require(strict['not_before_daa']<=checkpoint['daa']<strict['expires_daa'],'source authority outside original DAA interval')
    def source_entry(peer):
        coins=peer.call('getUtxosByAddresses',{'addresses':payout}).get('entries',[])
        entries=[r for r in coins if point(r['outpoint'])==point(strict['original'])]
        require(len(entries)==1 and entries[0]['address']==payout[0] and entries[0]['utxoEntry']['amount']>0 and
                entries[0]['utxoEntry']['isCoinbase'] is False,'strict source producer original not confirmed')
        return entries[0]
    before=peer_map(peers,source_entry)
    require(all(row==before[0] for row in before),'source producer UTXO differs between peers')
    return dict(followerInputs=len(required)-len(holder_roots),successorRootInputs=len(holder_roots),
                confirmedOnPeers=len(peers),policy='independent confirmed funding for both jobs; runtime rechecks each use')


def legacy_capacity_audit(peers, checkpoint, inventory):
    """Read-only coverage of named claims by a supplied fleet at one selected block."""
    def bonds(values):
        require(isinstance(values, list), 'expected an array of audit outpoints')
        for value in values:
            require(isinstance(value, str) and re.fullmatch('[0-9a-f]{128}:(0|[1-9][0-9]{0,9})', value)
                    and int(value.split(':')[1]) < 2**32, 'invalid audit outpoint')
        require(len(values) == len(set(values)), 'duplicate audit outpoint')
        return set(values)

    require(isinstance(inventory, dict) and hash64(inventory['block']) == checkpoint['block'],
            'audit roster belongs to a different block')
    roster = bonds(inventory['activeBonds'])
    ids = inventory['claimIds']
    require(isinstance(ids, list) and 0 < len(ids) <= 64, 'expected 1 to 64 named legacy claims')
    require(len({hash64(key) for key in ids}) == len(ids), 'duplicate legacy claim')

    def read_one(peer):
        rows = []
        for key in ids:
            row = native_view(peer, 'claim-lifecycle', key)
            same_cut(row['tipBlock'] == checkpoint['block'], 'legacy audit selected block moved')
            require(row['claimId'] == key and row['kind'] == 'palwClaimLifecycle', 'audit claim mismatch')
            rows.append((integer(row['nowDaa'], 'audit DAA'), row['capacityAudit']))
        return rows

    views = peer_map(peers, read_one)
    require(len({daa for rows in views for daa, _ in rows}) == 1, 'audit DAA mismatch')
    require(all(json.dumps(rows,sort_keys=True) == json.dumps(views[0],sort_keys=True) for rows in views),
            'audit observations differ across nodes')
    results = []
    for key, (_, row) in zip(ids, views[0]):
        require(row['status'] == 'applicable', 'legacy audit applicability unconfirmed')
        valid = integer(row['validReceipts'], 'audit receipts')
        required = integer(row['requiredReceipts'], 'audit threshold', 1)
        require(row['satisfied'] is (valid >= required) and row['awaiting'] is (valid < required),
                'legacy claim is neither awaiting nor confirmed audited')
        remaining = max(required - valid, 0)
        candidates = roster & bonds(row['additionalEligibleBonds']) if remaining else set()
        results.append(dict(claimId=key, validReceipts=valid, requiredReceipts=required,
                            eligibleInRoster=sorted(candidates), shortfall=max(remaining-len(candidates), 0)))
    return dict(block=checkpoint['block'], nowDaa=views[0][0][0], claims=results,
                insufficientClaims=sum(r['shortfall'] > 0 for r in results),
                scope='named-claims-and-supplied-roster-only', executionVerified=False)


def economic_views(peers, checkpoint, model, bond, amount):
    def read_one(p):
        admission=native_view(p,'mad2-admission',model)
        capital=native_view(p,'capital-assignment',bond)
        market=native_view(p,'moe3-market',model)
        same_cut(admission['selectedBlock']==capital['tipBlock']==market['selectedBlock']==checkpoint['block'],'economic view moved')
        row=admission['model']
        require(row and row['miningAuthorized'] is True and row['containerBinding'] and row['selectedEpochAllocation'] is not None,
                'native model adoption, binding or selected epoch allocation missing')
        require(capital['bondActive'] is True and any(a['model']==model and a['amountSompi']==amount and amount>0 for a in capital['effective']),
                'original registrant capital is inactive or not effective for class')
        require(market['market'] is not None,'native market not opened')
        return row,capital,market
    rows=peer_map(peers,read_one)
    require(all(x==rows[0] for x in rows),'economic views differ across peers')
    return dict(model=model,bond=bond,marketOpened=True,effective=rows[0][1]['effective'])


def holder_scopes(run, candidate, sources, nodes):
    import hashlib
    import ipaddress
    pins=read(run/'holder-worker-preparation/successor/deferred-node-environment.json')
    require(set(pins)=={str(i+1) for i in range(len(nodes))},'every configured candidate needs a distinct holder pin')
    checked=set()
    identities=set()
    bonds=set()
    channels=set()
    scopes=[]
    routes=[]
    for n,node in enumerate(nodes,1):
        base=node_path(node,'palw-tb1-custody-dir')
        scope_file=base/'pending-successor-scope-v1.json'
        require(set(pins[str(n)])=={'MISAKA_HOLDER_SUCCESSOR_SCOPE_BLAKE2B'} and
                hashlib.blake2b(scope_file.read_bytes()).hexdigest()==pins[str(n)]['MISAKA_HOLDER_SUCCESSOR_SCOPE_BLAKE2B'],
                'pending holder scope has a different operator digest')
        scope=read(scope_file)
        d,payer=scope['duty'],scope['payer']
        original={(k,v['amountSompi']) for k,v in sources.items() if v['label'].startswith(f'holder2.node{n}.')}
        allowed={point(v) for v in payer['authorized_sources']}
        require(allowed and len(allowed)==len(payer['authorized_sources']) and checked.isdisjoint(allowed)
                and {(key,scope['input_sompi']) for key in allowed}==original, 'holder generation source mismatch')
        require(d['genesis']==payer['genesis']==candidate['genesis'] and
                d['consensus_params']==candidate['params'] and d['consensus_schedule']==candidate['schedule'] and
                d['profile']==candidate['genesis'] and d['maximum_bindings']==d['maximum_successor_generations']==1
                and integer(d['not_before_daa'],'holder start') < integer(d['expires_daa'],'holder expiry')
                <= integer(d['drain_until_daa'],'holder drain')
                and all(integer(payer[k],f'holder payer {k}')==d[k] for k in ('not_before_daa','expires_daa','drain_until_daa'))
                and 0<payer['maximum_fee_per_action_sompi']<=payer['maximum_total_fees_sompi']<=payer['maximum_reserved_input_sompi']
                and payer['service_income'] is None and payer['confirmed_change'] is None,'unbounded duty authorization')
        bond=point(scope['bond'])
        ids={hash64(d[k]) for k in ('owner','worker')}
        channel_ids={hash64(v) for v in d['channels']}
        require(bond not in bonds and bond not in allowed and len(ids)==2 and identities.isdisjoint(ids)
                and len(channel_ids)==3 and channels.isdisjoint(channel_ids),'candidate bond or role keys repeat')
        bonds.add(bond);identities.update(ids);channels.update(channel_ids)
        # Native holder startup derives the public keys and checks them against
        # this pinned scope. The Python preflight never prints or signs with seeds.
        keys=['resident-duty-owner-87.seed','ready-fee.seed','common-87-keys/common-signing-87.seed',
              *('common-87-keys/common-channel-'+purpose+'-87.seed' for purpose in ('EXEC','PANEL','ROLE'))]
        require(all((base/key).is_file() and 0<(base/key).stat().st_size<=8192 for key in keys),
                'candidate holder key material is incomplete')
        route=read(base/'successor-peers.json')
        host,port=route['listen'].rsplit(':',1)
        require(ipaddress.ip_address(host).is_loopback and port.isascii() and port.isdecimal() and 0<int(port)<65536,
                'holder listener is not an isolated valid endpoint')
        require(isinstance(route['endpoints'],dict),'candidate holder routes are missing')
        scopes.append(d);routes.append(route);checked.update(allowed)
    listeners={r['listen'] for r in routes}
    node_ports={integer(port,'node listener port',1) for node in nodes for port in node['ports'].values()}
    require(len(listeners)==len(nodes) and all(int(r['listen'].rsplit(':',1)[1]) not in node_ports for r in routes),
            'holder listeners collide with another holder or node service')
    for index,route in enumerate(routes):
        for other,(d,target) in enumerate(zip(scopes,routes)):
            if other==index: continue
            require(all(route['endpoints'].get(channel)==target['listen'] for channel in d['channels']),
                    'candidate holder cannot reach every selectable peer channel')
    return dict(holderInputs=len(checked),candidates=len(nodes),candidateBonds=len(bonds),
                distinctDutyKeys=len(identities),distinctChannels=len(channels),holderListeners=len(listeners),
                freshBindingExpiresDaa=[d['expires_daa'] for d in scopes],
                keyCheck='local files present; native holder startup checks keys against the pinned scope')


def fresh_successor_at_cut(openings, grants, fleet, pin):
    # Only the launch of a new successor needs a fresh binding. The native
    # worker checks the lower bound at election and drains existing intents
    # under their original authority, independently of this launch check.
    if not any(isinstance(job['selector'],dict) and 'successor_of_initial_duty' in job['selector']
               for job in openings['jobs']):
        return None
    require(grants and fleet, 'verified holder scopes and candidate clocks required')
    expiry=grants['freshBindingExpiresDaa']
    require(len(expiry)==len(fleet['nodes'])>0,'candidate holder clocks differ from pinned scopes')
    selected_daa=max(integer(pin['checkpoint']['daa'],'selected DAA'),
                     *(integer(node['virtualDaa'],'observer virtual DAA') for node in pin['nodes']))
    for index,(end,node) in enumerate(zip(expiry,fleet['nodes']),1):
        daa=max(selected_daa,integer(node['virtualDaa'],'candidate virtual DAA'))
        require(daa<end,f'candidate {index} fresh successor authority expired at DAA {end}, observed {daa}')
    return dict(selectedMaxDaa=selected_daa,earliestExpiryDaa=min(expiry))


def holder_and_producer(run,candidate,sources,nodes=None):
    nodes=configured_nodes(run,candidate) if nodes is None else nodes
    holders=holder_scopes(run,candidate,sources,nodes)
    producer=read(run/'claim-worker-launch/source-producer.json')
    policy=read(run/'claim-worker-launch/strict-source.json')
    require(producer['genesis']==policy['genesis']==candidate['genesis'] and point(policy['original'])==point(producer['sourceOutpoint'])
            and point(policy['original']) not in sources and Path(producer['strictPolicy']).resolve()==(run/'claim-worker-launch/strict-source.json').resolve(),
            'source producer overlaps another lane or genesis')
    require(policy['purpose']=='source_requests_only' and all(integer(policy[k],k)==0 for k in ('maximum_transactions','maximum_fee_sompi','maximum_total_fee_sompi')) and policy['not_before_daa']<policy['expires_daa'],
            'source producer purpose, count, horizon or fee policy invalid')
    return dict(holders,permittedLifecycleSpends=policy['maximum_transactions'],
                applies='prepared local configuration; actual process environment and selected ROLE must be verified')


def runtime_binding(run, candidate, launch, nodes):
    """On the isolated Mac, bind each listening port to the actual executable and custody configuration."""
    import ctypes
    import os
    import shlex
    pins=read(run/'holder-worker-preparation/successor/deferred-node-environment.json')
    expected=Path(candidate['nodeBinary']['path']).resolve(strict=True)
    image=checked_file(candidate['nodeBinary'])
    require(image==expected,'running binary pin differs')
    result=[]
    for i,n in enumerate(nodes):
        port=integer(n['ports']['json'],'node port',1)
        pids=subprocess.check_output(['/usr/sbin/lsof','-nP',f'-iTCP@127.0.0.1:{port}','-sTCP:LISTEN','-t'],text=True,timeout=10).split()
        require(len(set(pids))==1,'RPC port must have exactly one listening process')
        pid=int(pids[0]);buf=ctypes.create_string_buffer(4096)
        require(ctypes.CDLL('/usr/lib/libproc.dylib').proc_pidpath(pid,buf,len(buf))>0 and
                Path(os.fsdecode(buf.value)).resolve()==image,'running image differs')
        argv=shlex.split(subprocess.check_output(['ps','-ww','-o','command=','-p',str(pid)],text=True,timeout=10))
        require(argv[1:]==n['argv'],'running argv differs from reviewed topology')
        custody=[Path(v.split('=',1)[1]) for v in argv if v.startswith('--palw-tb1-custody-dir=')]
        require(len(custody)==1 and custody[0].is_dir(),'missing configured custody')
        raw=subprocess.check_output(['ps','eww','-p',str(pid),'-o','command='],text=True,timeout=10).split()
        env=pins[str(i+1)]
        require(set(env)=={'MISAKA_HOLDER_SUCCESSOR_SCOPE_BLAKE2B'} and
                all(f'{k}={v}' in raw for k,v in env.items()),'selected holder runtime environment differs')
        import hashlib
        require(hashlib.blake2b((custody[0]/'pending-successor-scope-v1.json').read_bytes()).hexdigest()==
                env['MISAKA_HOLDER_SUCCESSOR_SCOPE_BLAKE2B'],'running holder scope differs')
        if i==launch['sourceProducer']:
            policy=run/'claim-worker-launch/strict-source.json'
            require('--palw-strict-carrier-policy='+str(policy) in argv and
                    f"MISAKA_MOE3_SOURCE_REQUEST={launch['sourceDirectory']}" in raw,
                    'source producer lacks its strict policy or finite request directory')
        result.append(dict(node=i,pid=pid,port=port))
    require(len({r['pid'] for r in result})==len(nodes),'RPC listeners alias one process')
    return dict(nodeBinarySha256=candidate['nodeBinary']['sha256'],processes=result)


class Checks:
    def __init__(self):
        self.rows=[]
        self.raced=False

    def check(self, name, stage, fn):
        try:
            value=fn()
            status='conditional' if name=='aggregate-service-mass-verification-and-stock' and value.get('conditional') is True else 'passed'
            self.rows.append(dict(check=name,phase=stage,status=status,evidence=value))
            return value
        except (OSError,ValueError,TypeError,KeyError,IndexError,RuntimeError,AssertionError,subprocess.SubprocessError) as exc:
            if isinstance(exc,CutMoved):
                self.raced=True
            self.block(name,stage,str(exc))
            return None

    def block(self,name,stage,reason):
        self.rows.append(dict(check=name,phase=stage,status='blocked',reason=reason))


def retry_cut(attempt, limit):
    """Rows are owned by their attempt. Never reuse a passing row from a raced cut."""
    for index in range(1,limit+1):
        checks=Checks()
        attempt(checks)
        if not checks.raced:
            return checks.rows,index
        if any('original EXEC window elapsed' in row.get('reason','') for row in checks.rows):
            break
    for row in checks.rows:
        if row['check'] == 'legacy-capacity-audit-coverage':
            row.pop('evidence',None)
            row.update(status='unknown',reason='discarded audit observation from a moving cut')
        elif row['status'] in ('passed','conditional'):
            row.pop('evidence',None)
            row.update(status='blocked',reason='discarded unconfirmed observation from a moving cut')
    return checks.rows,index


def inspect_launch(manifest_path,candidate):
    require(manifest_path is not None,'supply --launch-manifest with the final normal worker topology and sealed grants')
    launch=read(manifest_path)
    require(launch['sourceCommit']==candidate['sourceCommit'] and launch['nodeBinary']==candidate['nodeBinary']
            and launch['workerBinary']==candidate['cliBinary'],'worker and node differ from candidate')
    require(launch.get('roleReleaseV2')==candidate.get('roleReleaseV2'), 'launch and candidate ROLE release pins differ')
    inspections=[]
    pin,nodes,specs,workers,_,_=prepare(launch,authority_inspections=inspections)
    require(len(inspections)==len(workers),'validated native authority inspection count differs')
    require(pin['genesis']==candidate['genesis'],'launch genesis mismatch')
    if candidate.get('roleReleaseV2') is not None:
        require(pin['manifestSha256']==candidate['profile'][2] and pin['consensusParamsId']==candidate['params']
                and pin['consensusScheduleId']==candidate['schedule'], 'launch and candidate effective profiles differ')
    miners=[(w,argv) for w,argv in zip(launch['workers'],workers) if w['command']=='mine-paid-series']
    require(len(miners)==1,'one native series must cover the complete shared prospective job set')
    details = [report if worker['command']=='follow-paid-claim' else None
               for worker,report in zip(launch['workers'],inspections)]
    return launch,nodes,miners[0][1],workers,details


def cycle_capacity_report(path):
    report = dict(public600SecondQualification='unmeasured', comparisonStatus='not-supplied')
    if path is None:
        return report
    source = Path(path)
    try:
        raw = source.read_bytes()
        result = analyze_cycle_capacity(json.loads(raw))
        require(result['cycleSeconds'] == 600, 'comparison must use a 600-second cycle')
    except (OSError, ValueError, TypeError, KeyError) as exc:
        return dict(report, comparisonStatus='invalid', source=str(source), reason=str(exc))
    return dict(report, comparisonStatus='conditional-comparison', source=str(source),
                sourceSha256=hashlib.sha256(raw).hexdigest(), comparison=result)


def audit(run,candidate_path,launch_path=None,offline=False,*,cycle_capacity_input=None):
    run=Path(run).resolve(strict=True)
    checks=Checks()
    candidate=read(candidate_path)
    allnodes=[]
    observers=[]
    def topology():
        allnodes.extend(configured_nodes(run,candidate))
        manifest=read(launch_path) if launch_path else {}
        observers.extend(observation_indices(manifest,len(allnodes)))
        return dict(candidates=len(allnodes),observationNodes=observers)
    checks.check('candidate-fleet-and-observation-topology','static',topology)
    checked=checks.check('candidate-and-product-entrypoints','static',lambda:inspect_candidate(candidate))
    openings=checks.check('two-original-inputs-and-windows','static',lambda:jobs(run,candidate))
    inventory_rows={}
    def funds():
        inventory_rows.update(inventory(run,candidate))
        return dict(namedDistinctInputs=len(inventory_rows))
    funds_ok=checks.check('retained-worker-and-holder-allocations','static',funds)
    grants=None
    if funds_ok:
        grants=checks.check('finite-successor-and-source-grants','static',lambda:holder_and_producer(run,candidate,inventory_rows,allnodes))
    if not funds_ok:
        checks.block('finite-successor-and-source-grants','static','verified source inventory required')
    if not openings:
        checks.block('physical-volume-lower-bound','static','missing job geometry')
    if openings:
        checks.check('physical-volume-lower-bound','static',lambda:disk_report(run,openings,allnodes))
    launch_data=[]
    def sealed():
        require(checked is not None,'candidate binaries and source not verified')
        launch_data.extend(inspect_launch(launch_path,candidate))
        require(allnodes==launch_data[1] and observers==observation_indices(launch_data[0],len(allnodes)),
                'running candidate topology differs from the pinned launch manifest')
        return dict(nativeAuthorityInspection=True,workers=len(launch_data[0]['workers']),
                    candidates=len(allnodes),observationNodes=observers)
    checks.check('normal-miner-panel-final-award-authority','static',sealed)
    def connect(stack):
        require(len(allnodes) in (4,8) and len(observers)==4,'verified candidate topology and four observers required')
        require(not offline,'offline invocation: no live state is certified')
        peers=[stack.enter_context(closing(WsRpc(port=n['ports']['json'],timeout=5))) for n in allnodes]
        return peers
    if launch_data and not offline:
        checks.check('operator-runtime-binding','ledger',lambda:runtime_binding(run,candidate,launch_data[0],launch_data[1]))
    else:
        checks.block('operator-runtime-binding','ledger','requires running nodes and verified launch manifest')
    def attempt(checks):
        pools=[]
        with ExitStack() as stack:
            raw_quote=None
            peers=None
            allpeers=None
            connection_error='unavailable RPC connections'
            try:
                allpeers=connect(stack)
                peers=[allpeers[index] for index in observers]
            except (OSError,ValueError,RuntimeError,KeyError) as error:
                connection_error=str(error)
            deadline=min((job['window']['latestExecCloseDaa'] for job in openings['jobs']), default=None) if openings else None
            connections=None
            if allpeers:
                connections=checks.check('all-candidate-identities-and-connections','ledger',
                                         lambda:candidate_connections(allpeers,candidate,deadline))
            else:
                checks.block('all-candidate-identities-and-connections','ledger',connection_error)
            quote_error=None
            if peers and launch_data and openings:
                def get_quote():
                    dags=peer_map(peers,lambda p:p.call('getBlockDagInfo'))
                    require(all(integer(d['virtualDaaScore'],'virtual DAA')<deadline for d in dags), 'original EXEC window elapsed')
                    try:
                        return json.loads(subprocess.check_output([*launch_data[2],'--quote'],stderr=subprocess.PIPE,timeout=180))
                    except subprocess.CalledProcessError as e:
                        if b'selected tip changed during finite-series quote' in (e.stderr or b''):
                            raise CutMoved('native selected tip changed during quote') from e
                        raise
                try:
                    raw_quote=get_quote()
                except (ValueError,OSError,subprocess.SubprocessError) as error:
                    quote_error=error
            def fleet():
                require(peers is not None,connection_error)
                pin=selected(peers,candidate,deadline,raw_quote['sink'] if raw_quote else None)
                pools.extend((peers,pin))
                return pin
            pin=checks.check('selected-four-node-cut','ledger',fleet)
            # Old obligations are reported separately. An unavailable auditor
            # must not invalidate a new Job or authorize an alternative signer.
            if 'legacyCapacityAudit' in candidate:
                diagnostic = dict(check='legacy-capacity-audit-coverage',phase='ledger',status='unknown')
                checks.rows.append(diagnostic)
                try:
                    require(pin is not None, 'no common cut for audit coverage')
                    coverage = legacy_capacity_audit(peers,pin['checkpoint'],candidate['legacyCapacityAudit'])
                    diagnostic.update(status='shortfall' if coverage['insufficientClaims'] else 'observed', evidence=coverage)
                except (OSError,ValueError,TypeError,KeyError,IndexError,RuntimeError,AssertionError) as exc:
                    diagnostic['reason'] = str(exc)
            quote=None
            if pin and openings:
                checkpoint=pin['checkpoint'];peers=pools[0]
                def usable_windows():
                    clocks=[node['virtualDaa'] for node in pin['nodes']]
                    require(all(integer(daa,'DAA')<job['window']['latestExecCloseDaa'] for daa in clocks for job in openings['jobs']),
                            'original planned EXEC window elapsed on the selected fleet')
                    return dict(freshSuccessor=fresh_successor_at_cut(openings,grants,connections,pin),
                                initialVss=initial_vss_history(peers,checkpoint,run,openings),
                                maxVirtualDaa=max(clocks),originalPlannedWindows=[j['window'] for j in openings['jobs']],
                                scope='retained original window precheck; runtime quotes recheck native selected clocks')
                checks.check('two-original-windows-at-cut','ledger',usable_windows)
                def economics():
                    capital=read(run/'model-bootstrap-preparation/execution/capital-terms.json')
                    models={j['model'] for j in openings['jobs']}
                    require(models=={capital['modelClass']},'capital terms differ from original model class')
                    return economic_views(peers,checkpoint,capital['modelClass'],capital['registrantBond'],capital['assignmentSompi'])
                checks.check('selected-admission-capital-and-market','ledger',economics)
                if launch_data and funds_ok:
                    checks.check('all-role-live-fee-and-resume-budget','ledger',lambda:
                                 role_funding_at_cut(peers,checkpoint,run,inventory_rows,launch_data))
                else:
                    checks.block('all-role-live-fee-and-resume-budget','ledger','normal follower grants and funded outputs required')
                if launch_data:
                    def native_quote():
                        if quote_error is not None: raise quote_error
                        quoted=raw_quote
                        quoted_series(quoted,checkpoint,len(openings['jobs']))
                        return quoted
                    quote=checks.check('normal-unsigned-two-job-quote','ledger',native_quote)
                if quote:
                    checks.check('aggregate-service-mass-verification-and-stock','ledger',
                                 lambda:check_capacity(quote['capacity'],checkpoint,len(quote['jobs'])))
                    def funding():
                        requested={point(f['outpoint']):f for j in quote['jobs'] for f in j['funding']}
                        require(requested.keys()<=inventory_rows.keys(),'native quote uses an untracked allocated source')
                        return fresh_ledgers(peers,pin,inventory_rows,requested)
                    checks.check('selected-named-inputs-and-actual-payers','ledger',funding)
                def closing_cut():
                    end=selected(peers,candidate,deadline,checkpoint['block'])
                    same_cut(checkpoint==end['checkpoint'] and [(n['peer'],n['importEpoch']) for n in pin['nodes']]==
                            [(n['peer'],n['importEpoch']) for n in end['nodes']],'selected branch or import changed during preflight')
                    fresh_successor_at_cut(openings,grants,connections,end)
                    return checkpoint['block']
                checks.check('unchanged-cut-after-all-reads','ledger',closing_cut)
            if quote is None and not any(r['check']=='normal-unsigned-two-job-quote' for r in checks.rows):
                checks.block('normal-unsigned-two-job-quote','ledger','normal launch and live selected cut required')
            if quote is None:
                for name in ('aggregate-service-mass-verification-and-stock','selected-named-inputs-and-actual-payers'):
                    checks.block(name,'ledger','fresh native finite-series quote at the same four-node cut unavailable')
            if not pin or not openings:
                checks.block('two-original-windows-at-cut','ledger','current common cut and both original windows required')
                checks.block('selected-admission-capital-and-market','ledger','live checkpoint and both model openings required')
        if not any(r['check']=='unchanged-cut-after-all-reads' for r in checks.rows):
            checks.block('unchanged-cut-after-all-reads','ledger','no complete live cut')
        if not pin or not openings:
            checks.block('all-role-live-fee-and-resume-budget','ledger','unable to inspect all native roles on a live cut')
    rows,tries=retry_cut(attempt,1 if offline or not openings else 3)
    checks.rows.extend(rows)
    for name in ('runtime-rss-db-growth-and-retention-watermark','fresh-inference-start-interval','actual-panel-and-successor-election','replay-final-four-node-agreement',
                 'natural-award-and-locked-reward','court-maturity-position-settlement','mature-source-actual-reinvestment','fault-recovery-and-next-job'):
        checks.rows.append(dict(check=name,phase='live-result',status='deferred',reason='requires native selected events from the actual run'))
    import time
    return dict(schemaVersion=1,sourceCommit=candidate['sourceCommit'],genesis=candidate['genesis'],runDirectory=str(run),
                ledgerAttempts=tries,finishedAtUnixNs=time.time_ns(),candidateLockSha256=sha256_file(Path(candidate_path)),
                launchManifestSha256=sha256_file(Path(launch_path)) if launch_path and Path(launch_path).is_file() else None,
                signing=False,submission=False,startAuthorized=not any(r['status']=='blocked' for r in checks.rows),
                cycleCapacityEvidence=cycle_capacity_report(cycle_capacity_input),checks=checks.rows)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--run-directory',type=Path,required=True)
    parser.add_argument('--candidate',type=Path,required=True)
    parser.add_argument('--launch-manifest',type=Path)
    parser.add_argument('--offline',action='store_true')
    parser.add_argument('--cycle-capacity-input',type=Path,help='optional 600-second scenario evidence for comparison')
    args=parser.parse_args()
    try:
        result=audit(args.run_directory,args.candidate,args.launch_manifest,args.offline,
                     cycle_capacity_input=args.cycle_capacity_input)
    except (OSError, ValueError, TypeError, KeyError) as exc:
        result=dict(schemaVersion=1,startAuthorized=False,checks=[dict(check='inputs',phase='static',status='blocked',reason=str(exc))])
    print(json.dumps(result,indent=2,ensure_ascii=False))
    return 0 if result['startAuthorized'] else 2


if __name__=='__main__':
    raise SystemExit(main())
