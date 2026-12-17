#!/opt/homebrew/bin/python3
"""Dedicated, bounded isolated capacity restart and native first-fold proof.
review writes public evidence only. execute is a separately reviewed root action:
restart the same binaries with the native descriptor, then advance exactly two
ordinary empty selected edges. No signatures, transactions, database copies,
header construction, DAA override, manual clock edit or Ticket choice occurs.
The second edge commits the first edge's actual PALW poststate.
"""
from __future__ import annotations
import argparse, copy, fcntl, hashlib, importlib.util, json, os, re, signal, struct
import subprocess, sys, time
from contextlib import ExitStack, closing
from pathlib import Path

ROOT=Path('/Users/wata/Downloads/palw-testnet-work')
EV=ROOT/'rdc-same-claim-settlement-20261210'
F=ROOT/'mac-devnet-short-court-rolling-three';V=F/'variable-clock'
REPO=ROOT/'mac-devnet-2b67d21d6'
LIVE=ROOT/'t12-candidate-88501446/rdc-p2-live-blue3710'
OWNER=EV/'restart_same_claim_cohort_locks_v6.py'
RENDER=EV/'render_capacity_ten_trials_sixteen_v2.py'
RENDER_SHA='73ca6fa280d6c58483879c416db805b5f1c49ace3298485f08f8b9cf16fcaaf5'
LAUNCHER=EV/'start_capacity_cohort.py'
LAUNCHER_SHA='0392759bd26434bfdbaa4eff0afd1daef4fc09af062462b134fe382db85a80df'
PRODUCER=F/'evidence/mac-devnet-short-court-rolling-three-source-producer-preflight.json'
PRODUCER_SHA='e48bf3c762b70d3a6a398d9092d28b5974b8acafc7fd47c9430772257a184f3a'
PACER=EV/'pace_same_claim_capacity.py'
PACER_SHA='103abf6d445fce3154cc07e7ba31c4ca3a621f97ea574cfcb54cebc1174d5bf4'
RETRY=EV/'pace_to_native_read_retry_v2.py';RETRY_SHA='b14bcee2344cd440d56108b9bf6d2588fa9e7d99e1b0655ae54058fa297f9e19'
FLOOR=24719239750
COINBASE='01'+'00'*19
CAPACITY_KEY=b'gc2/isolated-capacity/v1'

def need(ok,why):
    if not ok:raise RuntimeError(why)
def sha(p):
    with Path(p).open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def ref(p):return {'path':str(p),'sha256':sha(p)}
def checked(v):
    need(isinstance(v,dict) and set(v)=={'path','sha256'},'exact retained reference required')
    p=Path(v['path'])
    need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve(strict=True)==p,'noncanonical retained file')
    need(re.fullmatch('[0-9a-f]{64}',v['sha256']) and sha(p)==v['sha256'],'changed retained file: '+str(p))
    return p
def load(p):
    def unique(pairs):
        out={}
        for k,v in pairs:need(k not in out,'duplicate JSON field');out[k]=v
        return out
    return json.loads(Path(p).read_bytes(),object_pairs_hook=unique)
def encoded(v):return (json.dumps(v,indent=2,sort_keys=True)+'\n').encode()
def save(p,v):return save_bytes(p,encoded(v))
def save_bytes(p,raw):
    with Path(p).open('xb') as f:f.write(raw);f.flush();os.fsync(f.fileno())
    return ref(p)
def newdir(p):
    need(p.is_absolute() and p.parent.resolve(strict=True)==EV and not p.exists(),'new direct EV directory required')
    p.mkdir(mode=0o700)
def import_ref(v,name):
    p=checked(v);s=importlib.util.spec_from_file_location(name,p)
    m=importlib.util.module_from_spec(s);s.loader.exec_module(m);return m
def renderer():return import_ref({'path':str(RENDER),'sha256':RENDER_SHA},'capacity_native_reader')
def context_owner(item):
    need(Path(item['path'])==OWNER,'unexpected runtime-context owner')
    return import_ref(item,'capacity_runtime_context_owner')
def file_ref(raw_path,raw):
    return {'path':str(raw_path),'sha256':hashlib.sha256(encoded(raw)).hexdigest()}

def preparation(item):
    v=load(checked(item))
    need(v['schema']=='same-claim-capacity-transition-preparation-v1' and
         v['status']=='PREPARED_NOT_ACTIVATED' and v['contextKind']=='capacity','wrong capacity preparation')
    for k in ('capacity','fundingPolicy','originalFundingPolicy','input','preparation','nativeBefore',
              'nativeDescriptorReview','offlinePrepare','offlineInspect','topologyBefore','topologyAfter',
              'bootstrapSources','nodeBinary','cliBinary','candidate','initialOwnerRecovery','contextOwner'):
        checked(v[k])
    raw=checked(v['capacity']).read_bytes()
    need(raw.startswith(b'MSKGC2Q1') and 8<len(raw)<=2048,'canonical capacity framing differs')
    a=load(checked(v['topologyBefore']));b=load(checked(v['topologyAfter']))
    want=copy.deepcopy(a)
    need(len(want['node'])==4,'four capacity node profiles required')
    delta=['--gc2-capacity',v['capacity']['path'],v['capacity']['sha256']]
    for row in want['node']:
        need(not any(x=='--gc2-capacity' or x.startswith('--gc2-capacity=') for x in row['argv']),'prior capacity is already configured')
        row['argv'].extend(delta)
    need(b==want and v['nodeDelta']=={'onlyAppended':delta,'nodes':4},'capacity topology contains an unrelated delta')
    before,after=v['metadataBefore'],v['metadataAfter']
    need(before['genesis']==after['genesis'] and before['protocolProfile']==after['protocolProfile'] and
         before['params']!=after['params'] and before['schedule']!=after['schedule'],'capacity metadata delta differs')
    read=load(checked(v['nativeDescriptorReview']))
    r=renderer();common=r.common_review([r.decode_review(x,v['source'],v['capacityId']) for x in read['responses']])
    need(common==v['descriptorReview'] and v['nativeAllFourAdoptionParentsChecked'] is True,'native reviewed descriptor differs')
    need(common['installedCapacityId'] is None and common['prospectiveParamsId']==after['params'] and
         common['prospectiveScheduleId']==after['schedule'],'native prospective identity differs')
    return v

def transform_launch_spec(c,before,spec):
    """Called only after generic native cohort/runtime validation."""
    checked({'path':str(LAUNCHER),'sha256':LAUNCHER_SHA})
    p=preparation(c['capacityPreparation'])
    need(c['installedCapacity']==p['capacity'] and c['topology']==p['topologyAfter'],'capacity launch context differs')
    need(c['nodeBinary']==p['nodeBinary'] and c['cliBinary']==p['cliBinary'],'capacity cannot switch binary')
    result=copy.deepcopy(spec);runtime=result['runtimeValue']
    need(runtime is not None and runtime['schema']=='same-claim-future-cohort-runtime-v1' and
         runtime['generation']>=6 and runtime['nodeBinary']==c['nodeBinary'] and runtime['nodes']==c['topology'],
         'native reviewed future runtime is required')
    need(runtime['source']==before['checkpoint'],'capacity runtime source differs')
    meta=p['metadataAfter']
    need([before['checkpoint'][k] for k in ('genesis','params','schedule')]==[meta[k] for k in ('genesis','params','schedule')],
         'capacity runtime metadata differs')
    runtime.update(schema='same-claim-capacity-cohort-runtime-v1',installedCapacity=c['installedCapacity'],
                   capacityPreparation=c['capacityPreparation'],metadataAfter=meta,
                   sourceProducerPreflight={'path':str(PRODUCER),'sha256':PRODUCER_SHA})
    checked(runtime['sourceProducerPreflight'])
    result['runtimeRef']=file_ref(result['runtimeRef']['path'],runtime)
    result['launcher']={'path':str(LAUNCHER),'sha256':LAUNCHER_SHA}
    result['environment']['MISAKA_LOCAL_DEVNET_NODES']=c['topology']['path']
    result['argv']=[result['argv'][0],'-Bu',str(LAUNCHER),result['runtimeRef']['path'],
                    result['runtimeRef']['sha256'],result['checkpointName']]
    for env in result['nodeEnvironments'].values():
        env['MISAKA_LOCAL_DEVNET_NODES']=c['topology']['path']
    return result

def verify_processes(c,launch):
    """Dedicated process validator; generic caller retains its lineage comparison."""
    owner=context_owner(c['contextOwner']);stack=owner.validate_stack_launch(launch)
    need(c['startupRequirements']==launch['startupRequirements'] and stack['launcher']=={'path':str(LAUNCHER),'sha256':LAUNCHER_SHA}
         and stack['argv']==launch['launcherArgv'] and stack['environment']==launch['launcherEnvironment']
         and stack['cwd']==str(REPO),'capacity verified stack launch differs')
    need(Path(launch['launcherScript'])==LAUNCHER,'unrecognized capacity launcher')
    checked({'path':str(LAUNCHER),'sha256':LAUNCHER_SHA})
    runtime=load(checked(c['runtime']));top=load(checked(c['topology']));binary=checked(c['nodeBinary'])
    need(runtime['schema']=='same-claim-capacity-cohort-runtime-v1' and runtime['nodes']==c['topology'] and
         runtime['installedCapacity']==c['installedCapacity'] and runtime['capacityPreparation']==c['capacityPreparation'],
         'capacity process runtime differs')
    expected_argv=[launch['launcherArgv'][0],'-Bu',str(LAUNCHER),c['runtime']['path'],c['runtime']['sha256'],
                   Path(launch['restartCheckpoint']['path']).name]
    need(launch['launcherArgv']==expected_argv,'capacity launcher arguments differ')
    leader=c['driver'].process_record(launch['launcherPid'])
    need(leader['cwd']==str(REPO) and leader['argv']==expected_argv and
         leader['environment']==launch['launcherEnvironment'],'capacity launcher ownership/command/environment differs')
    ids=c['common'].fleet.listeners()
    need(None not in ids and len(set(ids))==4,'four independent native listeners required')
    producer=load(checked(runtime['sourceProducerPreflight']))
    extras=[a for a in producer['argv'] if not a.startswith(('--palw-producer-class=','--palw-class-artifact='))]
    nodes=[]
    for n,pid in enumerate(ids,1):
        row=c['driver'].process_record(pid,binary)
        expected=[str(binary),*top['node'][n-1]['argv'],*(extras if n==1 else [])]
        need(row['ppid']==leader['pid'] and row['cwd']==str(REPO) and row['argv']==expected,'capacity native process differs')
        need(row['environment']==launch['nodeEnvironments'][str(n)],'capacity node environment differs')
        row.update(node=n,port=38119+n,mappedExecutable=str(binary),binarySha256=c['nodeBinary']['sha256']);nodes.append(row)
    return {'launcher':leader,'nodes':nodes}

def paced_controller(c):
    item={'path':str(PACER),'sha256':PACER_SHA};checked(item)
    runtime=load(checked(c['runtime']))
    need(runtime['schema']=='same-claim-capacity-cohort-runtime-v1' and
         runtime['installedCapacity']==c['installedCapacity'] and runtime['nodes']==c['topology'] and
         runtime['capacityPreparation']==c['capacityPreparation'],'capacity pacer runtime binding differs')
    return {'controller':item,'arguments':['--capacity-runtime',c['runtime']['path'],c['runtime']['sha256']]}

def native_recheck(p,after_restart=False):
    r=renderer();r.held_clock()
    need(ref(V/'clock.json')==p['clock'],'capacity preparation clock changed')
    meta=p['metadataAfter'] if after_restart else p['metadataBefore']
    with ExitStack() as stack:
        peers=[stack.enter_context(closing(r.WsRpc(port=port,timeout=90))) for port in range(38120,38124)]
        result=r.collect(peers,tuple(meta[k] for k in ('genesis','params','schedule')),
                         checked(p['capacity']).read_bytes(),p['source'],p['capacityId'])
    for v in result['views']:
        need(v['installedCapacityId']==(p['capacityId'] if after_restart else None),'installed capacity differs')
        need(v['prospectiveParamsId']==p['metadataAfter']['params'] and
             v['prospectiveScheduleId']==p['metadataAfter']['schedule'],'native prospective identity changed')
    need(ref(V/'clock.json')==p['clock'],'clock changed during native recheck')
    return result

def proof_rows(proof,block):
    need(proof['available'] and proof['blockHash']==block['header']['hash'] and
         proof['collection']=='kernel-aux-v32','native parent-state proof unavailable')
    pre=bytes(proof['statePreimage'])
    need(hashlib.blake2b(pre,key=b'misaka-palw/state-v2/state-root/v1').hexdigest()
         ==proof['header']['palwStateRoot']==block['header']['palwStateRoot'],'native committed state root differs')
    need(proof['header']==block['header'],'proof/native header differs')
    rows=proof['rows'];need(len(rows)<=200000,'bounded public auxiliary proof exceeded')
    digest=hashlib.blake2b(key=b'misaka-palw/kernel-route/aux-root/v1')
    digest.update(struct.pack('<Q',len(rows)));previous=None;result={}
    for row in rows:
        k=bytes(row['key']);v=bytes(row['value'])
        need(len(k)>=5 and int.from_bytes(k[1:5],'little')==len(k)-5,'native proof key framing differs')
        order=(k[0],k[5:]);need(previous is None or previous<order,'noncanonical native proof row order');previous=order
        digest.update(k);digest.update(struct.pack('<I',len(v)));digest.update(v)
        if k[0]==212:result[k[5:]]=v
    tag=b'kernel-route/v1';need(pre.count(tag)==1,'ambiguous native state route')
    at=pre.index(tag)+len(tag)+64
    need(pre[at:at+64]==digest.digest(),'native auxiliary root differs')
    return result,digest.hexdigest()

def checkpoint_identity(head,metadata):
    want=copy.deepcopy(head)
    for k in ('genesis','params','schedule'):want[k]=metadata[k]
    return want

def changed_snapshot_identity(before,metadata):
    """Change only advertised params/schedule while all held state stays exact."""
    out=copy.deepcopy(before);out['checkpoint']=checkpoint_identity(out['checkpoint'],metadata)
    for row in out['nodes']:
        row['snapshot']['checkpoint']=checkpoint_identity(row['snapshot']['checkpoint'],metadata)
    return out

def validate_restart(before,after,p):
    need(after['checkpoint']==checkpoint_identity(before['checkpoint'],p['metadataAfter']),'restart changed held state')
    need(before['clock']==after['clock'] and before['clockSha256']==after['clockSha256'] and
         before['origin']==after['origin'] and before['permitAbsent'] and after['permitAbsent'],'restart changed held clock/control')
    for old,new in zip(before['nodes'],after['nodes'],strict=True):
        expected=copy.deepcopy(old['snapshot'])
        expected['checkpoint']=checkpoint_identity(expected['checkpoint'],p['metadataAfter'])
        need(new['snapshot']==expected and new['profile']==old['profile'] and
             new['virtualDaa']==old['virtualDaa'] and new['pendingTransactions']==old['pendingTransactions']==[],
             'restart changed native state, profile, next clock or pending transactions')
    need(not ({r['pid'] for r in before['processes']['nodes']}&{r['pid'] for r in after['processes']['nodes']}),
         'restart reused prior native process identity')

def template_observation(c,owner,plan,*,next_template=True):
    observed=owner.capture(c,require_synced=True);top=load(checked(c['topology']))
    pay=next(x.split('=',1)[1] for x in top['node'][0]['argv'] if x.startswith('--palw-heartbeat-miner-address='))
    need(observed['nodes'][0]['pendingTransactions']==[],'ordinary capacity proof requires an empty native mempool')
    bodies=[];clocks=[]
    for n in range(1,5):
        with closing(c['audit'].WsRpc(port=38119+n,timeout=90)) as peer:
            dag=peer.call('getBlockDagInfo');need(dag['sink']==observed['checkpoint']['block'],'source drift before template')
            block=peer.call('getBlock',{'hash':dag['sink'],'includeTransactions':True})['block']
            need(block['verboseData']['isChainBlock'] and not block['verboseData']['isHeaderOnly'],'selected body unavailable')
            need(len(block['transactions'])==1 and block['transactions'][0]['subnetworkId']==COINBASE,
                 'selected parent contains an unreviewed carrier')
            if next_template:
                t=peer.call('getBlockTemplate',{'payAddress':pay,'extraData':[]})
                h=t['block']['header'];tx=t['block']['transactions']
                need(t['isSynced'] and h['parentsByLevel'][0]==[dag['sink']] and
                     h['blueScore']==observed['checkpoint']['blue']+1 and
                     h['daaScore']==dag['virtualDaaScore'],'native next edge is not exact direct-parent context')
                need(len(tx)==1 and tx[0]['subnetworkId']==COINBASE,'ordinary template contains a paid packet or transaction')
                need(h['blueScore']<plan['beforeBlue'] and h['daaScore']<plan['beforeDaa'],'native next edge crosses reviewed bound')
            need(peer.call('getBlockDagInfo')==dag,'source drift during template')
            bodies.append(block)
            if next_template:clocks.append({'blue':h['blueScore'],'daa':h['daaScore']})
    need(all(x==bodies[0] for x in bodies) and (not next_template or all(x==clocks[0] for x in clocks)),'four-node body or next clock differs')
    observed.update(selectedBody=bodies[0],templateClocks=clocks)
    return observed

def retry_adapter():
    adapter=import_ref({'path':str(RETRY),'sha256':RETRY_SHA},'capacity_clock_read_retry')
    for path,digest in ((adapter.ORIGINAL,adapter.ORIGINAL_SHA),
                        (adapter.CAPACITY,adapter.CAPACITY_SHA),(adapter.RPC,adapter.RPC_SHA)):
        adapter.checked(path,digest)
    return adapter

def validate_retry_edge(value,edge,before,interpreter):
    """Authenticate the actual new writer without changing the original edge proof."""
    adapter=retry_adapter()
    original={'controller':{'path':str(PACER),'sha256':PACER_SHA},
              'arguments':['--capacity-runtime',value['runtime']['path'],value['runtime']['sha256']]}
    controller=adapter.controller(original)
    intent=load(checked(edge['intent']))
    command=[interpreter,'-B',controller['controller']['path'],*controller['arguments'],
             '--blocks','1','--before-blue',str(before['checkpoint']['blue']+2)]
    need(intent['command']==command and intent['parent']==before['checkpoint']
         and intent['ordinaryEmptyBodyOnly'] is True
         and intent['clockWriter']==edge['clockWriter']==controller['controller']
         and intent['wrappedClockWriter']==edge['wrappedClockWriter']==original['controller']
         and intent['readRetryPolicy']==controller['readRetryPolicy']
         and edge['receiptProducer']==ref(Path(__file__).resolve()),
         'capacity edge read-wrapper command, producer or native identity differs')

def run_edge(c,owner,plan,before,index,out):
    directory=out/f'edge-{index}';directory.mkdir(mode=0o700)
    need(before['checkpoint']['blue']+1<plan['beforeBlue'],'selected edge bound exhausted')
    save(directory/'before.json',before)
    c['m'].save_bytes(directory/'clock-before.json',(V/'clock.json').read_bytes())
    save(directory/'nonce-before.json',c['common'].inventory(V/'nonce'))
    checked({'path':str(F/'pace_to.py'),'sha256':c['m'].PINS[F/'pace_to.py']})
    controller=retry_adapter().controller(paced_controller(c))
    command=[sys.executable,'-B',controller['controller']['path'],*controller['arguments'],
             '--blocks','1','--before-blue',str(before['checkpoint']['blue']+2)]
    save(directory/'intent.json',{'command':command,'parent':before['checkpoint'],'actualNextTemplateClocks':before['templateClocks'],
         'ordinaryEmptyBodyOnly':True,'clockWriter':controller['controller'],'originalClockAlgorithm':str(F/'pace_to.py'),
         'wrappedClockWriter':controller['wrappedClockWriter'],'readRetryPolicy':controller['readRetryPolicy']})
    child=None;code=None;permit=None
    try:
        with (directory/'pacer.log').open('xb') as log:
            child=subprocess.Popen(command,cwd=REPO,env=owner.runtime_env(c),stdin=subprocess.DEVNULL,
                                   stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
        code=child.wait(timeout=320)
    finally:
        try:c['m'].stop_owned(child,'owned capacity proof pacer')
        finally:
            permit=c['m'].park_permit(directory,'paced')
            save(directory/'pacer-result.json',{'pid':None if child is None else child.pid,'returncode':code,'permit':permit})
    need(code==0,'normal pacer failed; no automatic retry')
    need(permit is not None and permit['value']=={'sink':before['checkpoint']['block'],'daa':before['nodes'][0]['virtualDaa']},
         'normal permit did not bind the exact reviewed parent/next DAA')
    after=template_observation(c,owner,plan,next_template=(index==1))
    head=after['checkpoint'];body=after['selectedBody']
    need(body['verboseData']['selectedParentHash']==before['checkpoint']['block'] and
         head['blue']==before['checkpoint']['blue']+1 and head['daa']==before['templateClocks'][0]['daa'],
         'actual edge is not the reviewed native direct child')
    need(len(body['transactions'])==1 and body['transactions'][0]['subnetworkId']==COINBASE,'actual edge contained an unreviewed transaction')
    need(after['clock']['timestampMs']>=before['clock']['timestampMs'],'normal clock moved backwards')
    owner.preserve(before['protected'],after['protected'])
    c['m'].save_bytes(directory/'clock-after.json',(V/'clock.json').read_bytes())
    save(directory/'nonce-after.json',c['common'].inventory(V/'nonce'))
    result=save(directory/'result.json',{'status':'PASS','before':ref(directory/'before.json'),'after':save(directory/'after.json',after),
         'permit':permit,'helperClockWrites':0,'headerOrDaaOverrides':0,'selectedChildren':1,
         'pacerLog':ref(directory/'pacer.log'),'ordinaryEmptyBodyOnly':True,
         'intent':ref(directory/'intent.json'),'clockWriter':controller['controller'],
         'wrappedClockWriter':controller['wrappedClockWriter'],'receiptProducer':ref(Path(__file__).resolve())})
    return result,after

def validate_plan(v):
    keys={'schema','operation','context','contextOwner','preparation','runtimeReview','parent',
          'operationDirectory','boundsEvidence','beforeBlue','beforeDaa','maxReopenSeconds'}
    need(set(v)==keys and v['schema']=='same-claim-capacity-activation-plan-v1' and
         v['operation']=='activate-capacity','exact capacity activation plan required')
    need(set(v['parent'])=={'block','blue','daa'} and re.fullmatch('[0-9a-f]{128}',v['parent']['block']),
         'exact selected parent required')
    need(type(v['parent']['blue']) is int and type(v['parent']['daa']) is int and
         type(v['beforeBlue']) is int and type(v['beforeDaa']) is int and
         0<v['parent']['blue']+2<v['beforeBlue'] and 0<v['parent']['daa']<v['beforeDaa']<=206656,
         'two selected edges need finite reviewed exclusive bounds')
    need(type(v['maxReopenSeconds']) is int and 30<=v['maxReopenSeconds']<=600,'finite reopen limit required')
    need(v['boundsEvidence'] and isinstance(v['boundsEvidence'],list),'actual unsigned successor bound evidence required')
    out=Path(v['operationDirectory'])
    need(out.is_absolute() and out.parent.resolve(strict=True)==EV and not out.exists(),'new direct EV operation destination required')
    return v

def permit_rule(c):
    commit=c['candidateValue']['commit'];path='kaspad/src/palw_heartbeat_miner.rs'
    raw=subprocess.check_output(['git','show',commit+':'+path],cwd=ROOT/'rdc-integration-20261209')
    text=raw.decode();start=text.index('let allow_local_packet = match permit {')
    end=text.index('let local_candidate = if allow_local_packet',start);rule=text[start:end]
    need('Some(permit) if permit.require_local_paid_packet' in rule and 'Some(_) => false' in rule and
         'permit.transaction_id.is_some()' in rule,'ordinary permit rule differs from reviewed compiled source')
    return {'commit':commit,'sourcePath':path,'sourceSha256':hashlib.sha256(raw).hexdigest(),
            'ordinaryPermitAllowsLocalPaidPacket':False,'helperUsesRequireLocalPaidPacket':False}

def activation_inputs(owner,c,plan,plan_ref):
    retry_adapter()
    p=preparation(plan['preparation'])
    need(p['predecessorContext']==plan['context'] and p['contextOwner']==plan['contextOwner'],'preparation lineage differs')
    need(c.get('installedCapacity') is None and c['topology']==p['topologyBefore'] and
         c['candidate']==p['candidate'] and c['nodeBinary']==p['nodeBinary'] and c['cliBinary']==p['cliBinary'],
         'capacity is already installed or candidate lineage differs')
    for row in plan['boundsEvidence']:checked(row)
    before=owner.capture(c)
    need({k:before['checkpoint'][k] for k in ('block','blue','daa')}==plan['parent'],'selected source changed')
    a=p['source']['details']['adoptionAnchor']
    need((a['block'],a['blueScore'],a['daaScore'])==
         tuple(plan['parent'][k] for k in ('block','blue','daa')),'native adoption source differs')
    need(before['nodes'][0]['pendingTransactions']==[],'capacity restart requires empty ordinary mempool')
    owner.preserve(c['protectedTrees'],before['protected'])
    bodies=[]
    for port in range(38120,38124):
        with closing(c['audit'].WsRpc(port=port,timeout=90)) as peer:
            block=peer.call('getBlock',{'hash':before['checkpoint']['block'],'includeTransactions':True})['block']
            need(block['verboseData']['isChainBlock'] and not block['verboseData']['isHeaderOnly'] and
                 len(block['transactions'])==1 and block['transactions'][0]['subnetworkId']==COINBASE,
                 'initial held parent contains an unreviewed ordinary carrier')
            need(peer.call('getBlockDagInfo')['sink']==before['checkpoint']['block'],'held source changed during parent-body review')
            bodies.append(block)
    need(all(b==bodies[0] for b in bodies),'four initial selected bodies differ')
    native=native_recheck(p)
    # The generic owner checks actual cohort/holder/route/fee bindings against the
    # old running identity before any prospective metadata is installed.
    shim=dict(plan,operation='reopen',feeStage=None,keyReceipt=None,keyPlan=None)
    spec=owner.launch_plan(c,before,shim,plan_ref,None,None)
    need(spec['nativeCohortProof'] is not None,'native current cohort runtime proof is absent')
    future=changed_snapshot_identity(before,p['metadataAfter'])
    capc=dict(c,topology=p['topologyAfter'],installedCapacity=p['capacity'],capacityPreparation=plan['preparation'])
    spec['runtimeValue']['nodes']=p['topologyAfter']
    spec['runtimeValue']['source']=future['checkpoint']
    spec=transform_launch_spec(capc,future,spec)
    need(spec['runtimeValue']['restartDeadlineExclusiveBlue']<=plan['beforeBlue'],'restart native bound differs')
    return {'before':before,'initialBody':bodies[0],'nativeRecheck':native,'launchPlan':spec,
            'ordinaryPermitSource':permit_rule(c),'nativeMinerInputs':c['m'].static_inputs(),
            'readRetryAdapter':{'path':str(RETRY),'sha256':RETRY_SHA}}

def prove_first_fold(c,p,first,final):
    reports=[]
    for n in range(1,5):
        with closing(c['audit'].WsRpc(port=38119+n,timeout=90)) as peer:
            dag=peer.call('getBlockDagInfo')
            need(dag['sink']==final['checkpoint']['block'],'capacity proof head changed')
            one=peer.call('getBlock',{'hash':first['checkpoint']['block'],'includeTransactions':True})['block']
            two=peer.call('getBlock',{'hash':final['checkpoint']['block'],'includeTransactions':True})['block']
            history=peer.call('getVirtualChainFromBlock',{'startHash':p['source']['point'],'includeAcceptedTransactionIds':False})
            need(not history['removedChainBlockHashes'] and history['addedChainBlockHashes']==
                 [one['header']['hash'],two['header']['hash']],'native selected adoption suffix differs')
            proof=peer.call('getPalwStateProof',{'blockHash':two['header']['hash'],'collection':'kernel-aux-v32'})
            reports.append({'node':n,'firstChild':one,'proofChild':two,'history':history,'parentStateProof':proof})
            need(peer.call('getBlockDagInfo')==dag,'capacity proof parent drift')
    value={'schema':'same-claim-capacity-first-fold-proof-v1','status':'PASS','preparation':p['selfRef'],
           'capacity':p['capacity'],'capacityId':p['capacityId'],'nativeFourPeerSelectedAcceptance':True,
           'headerHashIndependentlyRecomputed':False,'proofDomain':'second selected header commits first selected child poststate',
           'reports':reports}
    validate_fold_proof(value,p)
    return value

def validate_fold_proof(value,p):
    need(value['schema']=='same-claim-capacity-first-fold-proof-v1' and value['status']=='PASS' and
         value['capacity']==p['capacity'] and value['capacityId']==p['capacityId'] and
         value['nativeFourPeerSelectedAcceptance'] is True,'wrong capacity fold proof')
    reports=value['reports'];need(len(reports)==4 and [r['node'] for r in reports]==[1,2,3,4],'four ordered native proofs required')
    for name in ('firstChild','proofChild','history','parentStateProof'):
        need(all(r[name]==reports[0][name] for r in reports),'four-node capacity proof differs: '+name)
    raw=checked(p['capacity']).read_bytes();a=p['source']['details']['adoptionAnchor']
    n=p['source']['nextTemplateContext'];one=reports[0]['firstChild'];two=reports[0]['proofChild']
    for block in (one,two):
        need(block['verboseData']['isChainBlock'] and not block['verboseData']['isHeaderOnly'] and
             len(block['transactions'])==1 and block['transactions'][0]['subnetworkId']==COINBASE,'proof suffix has an unexpected body')
    need(one['verboseData']['selectedParentHash']==a['block'] and one['header']['parentsByLevel'][0]==[a['block']] and
         (one['header']['blueScore'],one['header']['daaScore'])==(n['blueScore'],n['daaScore']) and
         one['header']['blueScore']==a['blueScore']+1,'first active child is not the exact native anchor child')
    need(two['verboseData']['selectedParentHash']==one['header']['hash'] and
         two['header']['parentsByLevel'][0]==[one['header']['hash']] and
         two['header']['blueScore']==one['header']['blueScore']+1 and
         two['header']['daaScore']>=one['header']['daaScore'],'proof child does not directly commit the first child')
    history=reports[0]['history']
    need(not history['removedChainBlockHashes'] and history['addedChainBlockHashes']==
         [one['header']['hash'],two['header']['hash']],'proof suffix is not exact')
    rows,_=proof_rows(reports[0]['parentStateProof'],two)
    need(rows.get(CAPACITY_KEY)==raw[8:],'first-fold descriptor row is not the exact installed native bytes')
    return one,two

def preserve_inputs(c,p,spec):
    out=dict(c['protectedInputs'])
    for item in (p['capacity'],p['fundingPolicy'],p['originalFundingPolicy'],p['topologyAfter'],
                 p['selfRef'],p['input'],p['nativeDescriptorReview'],p['offlinePrepare'],p['offlineInspect'],
                 spec['launcher'],spec['runtimeRef'],{'path':str(PACER),'sha256':PACER_SHA},
                 {'path':str(RETRY),'sha256':RETRY_SHA},
                 {'path':str(PRODUCER),'sha256':PRODUCER_SHA}):
        checked(item)
        need(item['path'] not in out or out[item['path']]==item['sha256'],'capacity input would overwrite a retained binding')
        out[item['path']]=item['sha256']
    return out

def validate_context(value,prior,transition,before,after):
    """Historical validation only; no live reads, signing, process or node action."""
    need(value['schema']=='same-claim-current-runtime-context-v1' and value['contextKind']=='capacity' and
         transition['schema']=='same-claim-runtime-context-operation-v1' and transition['status']=='PASS' and
         transition['contextKind']=='capacity' and transition['operation']=='activate-capacity','wrong typed capacity transition')
    need(transition['helper']==value['capacityHelper']==ref(Path(__file__).resolve()),'capacity adapter source changed')
    plan_ref=transition['plan'];plan=load(checked(plan_ref))
    need(plan['schema']=='same-claim-capacity-activation-plan-v1' and plan['operation']=='activate-capacity' and
         plan['context']==value['predecessorContext']==prior['contextRef'] and
         plan['contextOwner']==value['contextOwner'],'capacity predecessor/owner binding differs')
    p=preparation(value['capacityPreparation']);p['selfRef']=value['capacityPreparation']
    need(plan['preparation']==p['selfRef'] and p['predecessorContext']==prior['contextRef'] and
         p['topologyBefore']==prior['topology'] and p['candidate']==prior['candidate'],'capacity preparation lineage differs')
    owner=context_owner(value['contextOwner'])
    review=load(checked(transition['review']))
    need(review['schema']=='same-claim-capacity-activation-review-v1' and review['plan']==plan_ref and
         review['helper']==transition['helper'] and review['sourceProvenance']==prior['sourceProvenance'],'capacity review binding differs')
    need(review['inputs']['readRetryAdapter']=={'path':str(RETRY),'sha256':RETRY_SHA}
         and transition['receiptProducer']==transition['helper'],'capacity retry producer differs')
    body=review['inputs']['initialBody']
    need(body['header']['hash']==before['checkpoint']['block'] and body['verboseData']['isChainBlock'] and
         not body['verboseData']['isHeaderOnly'] and len(body['transactions'])==1 and
         body['transactions'][0]['subnetworkId']==COINBASE,'reviewed initial body contains an unaccepted carrier')
    miner=load(checked(transition['minerResult']));intent=load(checked(transition['minerIntent']))
    need(miner['stopped'] is True and miner['extraPermit'] is None and miner['intent']==transition['minerIntent'] and
         intent['staticInputs']==review['inputs']['nativeMinerInputs'] and
         intent['nativePermitSource']==review['inputs']['ordinaryPermitSource'] and
         intent['command']==[review['helperInterpreter'],'-Bu',str(V/'metal_devnet.py')] and intent['cwd']==str(REPO),
         'owned native miner provenance/cleanup differs')
    checked(miner['log'])
    need(owner.stable(review['inputs']['before'])==owner.stable(before) and
         transition['sourceProvenance']==prior['sourceProvenance'],'capacity before-source differs from its review')
    need(load(checked(transition['nativeCohort']))==review['inputs']['launchPlan']['nativeCohortProof'],
         'capacity native cohort proof differs')
    need(transition['preparation']==plan['preparation']==value['capacityPreparation'] and
         transition['launch']==value['launch'],'capacity operation artifact bindings differ')
    need({k:before['checkpoint'][k] for k in ('block','blue','daa')}==plan['parent'],'capacity reviewed parent differs')
    for item in plan['boundsEvidence']:checked(item)
    for k in ('candidate','nodeBinary','cliBinary','initialOwnerRecovery'):need(value[k]==prior[k]==p[k],'capacity candidate lineage changed')
    need(value['authorizedReplacements']==[] and value['authorizedAdditions']=={} and
         transition['files']==[] and transition['authorizedAdditions']=={},'capacity operation modified retained inputs')
    need(transition['helperClockWrites']==transition['headerOrDaaOverrides']==transition['helperSignatures']==
         transition['helperSubmissions']==transition['databaseCopies']==0 and
         transition['blocksProduced']==transition['selectedChildren']==2,'capacity operation exceeds its bounded authority')
    restarted=load(checked(transition['afterRestart']));validate_restart(before,restarted,p)
    owner.preserve(prior['protectedTrees'],before['protected'])
    owner.preserve(before['protected'],restarted['protected']);owner.preserve(restarted['protected'],after['protected'])
    r=renderer()
    for key,installed in (('nativeRecheckBefore',None),('nativeRecheckAfter',p['capacityId'])):
        read=load(checked(transition[key]));views=[r.decode_review(x,p['source'],p['capacityId']) for x in read['responses']]
        r.common_review(views)
        need(all(v['installedCapacityId']==installed for v in views),'restart native installation evidence differs')
        meta=p['metadataBefore'] if installed is None else p['metadataAfter']
        need(all([v['genesis'],v['currentParamsId'],v['currentScheduleId']]==[meta[k] for k in ('genesis','params','schedule')]
                 for v in views),'native recheck used an unrelated identity')
        need(all(v['prospectiveParamsId']==p['metadataAfter']['params'] and v['prospectiveScheduleId']==p['metadataAfter']['schedule']
                 for v in views),'native descriptor metadata differs')
        need(len(read['identities'])==4 and len({i['peer'] for i in read['identities']})==4,'native recheck peer identities differ')
    proof=load(checked(transition['capacityProof']));one,two=validate_fold_proof(proof,p)
    need(after['checkpoint']['block']==two['header']['hash'] and after['checkpoint']['blue']==two['header']['blueScore'] and
         after['checkpoint']['daa']==two['header']['daaScore'],'typed current context is not held at the proof child')
    need(after['checkpoint']['blue']<plan['beforeBlue'] and after['checkpoint']['daa']<plan['beforeDaa'],'proof suffix crossed reviewed bound')
    edges=transition['edges'];need(len(edges)==2,'exact two native edge receipts required')
    previous=restarted['checkpoint']['block']
    for index,item in enumerate(edges):
        edge=load(checked(item));eb=load(checked(edge['before']));ea=load(checked(edge['after']))
        validate_retry_edge(value,edge,eb,review['helperInterpreter'])
        target=(one,two)[index]
        need(edge['status']=='PASS' and edge['selectedChildren']==1 and edge['helperClockWrites']==0 and
             edge['headerOrDaaOverrides']==0 and edge['ordinaryEmptyBodyOnly'] is True and
             eb['checkpoint']['block']==previous and ea['checkpoint']['block']==target['header']['hash'],'native edge receipt differs')
        need(edge['permit']['value']=={'sink':previous,'daa':eb['nodes'][0]['virtualDaa']},'native edge permit differs')
        previous=ea['checkpoint']['block']
    spec=review['inputs']['launchPlan'];launch=load(checked(value['launch']))
    stack=owner.validate_stack_launch(launch)
    need(value['startupRequirements']==transition['startupRequirements']==launch['startupRequirements']==prior['startupRequirements']
         and value['stackSpec']==transition['stackSpec']==launch['stackSpec']
         and value['stackReceipt']==transition['stackReceipt']==launch['stackReceipt']
         and stack['candidate']==value['candidate'] and stack['launcher']==spec['launcher']
         and stack['argv']==spec['argv'] and stack['environment']==spec['environment'] and stack['cwd']==str(REPO),
         'capacity startup requirements/verified stack transport differ')
    need(spec['runtimeRef']==value['runtime'] and spec['launcher']==value['launcher'] and
         launch==after['launch'] and launch['launcherScript']==str(LAUNCHER) and
         launch['launcherArgv']==spec['argv'] and launch['nodeEnvironments']==spec['nodeEnvironments'] and
         launch['launcherEnvironment']==spec['environment'],'capacity launch provenance differs')
    need(value['topology']==p['topologyAfter'] and value['installedCapacity']==p['capacity'],'capacity context installation differs')
    need(load(checked(value['runtime']))==spec['runtimeValue'],'capacity runtime bytes differ')
    need(value['protectedInputs']==preserve_inputs(prior,p,spec) and value['protectedTrees']==after['protected'],
         'capacity context dropped or changed a protected input')
    need(transition['firstChild']['block']==one['header']['hash'] and transition['proofChild']==after['checkpoint'],'capacity operation checkpoints differ')
    need(after['permitAbsent'] and after['origin']==before['origin'] and
         all(row['pendingTransactions']==[] for row in after['nodes']),'final held state is not empty and controlled')
    return dict(prior,topology=value['topology'],observed=after,launch=launch,protectedInputs=value['protectedInputs'],
                protectedTrees=value['protectedTrees'],launcher=value['launcher'],runtime=value['runtime'],
                contextKind='capacity',installedCapacity=value['installedCapacity'],capacityPreparation=value['capacityPreparation'],
                capacityHelper=value['capacityHelper'],contextOwner=value['contextOwner'],
                startupRequirements=value['startupRequirements'],stackSpec=value['stackSpec'],stackReceipt=value['stackReceipt'])

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode',choices=('review','execute'))
    for name in ('plan','plan-sha256','out'):parser.add_argument('--'+name,required=True)
    for name in ('review','review-sha256'):parser.add_argument('--'+name)
    a=parser.parse_args();os.umask(0o077)
    need(__debug__ and sys.version_info>=(3,11) and sys.platform=='darwin','unoptimized Python3.11+ on the authorized Mac required')
    plan_ref={'path':a.plan,'sha256':a.plan_sha256};plan=validate_plan(load(checked(plan_ref)))
    owner=context_owner(plan['contextOwner']);c=owner.current_context(plan['context'])
    out=Path(a.out);child=None;miner=None;phase='review';edges=[]
    with ExitStack() as stack:
        for path in (REPO/'target/.palw-native-validation.lock',LIVE/'r13-operations/fleet.lock'):
            lock=stack.enter_context(path.open('r'));fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        c['driver'].disk_guard(FLOOR);c['driver'].scan_operators(c['recovery'])
        inputs=activation_inputs(owner,c,plan,plan_ref)
        if a.mode=='review':
            need(out!=Path(plan['operationDirectory']),'review output must differ from operation destination')
            newdir(out)
            review=save(out/'review.json',{'schema':'same-claim-capacity-activation-review-v1','plan':plan_ref,
                   'helper':ref(Path(__file__).resolve()),'helperInterpreter':sys.executable,'sourceProvenance':c['sourceProvenance'],'inputs':inputs,
                   'runtimeOperations':0,'publicReleaseQualified':False})
            print(json.dumps({'review':review,'runtimeOperations':0}));return
        need(out==Path(plan['operationDirectory']) and a.review and a.review_sha256,'exact reviewed operation destination required')
        review_ref={'path':a.review,'sha256':a.review_sha256};review=load(checked(review_ref))
        need(review['schema']=='same-claim-capacity-activation-review-v1' and review['plan']==plan_ref and
             review['helper']==ref(Path(__file__).resolve()) and review['helperInterpreter']==sys.executable and
             review['sourceProvenance']==c['sourceProvenance'],'capacity review differs')
        old=copy.deepcopy(review['inputs']);new=copy.deepcopy(inputs)
        old['before']=owner.stable(old['before']);new['before']=owner.stable(new['before'])
        need(old==new,'runtime, native source, actual next clock, files or launch plan changed since review')
        newdir(out);before=inputs['before'];spec=inputs['launchPlan'];p=preparation(plan['preparation']);p['selfRef']=plan['preparation']
        save(out/'before.json',before);native_before=save(out/'native-recheck-before.json',inputs['nativeRecheck'])
        save(out/'intent.json',{'plan':plan_ref,'review':review_ref,'preparation':plan['preparation'],
             'firstActiveChild':p['runtimeGate']['nextTemplateContext'],'maximumSelectedChildren':2,
             'clockWriter':{'path':str(RETRY),'sha256':RETRY_SHA},
             'wrappedClockWriter':{'path':str(PACER),'sha256':PACER_SHA},
             'originalClockAlgorithm':str(F/'pace_to.py'),'manualClockWrites':0,'signatures':0,'submissions':0})
        try:
            phase='stopping-authenticated-previous-launcher'
            need(owner.process_set(c)==before['processes'],'prior process identity changed before stop')
            c['m'].absent(V/'heartbeat-permit.json');c['m'].absent(V/'floor-parent')
            os.kill(before['processes']['launcher']['pid'],signal.SIGTERM)
            stopped=c['driver'].stopped(before['processes'],c['common'].fleet,load(checked(c['topology'])),c['recovery'],c['common'])
            save(out/'stopped.json',stopped);files=owner.protected(c);owner.preserve(before['protected'],files)
            need(ref(V/'clock.json')==p['clock'] and ref(V/'origin.json')==before['origin'],'clock changed during stopped transition')
            save(out/'stopped-protected.json',files)
            save_bytes(out/'previous-node-topology.json',checked(c['topology']).read_bytes())
            prior_runtime=None if c['runtime'] is None else save_bytes(out/'previous-launch-runtime.json',checked(c['runtime']).read_bytes())
            future=changed_snapshot_identity(before,p['metadataAfter'])
            restart=save(F/spec['checkpointName'],{'checkpoint':future['checkpoint']})
            need(save(Path(spec['runtimeRef']['path']),spec['runtimeValue'])==spec['runtimeRef'],'capacity runtime serialization differs')
            protected_inputs=preserve_inputs(c,p,spec)
            reopened=dict(c,observed=future,topology=p['topologyAfter'],installedCapacity=p['capacity'],
                          capacityPreparation=plan['preparation'],launcher=spec['launcher'],runtime=spec['runtimeRef'],
                          protectedInputs=protected_inputs,capacityHelper=ref(Path(__file__).resolve()),contextOwner=plan['contextOwner'])
            phase='starting-native-capacity-fleet'
            stack_call=owner.stack_launch(reopened,spec,out)
            save(out/'starting.json',{'launcher':spec['launcher'],'argv':spec['argv'],'environment':spec['environment'],
                  'restartCheckpoint':restart,'runtime':spec['runtimeRef'],'priorRuntimeArchive':prior_runtime,
                  'startupRequirements':stack_call['startupRequirements'],'stackSpec':stack_call['spec'],
                  'stackTransportArgv':stack_call['argv'],'stackReceiptPath':stack_call['receiptPath']})
            with (out/'launcher.log').open('xb') as log:
                child=subprocess.Popen(stack_call['argv'],cwd=stack_call['cwd'],env=stack_call['environment'],stdin=subprocess.DEVNULL,
                      stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
            launch={'launcherPid':child.pid,'node':c['nodeBinary']['path'],'nodeSha256':c['nodeBinary']['sha256'],
                    'cli':c['cliBinary']['path'],'cliSha256':c['cliBinary']['sha256'],'sourceCommit':c['candidateValue']['commit'],
                    'cohort':spec['generation'],'sourceProducer':True,'checkpoint':future['checkpoint'],
                    'launcherScript':spec['launcher']['path'],'launcherArgv':spec['argv'],
                    'launcherEnvironment':spec['environment'],'nodeEnvironments':spec['nodeEnvironments'],
                    'priorContext':plan['context'],'restartCheckpoint':restart}
            owner.attach_stack_launch(launch,stack_call,child)
            owner.validate_stack_launch(launch)
            reopened['startupRequirements']=launch['startupRequirements']
            reopened['stackSpec']=launch['stackSpec'];reopened['stackReceipt']=launch['stackReceipt']
            launch_ref=save(out/'launch.json',launch);deadline=time.monotonic()+plan['maxReopenSeconds']
            reopened['launch']=launch
            while True:
                need(child.poll() is None,'capacity launcher exited')
                need(time.monotonic()<deadline,'capacity runtime reopen timed out')
                c['driver'].disk_guard(FLOOR)
                ids=c['common'].fleet.listeners()
                if None not in ids and len(set(ids))==4:
                    try:
                        if all(c['common'].rpc(port,'getInfo')['isSynced'] and
                               c['common'].dag(port)['sink']==before['checkpoint']['block'] for port in range(38120,38124)):break
                    except (OSError,RuntimeError,ConnectionError):pass
                time.sleep(.5)
            phase='checking-same-native-inner-state-and-next-clock'
            restarted=owner.capture(reopened,launch=launch,require_synced=True);validate_restart(before,restarted,p)
            owner.preserve(before['protected'],restarted['protected'])
            native_after=save(out/'native-recheck-after.json',native_recheck(p,True))
            restarted_ref=save(out/'after-restart.json',restarted)
            reopened['observed']=restarted;reopened['protectedTrees']=restarted['protected']
            before_edge=template_observation(reopened,owner,plan)
            n=p['source']['nextTemplateContext']
            need(before_edge['checkpoint']['block']==n['selectedParent'] and
                 before_edge['templateClocks']==[{'blue':n['blueScore'],'daa':n['daaScore']}]*4,'actual first native template changed')
            need(c['m'].static_inputs()==inputs['nativeMinerInputs'],'static native miner inputs changed')
            c['driver'].scan_operators(c['recovery']);c['common'].install_interrupt_cleanup()
            miner_command=[sys.executable,'-Bu',str(V/'metal_devnet.py')]
            miner_env=owner.runtime_env(reopened)
            miner_intent=save(out/'miner-intent.json',{'command':miner_command,'cwd':str(REPO),'environment':miner_env,
                 'nativePermitSource':inputs['ordinaryPermitSource'],'staticInputs':inputs['nativeMinerInputs']})
            with (out/'miner.log').open('xb') as log:
                miner=subprocess.Popen(miner_command,cwd=REPO,env=miner_env,stdin=subprocess.DEVNULL,
                     stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
            save(out/'miner-started.json',{'pid':miner.pid,'command':miner_command})
            phase='native-first-active-child'
            need(miner.poll() is None,'owned native miner exited');c['driver'].disk_guard(FLOOR);edge,first=run_edge(reopened,owner,plan,before_edge,1,out);edges.append(edge)
            reopened['observed']=first;reopened['protectedTrees']=first['protected']
            phase='native-parent-state-proof-child'
            need(miner.poll() is None,'owned native miner exited');c['driver'].disk_guard(FLOOR);edge,final=run_edge(reopened,owner,plan,first,2,out);edges.append(edge)
            reopened['observed']=final;reopened['protectedTrees']=final['protected']
            phase='holding-after-proof-child'
            extra=c['m'].park_permit(out,'final')
            miner_exit=c['m'].stop_owned(miner,'owned capacity proof miner')
            miner_result=save(out/'miner-result.json',{'pid':miner.pid,'returncode':miner_exit,'intent':miner_intent,
                 'extraPermit':extra,'log':ref(out/'miner.log'),'stopped':True})
            need(extra is None,'unexpected extra permit after exactly two selected edges')
            c['driver'].scan_operators(c['recovery'])
            held=template_observation(reopened,owner,plan,next_template=False)
            need(held['checkpoint']==final['checkpoint'] and held['clock']==final['clock'],'selected state changed while holding miner')
            final=held;reopened['observed']=final;reopened['protectedTrees']=final['protected']
            phase='verifying-four-native-first-fold-proofs'
            proof_ref=save(out/'capacity-proof.json',prove_first_fold(reopened,p,first,final))
            after_ref=save(out/'after.json',final)
            cohort_ref=save(out/'native-cohort.json',spec['nativeCohortProof'])
            transition=save(out/'operation.json',{'schema':'same-claim-runtime-context-operation-v1','status':'PASS',
                'contextKind':'capacity','operation':'activate-capacity','helper':ref(Path(__file__).resolve()),
                'receiptProducer':ref(Path(__file__).resolve()),
                'plan':plan_ref,'review':review_ref,'preparation':plan['preparation'],'predecessorContext':plan['context'],
                'before':ref(out/'before.json'),'after':after_ref,'afterRestart':restarted_ref,'launch':launch_ref,
                'nativeRecheckBefore':native_before,'nativeRecheckAfter':native_after,'nativeCohort':cohort_ref,
                'capacityProof':proof_ref,'edges':edges,'firstChild':first['checkpoint'],'proofChild':final['checkpoint'],
                'minerIntent':miner_intent,'minerResult':miner_result,
                'startupRequirements':launch['startupRequirements'],'stackSpec':launch['stackSpec'],'stackReceipt':launch['stackReceipt'],
                'sourceProvenance':c['sourceProvenance'],'files':[],'authorizedAdditions':{},
                'helperClockWrites':0,'headerOrDaaOverrides':0,'helperSignatures':0,'helperSubmissions':0,
                'blocksProduced':2,'selectedChildren':2,'databaseCopies':0,'existingSourceBindingsRewritten':False,
                'oldBmr1AndSignedContracts':'Identical full native inner state across restart; only ordinary native folds on the two checked empty edges.',
                'publicReleaseQualified':False})
            context_value={'schema':'same-claim-current-runtime-context-v1','contextKind':'capacity',
                'predecessorContext':plan['context'],'transition':transition,'candidate':c['candidate'],
                'initialOwnerRecovery':c['initialOwnerRecovery'],'nodeBinary':c['nodeBinary'],'cliBinary':c['cliBinary'],
                'topology':p['topologyAfter'],'launch':launch_ref,'observedAfter':after_ref,'protectedInputs':protected_inputs,
                'protectedTrees':final['protected'],'authorizedReplacements':[],'authorizedAdditions':{},
                'launcher':spec['launcher'],'runtime':spec['runtimeRef'],'installedCapacity':p['capacity'],
                'capacityPreparation':plan['preparation'],'capacityHelper':ref(Path(__file__).resolve()),
                'contextOwner':plan['contextOwner'],'startupRequirements':launch['startupRequirements'],
                'stackSpec':launch['stackSpec'],'stackReceipt':launch['stackReceipt']}
            validate_context(context_value,c,load(checked(transition)),before,final)
            result=save(out/'current-context.json',context_value)
            print(json.dumps({'operation':transition,'currentContext':result,'checkpoint':final['checkpoint'],
                              'capacity':p['capacity'],'selectedChildren':2,'publicReleaseQualified':False}),flush=True)
        except BaseException as error:
            cleanup=[]
            try:cleanup.append({'parkedPermit':c['m'].park_permit(out,'failure')})
            except BaseException as e:cleanup.append({'permitError':str(e)})
            try:cleanup.append({'minerExit':c['m'].stop_owned(miner,'owned capacity proof miner')})
            except BaseException as e:cleanup.append({'minerStopError':str(e)})
            save(out/'failure.json',{'phase':phase,'errorType':type(error).__name__,'error':str(error),
                 'newLauncherPid':None if child is None else child.pid,'completedEdges':edges,'cleanup':cleanup,
                 'automaticRollback':False,'automaticRetry':False,'helperClockWrites':0,'headerOrDaaOverrides':0,
                 'privateKeyContentsRecorded':False})
            raise

if __name__=='__main__':main()
